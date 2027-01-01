//! hcukOS Nano 3S runtime: pool failover engine driver, four independent
//! schedulers, LCD status export (`/tmp/hcukos_status.txt`, tmpfs) and the
//! shared state read by the web API.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::pools::{Engine, PoolSet, SessionHealth};
use super::sched::{self, Timetable};
use super::store;
use crate::api_client::types::MinerTelemetry;
use crate::pool_config::PoolEntry;

pub const STATUS_FILE: &str = "/tmp/hcukos_status.txt";
pub const PAGE_REQUEST_FILE: &str = "/tmp/fb_page";

pub struct Shared {
    pub engine: Engine,
    /// base (user) pool configuration; schedules may override it temporarily
    pub base_pools: PoolSet,
    pub scheds: [Timetable; 4],
    pub active_sched: [Option<usize>; 4],
    pub pool_reload_tx: Option<mpsc::Sender<Vec<PoolEntry>>>,
    pub telemetry: Option<watch::Receiver<MinerTelemetry>>,
    pub last_applied: Vec<PoolEntry>,
    pub paused_by_schedule: bool,
    pub lcd_sleep_by_schedule: bool,
    /// beta.2: brightness (1..100) requested by the active LCD schedule entry
    /// (e.g. "Dim"); None = use the saved LCD brightness.
    pub lcd_sched_brightness: Option<u8>,
    pub net_difficulty: Option<f64>,
    pub block_height: Option<u64>,
    pub profile_name: String,
    started: Instant,
}

static SHARED: OnceLock<Arc<Mutex<Shared>>> = OnceLock::new();

pub fn shared() -> Arc<Mutex<Shared>> {
    SHARED
        .get_or_init(|| {
            let base = load_initial_pools();
            let scheds = [
                store::load_sched("power"),
                store::load_sched("pools"),
                store::load_sched("led"),
                store::load_sched("lcd"),
            ];
            Arc::new(Mutex::new(Shared {
                engine: Engine::new(base.clone()),
                base_pools: base,
                scheds,
                active_sched: [None; 4],
                pool_reload_tx: None,
                telemetry: None,
                last_applied: Vec::new(),
                paused_by_schedule: false,
                lcd_sleep_by_schedule: false,
                lcd_sched_brightness: None,
                net_difficulty: None,
                block_height: None,
                profile_name: "Base".into(),
                started: Instant::now(),
            }))
        })
        .clone()
}

pub fn lock() -> std::sync::MutexGuard<'static, Shared> {
    let arc = shared();
    // The Arc lives in the process-wide OnceLock for the whole program run.
    let guard = arc.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::mem::transmute::<std::sync::MutexGuard<'_, Shared>, std::sync::MutexGuard<'static, Shared>>(guard) }
}

fn load_initial_pools() -> PoolSet {
    load_initial_pools_from(&store::dir(), crate::pool_config::load_pools)
}

/// beta.11: updates and restarts read the saved hcukOS pools as they are.
/// Legacy Mujina pools are migrated only when no hcukOS pool file exists.
fn load_initial_pools_from(dir: &std::path::Path, legacy: impl FnOnce() -> Vec<PoolEntry>) -> PoolSet {
    let file = dir.join(store::POOLS_FILE);
    if let Some(p) = store::load_pools_from(&file) {
        return p;
    }
    let m = legacy();
    let set = PoolSet::from_mujina(&m).normalized();
    if set.validate().is_ok() {
        // An existing file that cannot be read must not be replaced by the
        // legacy pools; leave it intact so the owner can recover it.
        match std::fs::symlink_metadata(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let _ = store::write_json_to(&file, &set);
            }
            _ => {
                eprintln!("hcukOS: saved pool settings could not be read; keeping the existing file unchanged");
            }
        }
    }
    set
}

/// beta.11: the first connections after boot use the saved hcukOS pools,
/// not the older Mujina pool file.
pub fn startup_pools() -> Vec<PoolEntry> {
    startup_pools_from(&store::dir(), crate::pool_config::effective_pools)
}

fn startup_pools_from(dir: &std::path::Path, legacy: impl FnOnce() -> Vec<PoolEntry>) -> Vec<PoolEntry> {
    if let Some(p) = store::load_pools_from(&dir.join(store::POOLS_FILE))
        && p.validate().is_ok()
    {
        let entries = Engine::new(p).director_entries();
        if !entries.is_empty() {
            return entries;
        }
    }
    legacy()
}

pub fn mono() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs()
}

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Called when the user saves pools (live, no reboot).
pub fn apply_user_pools(set: PoolSet) -> Result<(), String> {
    let set = set.normalized();
    set.validate()?;
    store::save_pools(&set).map_err(|e| e.to_string())?;
    let mut s = lock();
    s.base_pools = set.clone();
    if s.active_sched[1].is_none() {
        s.engine.set_config(set, mono());
    }
    Ok(())
}

pub fn ip_address() -> String {
    // IP of the interface used for the default route, without sending packets.
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0")
        && sock.connect("1.1.1.1:80").is_ok()
        && let Ok(addr) = sock.local_addr()
    {
        return addr.ip().to_string();
    }
    String::new()
}

pub fn hostname() -> String {
    let dev = store::load_device();
    let h = store::sanitize_hostname(&dev.device_name);
    if !h.is_empty() {
        return h;
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()).unwrap_or_default()
}

fn kv(path: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .map(|s| {
            s.lines()
                .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn get<'a>(kv: &'a [(String, String)], k: &str) -> &'a str {
    kv.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn clean(s: &str) -> String {
    s.replace(['\n', '\r', '='], " ")
}

/// Currently active pool as (label, url).
pub fn active_pool(t: &MinerTelemetry, engine: &Engine) -> (String, String, String) {
    let mining = t
        .sources
        .iter()
        .filter(|s| s.connected && s.weight > 0)
        .max_by_key(|s| s.weight)
        .or_else(|| t.sources.iter().find(|s| s.connected));
    let Some(src) = mining else { return ("-".into(), String::new(), String::new()) };
    let url = src.url.clone().unwrap_or_default();
    match engine.describe_url(&url) {
        Some((i, backup)) => {
            let slot = &engine.cfg.slots[i];
            let ep = if backup { &slot.backup.ep } else { &slot.primary };
            let coin = slot_view(i, slot.manual_coin(), &ep.url, &ep.user).coin;
            let label = format!("P{}{}{}", i + 1, if backup { " BACKUP" } else { "" }, if slot.name.is_empty() { String::new() } else { format!(" {}", slot.name) });
            (label, url, coin.to_string())
        }
        None => {
            let c = super::coin::ticker(super::coin::resolve_live(0, &url, "", None, unix_now()));
            (src.name.clone(), url, c.into())
        }
    }
}

/// beta.9: worker name (part after the last '.') of the stratum user for a pool url.
/// "default" when the user has no worker part; never the wallet / address.
pub fn worker_for_url(url: &str) -> String {
    let s = lock();
    let user = match s.engine.describe_url(url) {
        Some((i, backup)) => {
            let slot = &s.engine.cfg.slots[i];
            let ep = if backup { &slot.backup.ep } else { &slot.primary };
            ep.user.clone()
        }
        None => String::new(),
    };
    drop(s);
    match user.rsplit_once('.') {
        Some((_, w)) if !w.trim().is_empty() => w.trim().to_string(),
        _ if !user.is_empty() => "default".to_string(),
        _ => String::new(),
    }
}

/// beta.9: network difficulty of each pool slot's own coin, from the nbits of its latest job.
static SLOT_NET: std::sync::Mutex<[Option<f64>; 8]> = std::sync::Mutex::new([None; 8]);

pub fn note_slot_net_difficulty(url: &str, bits: bitcoin::CompactTarget) {
    let idx = {
        let s = lock();
        s.engine.describe_url(url).map(|(i, _)| i)
    };
    let Some(i) = idx else { return };
    if i >= 8 {
        return;
    }
    let d = difficulty_from_bits(bits);
    if d > 0.0 && d.is_finite() {
        SLOT_NET.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(d);
    }
}

pub fn slot_net_difficulty(i: usize) -> Option<f64> {
    if i >= 8 {
        return None;
    }
    SLOT_NET.lock().unwrap_or_else(|e| e.into_inner())[i]
}

/// beta.10: what each pool slot's latest job says about its own chain.
#[derive(Clone, Debug, Default)]
pub struct SlotChain {
    /// normalised url of the connection the job came from
    pub url: String,
    pub difficulty: Option<f64>,
    pub template: Option<super::coin::TemplateInfo>,
}

static SLOT_CHAIN: std::sync::Mutex<[Option<SlotChain>; 8]> = std::sync::Mutex::new([None, None, None, None, None, None, None, None]);

fn norm_conn(u: &str) -> String {
    let u = u.trim().to_ascii_lowercase();
    let u = u.strip_prefix("stratum+tcp://").or_else(|| u.strip_prefix("stratum+ssl://")).unwrap_or(&u);
    u.trim_end_matches('/').to_string()
}

/// beta.11: last chain readings for each endpoint, retained across failovers
/// so a disconnected miner can still show its configured pool's own coin.
static ENDPOINT_CHAINS: std::sync::Mutex<Vec<(usize, SlotChain)>> = std::sync::Mutex::new(Vec::new());

/// beta.10: remember a slot's job (network difficulty from nbits, block height and
/// coinbase text from the coinbase). Called when a job arrives, so the readings are
/// right before the first share is found.
pub fn note_slot_job(url: &str, bits: bitcoin::CompactTarget, template: Option<super::coin::TemplateInfo>) {
    let idx = {
        let s = lock();
        s.engine.describe_url(url).map(|(i, _)| i)
    };
    let Some(i) = idx else { return };
    record_slot_job(i, url, bits, template);
}

fn record_slot_job(i: usize, url: &str, bits: bitcoin::CompactTarget, template: Option<super::coin::TemplateInfo>) {
    if i >= 8 {
        return;
    }
    let d = difficulty_from_bits(bits);
    let mut g = SLOT_CHAIN.lock().unwrap_or_else(|e| e.into_inner());
    let e = g[i].get_or_insert_with(SlotChain::default);
    let key = norm_conn(url);
    if e.url != key {
        // the slot moved to its backup (or back): forget the other connection's chain
        *e = SlotChain { url: key, difficulty: None, template: None };
    }
    if d > 0.0 && d.is_finite() {
        e.difficulty = Some(d);
    }
    if template.is_some() {
        e.template = template;
    }
    let mut all = ENDPOINT_CHAINS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = all.iter().position(|(si, c)| *si == i && c.url == e.url) {
        all.remove(pos);
    }
    // Keep a bounded history: the current endpoint and the most recent others.
    if all.iter().filter(|(si, _)| *si == i).count() >= 4
        && let Some(pos) = all.iter().position(|(si, _)| *si == i)
    {
        all.remove(pos);
    }
    all.push((i, e.clone()));
}

/// Copy of the public Bitcoin explorer difficulty / height (never takes the runtime lock).
static BTC_EXPLORER: std::sync::Mutex<(Option<f64>, Option<u64>)> = std::sync::Mutex::new((None, None));

fn btc_explorer() -> (Option<f64>, Option<u64>) {
    *BTC_EXPLORER.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn sync_btc_explorer() {
    let v = {
        let s = lock();
        (s.net_difficulty, s.block_height)
    };
    *BTC_EXPLORER.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// Chain info of slot i, only if it came from the connection url.
pub fn slot_chain(i: usize, url: &str) -> Option<SlotChain> {
    if i >= 8 {
        return None;
    }
    let g = SLOT_CHAIN.lock().unwrap_or_else(|e| e.into_inner());
    g[i].as_ref().filter(|c| c.url == norm_conn(url)).cloned()
}

/// beta.10: everything the dashboard shows about the chain of one pool slot.
#[derive(Clone, Debug)]
pub struct SlotView {
    pub coin: String,
    pub colour: &'static str,
    pub network_difficulty: Option<f64>,
    pub block_height: Option<u64>,
    pub network_hashrate: Option<f64>,
    pub coinbase_tag: Option<String>,
}

/// Resolve slot i's live coin and its own chain readings.
/// manual, url, user: the slot's setting and the endpoint it uses now.
pub fn slot_view(i: usize, manual: u8, url: &str, user: &str) -> SlotView {
    let chain = slot_chain(i, url);
    let tpl = chain.as_ref().and_then(|c| c.template.clone());
    let id = super::coin::resolve_live(manual, url, user, tpl.as_ref(), unix_now());
    let coin = super::coin::ticker(id).to_string();
    let mut nd = chain.as_ref().and_then(|c| c.difficulty);
    let mut height = tpl.as_ref().map(|t| t.height as u64).filter(|h| *h > 0);
    if id == super::coin::COIN_BTC {
        // public Bitcoin explorers, only ever used for a Bitcoin slot.
        // Read from a separate copy: callers may already hold the runtime lock.
        let (bd, bh) = btc_explorer();
        if nd.is_none() {
            nd = bd;
        }
        if height.is_none() {
            height = bh;
        }
    }
    SlotView {
        colour: super::coin::colour(&coin),
        network_hashrate: nd.map(|d| super::coin::network_hashrate(id, d)),
        network_difficulty: nd,
        block_height: height,
        coinbase_tag: tpl.map(|t| t.tag).filter(|t| !t.is_empty()),
        coin,
    }
}

/// The slot (and endpoint) the miner is hashing for now, as (index, manual coin, url, user).
pub fn active_slot(t: &MinerTelemetry, engine: &Engine) -> Option<(usize, u8, String, String)> {
    let mining = t
        .sources
        .iter()
        .filter(|s| s.connected && s.weight > 0)
        .max_by_key(|s| s.weight)
        .or_else(|| t.sources.iter().find(|s| s.connected));
    let src = mining?;
    let url = src.url.clone().unwrap_or_default();
    let (i, backup) = engine.describe_url(&url)?;
    let slot = &engine.cfg.slots[i];
    let ep = if backup { &slot.backup.ep } else { &slot.primary };
    Some((i, slot.manual_coin(), ep.url.clone(), ep.user.clone()))
}

/// Chain view of the active pool; None when nothing is connected.
pub fn active_view(t: &MinerTelemetry, engine: &Engine) -> Option<SlotView> {
    active_slot(t, engine).map(|(i, m, url, user)| slot_view(i, m, &url, &user))
}

/// The configured primary with the largest share, used only for displaying
/// chain information while the miner is disconnected.
pub fn configured_primary(engine: &Engine) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, s) in engine.cfg.slots.iter().enumerate() {
        if s.active() && best.map(|b| s.weight > engine.cfg.slots[b].weight).unwrap_or(true) {
            best = Some(i);
        }
    }
    best
}

/// beta.11: display view. Connected miners keep the active connection's view.
/// While disconnected, use the configured primary pool (and its last known
/// readings), never another coin's explorer data.
pub fn display_view(t: &MinerTelemetry, engine: &Engine) -> Option<SlotView> {
    if let Some(v) = active_view(t, engine) {
        return Some(v);
    }
    if t.sources.iter().any(|s| s.connected) {
        return None;
    }
    let i = configured_primary(engine)?;
    let slot = &engine.cfg.slots[i];
    let ep = &slot.primary;
    let current = slot_view(i, slot.manual_coin(), &ep.url, &ep.user);
    if current.network_difficulty.is_some() && current.block_height.is_some() {
        return Some(current);
    }
    let key = norm_conn(&ep.url);
    let cached = {
        ENDPOINT_CHAINS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(si, c)| *si == i && c.url == key)
            .map(|(_, c)| c.clone())
    };
    let Some(c) = cached else { return Some(current) };
    let id = super::coin::resolve_live(slot.manual_coin(), &ep.url, &ep.user, c.template.as_ref(), unix_now());
    let coin = super::coin::ticker(id).to_string();
    let nd = c.difficulty.or(current.network_difficulty);
    let height = c.template.as_ref().map(|t| t.height as u64).filter(|h| *h > 0).or(current.block_height);
    Some(SlotView {
        colour: super::coin::colour(&coin),
        network_hashrate: nd.map(|d| super::coin::network_hashrate(id, d)),
        network_difficulty: nd,
        block_height: height,
        coinbase_tag: c.template.map(|t| t.tag).filter(|t| !t.is_empty()),
        coin,
    })
}

/// Whether the connected source the miner is mainly using is a backup.
pub fn using_backup(t: &MinerTelemetry, engine: &Engine) -> bool {
    let (_, url, _) = active_pool(t, engine);
    !url.is_empty() && matches!(engine.describe_url(&url), Some((_, true)))
}

/// Same formula as Bitcoin's difficulty from compact nbits.
pub fn difficulty_from_bits(bits: bitcoin::CompactTarget) -> f64 {
    let n = bits.to_consensus();
    let mantissa = (n & 0x007f_ffff) as f64;
    let exponent = ((n >> 24) & 0xff) as i32;
    if mantissa == 0.0 {
        return 0.0;
    }
    let target = mantissa * 256f64.powi(exponent - 3);
    if !(target > 0.0) {
        return 0.0;
    }
    (2f64.powi(208) * 65535.0) / target
}

pub fn network_difficulty() -> Option<f64> {
    lock().net_difficulty
}

pub fn active_coin_for_url(url: &str) -> String {
    let s = lock();
    match s.engine.describe_url(url) {
        Some((i, backup)) => {
            let slot = &s.engine.cfg.slots[i];
            let ep = if backup { &slot.backup.ep } else { &slot.primary };
            slot_view(i, slot.manual_coin(), &ep.url, &ep.user).coin
        }
        None => super::coin::ticker(super::coin::resolve_live(0, url, "", None, unix_now())).to_string(),
    }
}

pub fn telemetry_snapshot() -> Option<MinerTelemetry> {
    let s = lock();
    s.telemetry.as_ref().map(|r| r.borrow().clone())
}

/// Write the LCD/status file consumed by nano3s_ui.
pub fn write_status_file() {
        let live = kv("/tmp/nano3s_live.txt");
        let fan_kv = kv("/tmp/fan_status");
    let (body, _pools) = {
        let s = lock();
        let t = s.telemetry.as_ref().map(|r| r.borrow().clone()).unwrap_or_default();
        let now = mono();
        let st = s.engine.status(now);
        let (pool_label, pool_url, pool_coin) = active_pool(&t, &s.engine);
        let accepted: u64 = t.sources.iter().map(|x| x.accepted).sum();
        let rejected: u64 = t.sources.iter().map(|x| x.rejected).sum();
        let ghs: f64 = get(&live, "hashrate_ghs").parse().unwrap_or(0.0);
        let ths = if ghs > 0.0 { ghs / 1000.0 } else { t.hashrate as f64 / 1e12 };
        let power = get(&live, "power_w").to_string();
        let mode = get(&live, "autotune_mode").to_string();
        let mut letter = sched::mode_letter(&mode);
        if letter == "-" {
            // Manual tuning (e.g. button hardware level): derive L/M/H from pll0.
            if let Ok(f) = get(&live, "pll0").parse::<u32>() {
                letter = if f == 0 { "-" } else if f <= 280 { "L" } else if f <= 405 { "M" } else { "H" };
            }
        }
        let paused = get(&live, "paused") == "1" || t.paused;
        // Synced dismiss: if the LCD front button dismissed an alert, clear it here for Web GUI too.
        if std::path::Path::new("/tmp/hc_alert_dismiss").exists() {
            let _ = std::fs::remove_file("/tmp/hc_alert_dismiss");
            super::stats::clear_alert();
        }
        super::stats::flush_if_dirty();
        let bs = super::stats::snapshot();
        let best = super::store::load_blocks();
        let lcd = store::load_lcd();
        let btn = store::load_button();
        let utc = unix_now();
        let tz = s.scheds[3].timezone.clone();
        let offset = sched::utc_offset(&tz, utc);
        let mut b = String::new();
        let mut put = |k: &str, v: String| {
            b.push_str(k);
            b.push('=');
            b.push_str(&clean(&v));
            b.push('\n');
        };
        put("version", store::VERSION.into());
        put("ip", ip_address());
        put("hostname", hostname());
        put("ths", format!("{ths:.2}"));
        put("power_w", if power.is_empty() { "-".into() } else { power });
        put("accepted", accepted.to_string());
        put("rejected", rejected.to_string());
        put("temp_avg", get(&live, "temp_avg").to_string());
        put("temp_max", get(&live, "temp_max").to_string());
        put("mode", mode.clone());
        put("mode_letter", letter.into());
        put("paused", if paused { "1" } else { "0" }.into());
        put("active_pool", pool_label);
        put("active_pool_url", pool_url);
        put("active_coin", pool_coin);
        for (i, x) in st.iter().enumerate() {
            let slot = &s.engine.cfg.slots[i];
            put(&format!("p{i}_state"), x.state.into());
            put(&format!("p{i}_share"), x.live_share.to_string());
            put(&format!("p{i}_conf"), x.configured_share.to_string());
            put(&format!("p{i}_coin"), x.coin.into());
            put(&format!("p{i}_backup"), if x.on_backup { "1" } else { "0" }.into());
            put(&format!("p{i}_name"), slot.name.clone());
        }
        let recheck = st.iter().filter_map(|x| x.recheck_in_secs).min();
        put("recheck_secs", recheck.map(|r| r.to_string()).unwrap_or_default());
        put("best_session", fmt_diff(bs["session_best"].as_f64().unwrap_or(0.0)));
        put("best_all", fmt_diff(bs["all_time_best"].as_f64().unwrap_or(0.0)));
        put("alert", bs["alert"].as_str().unwrap_or("").into());
        put("blocks_found", best.len().to_string());
        put("blocks_pending", best.iter().filter(|b| b.status == "pending").count().to_string());
        // beta.10: odds use the active pool's own coin difficulty, not Bitcoin's
        let nd = display_view(&t, &s.engine).and_then(|v| v.network_difficulty);
        put("odds_day", match nd {
            Some(d) if d > 0.0 => format!("{:.0}", super::stats::one_in_per_day(ths * 1e12, d)),
            _ => String::new(),
        });
        put("time_offset", offset.to_string());
        put("tz", tz);
        put("uptime", t.uptime_secs.to_string());
        // LCD settings (also persisted in /data/userconfig/hcukos-lcd.json)
        let theme = if lcd.follow_web_theme { store::lcd_theme_for_web(&lcd.web_theme).to_string() } else { lcd.theme.clone() };
        put("lcd_theme", theme);
        put("lcd_rotation", lcd.rotation.to_string());
        put("lcd_dwell", lcd.dwell_sec.to_string());
        put("lcd_carousel", if lcd.carousel { "1" } else { "0" }.into());
        put("lcd_pages", lcd.pages.join(","));
        // beta.2: an active LCD schedule entry's brightness (e.g. Dim = 20) applies.
        let bright = if s.lcd_sleep_by_schedule {
            0
        } else {
            s.lcd_sched_brightness.map(|b| b.min(100)).unwrap_or(lcd.brightness)
        };
        put("lcd_brightness", bright.to_string());
        put("lcd_show_logo", if lcd.show_logo { "1" } else { "0" }.into());
        put("lcd_mode_badge", if lcd.show_mode_badge { "1" } else { "0" }.into());
        put("btn_chirp", if btn.chirp { "1" } else { "0" }.into());
        put("lcd_clock24", if lcd.clock_24h { "1" } else { "0" }.into());
        put("lcd_dots", if lcd.show_dots { "1" } else { "0" }.into());
        put("lcd_timeout_min", lcd.timeout_min.to_string());
        let quiet = store::quiet_active(&lcd, utc);
        put("lcd_quiet", if quiet { "1" } else { "0" }.into());
        put("lcd_quiet_mode", lcd.quiet_mode.clone());
        put("lcd_wake_block", if lcd.wake_on_block { "1" } else { "0" }.into());
        put("lcd_wake_best", if lcd.wake_on_best { "1" } else { "0" }.into());
        let fault = fault_tick(&live, paused, t.uptime_secs);
        put("fault", fault.into());
        put("fan_rpm", get(&fan_kv, "rpm").to_string());
        (b, ())
    };
    let tmp = format!("{STATUS_FILE}.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, STATUS_FILE);
    }
}

pub fn fmt_diff(d: f64) -> String {
    if d >= 1e12 {
        format!("{:.2}T", d / 1e12)
    } else if d >= 1e9 {
        format!("{:.2}G", d / 1e9)
    } else if d >= 1e6 {
        format!("{:.2}M", d / 1e6)
    } else if d >= 1e3 {
        format!("{:.2}K", d / 1e3)
    } else {
        format!("{d:.0}")
    }
}

fn write_control(line: &str) {
    let _ = std::fs::write("/tmp/mujina_control", line);
}

fn apply_power(action: Option<&serde_json::Value>, s: &mut Shared) {
    match action {
        Some(a) => {
            let mode = a.get("mode").and_then(|v| v.as_str()).unwrap_or("keep");
            if mode == "pause" {
                write_control("pause");
                s.paused_by_schedule = true;
            } else {
                if s.paused_by_schedule {
                    write_control("resume");
                    s.paused_by_schedule = false;
                }
                // beta.2: "Hardware Low/Med/High" select the calibrated manual
                // hardware levels (same as the web level buttons / long press);
                // Quiet/Efficient/Balanced/MaxHash stay AutoTune profiles.
                match mode {
                    "low" | "l" => write_control("hc_level:low"),
                    "medium" | "m" => write_control("hc_level:medium"),
                    "high" | "h" => write_control("hc_level:high"),
                    _ => {
                        if let Some(p) = sched::mode_profile(mode) {
                            write_control(&format!("auto_tune:{p}"));
                        }
                    }
                }
            }
        }
        None => {
            if s.paused_by_schedule {
                write_control("resume");
                s.paused_by_schedule = false;
            }
        }
    }
}

fn apply_led(action: Option<&serde_json::Value>) {
    #[cfg(feature = "nano3s")]
    {
        let (effect, bright) = match action {
            Some(a) => (
                a.get("effect").and_then(|v| v.as_str()).unwrap_or("auto").to_string(),
                // beta.2: schedule brightness is 0..100 %, the LED driver takes 0..255.
                a.get("brightness")
                    .and_then(|v| v.as_u64())
                    .map(|b| ((b.min(100) * 255 + 50) / 100) as u8),
            ),
            None => ("auto".to_string(), None),
        };
        let _ = crate::board::nano3s::write_led_command(Some(effect), None, bright, None);
    }
    #[cfg(not(feature = "nano3s"))]
    let _ = action;
}

/// Start the hcukOS runtime task.
pub fn spawn(
    shutdown: CancellationToken,
    pool_reload_tx: mpsc::Sender<Vec<PoolEntry>>,
    telemetry: watch::Receiver<MinerTelemetry>,
) {
    {
        let mut s = lock();
        s.pool_reload_tx = Some(pool_reload_tx);
        s.telemetry = Some(telemetry);
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        let mut last_net: Option<Instant> = None;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = tick.tick() => {}
            }
            let have_diff = lock().net_difficulty.is_some();
            let interval = if have_diff { Duration::from_secs(600) } else { Duration::from_secs(15) };
            if last_net.map(|t| t.elapsed() > interval).unwrap_or(true) {
                last_net = Some(Instant::now());
                fetch_network().await; sync_btc_explorer();
            }
            step();
            write_status_file();
        }
    });
}

async fn fetch_network() {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent("hcukOS-Avalon-Nano3S/0.1.0-beta.11")
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let mut got_diff = false;
    if let Ok(r) = client.get("https://mempool.space/api/blocks/tip/height").send().await
        && let Ok(h) = r.text().await
        && let Ok(h) = h.trim().parse::<u64>()
    {
        lock().block_height = Some(h);
        if let Ok(r) = client.get(format!("https://mempool.space/api/v1/blocks/{h}")).send().await
            && let Ok(v) = r.json::<serde_json::Value>().await
            && let Some(d) = v.as_array().and_then(|a| a.first()).and_then(|b| b.get("difficulty")).and_then(|d| d.as_f64())
            && d > 0.0
        {
            lock().net_difficulty = Some(d);
            got_diff = true;
        }
    }
    if !got_diff {
        if lock().block_height.is_none()
            && let Ok(r) = client.get("https://blockstream.info/api/blocks/tip/height").send().await
            && let Ok(h) = r.text().await
            && let Ok(h) = h.trim().parse::<u64>()
        {
            lock().block_height = Some(h);
        }
        if let Ok(r) = client.get("https://blockchain.info/q/getdifficulty").send().await
            && let Ok(tx) = r.text().await
            && let Ok(d) = tx.trim().parse::<f64>()
            && d > 0.0
        {
            lock().net_difficulty = Some(d);
        }
    }
}

/// One runtime step (schedulers + failover + director reload).
/// beta.9: Auto Restart every N hours of miner uptime (0 = off). Best shares are saved first.
fn auto_restart_check() {
    let hours = super::store::load_device().auto_restart_hours;
    if hours == 0 {
        return;
    }
    let up = {
        let s = lock();
        s.telemetry
            .as_ref()
            .map(|r| r.borrow().uptime_secs)
            .unwrap_or(0)
    };
    // fall back to system uptime if telemetry has not arrived
    let up = if up > 0 {
        up
    } else {
        std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|t| t.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
            .map(|v| v as u64)
            .unwrap_or(0)
    };
    if up >= hours as u64 * 3600 {
        tracing::info!("hcukOS Auto Restart: uptime {up}s reached {hours} h; saving best shares and restarting");
        super::stats::flush_now();
        let _ = std::process::Command::new("sync").status();
        crate::api::v0::trigger_system_reboot();
    }
}

pub fn step() {
    auto_restart_check();
    hrhist_sample();
    let now = mono();
    let utc = unix_now();
    let sessions: Vec<SessionHealth> = {
        let s = lock();
        s.telemetry
            .as_ref()
            .map(|r| {
                r.borrow()
                    .sources
                    .iter()
                    .filter_map(|x| x.url.clone().map(|url| SessionHealth { url, up: x.connected }))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut reload: Option<(mpsc::Sender<Vec<PoolEntry>>, Vec<PoolEntry>)> = None;
    {
        let mut s = lock();
        // --- schedulers (independent) ---
        let acts: Vec<Option<usize>> = (0..4).map(|k| sched::active_entry(&s.scheds[k], utc)).collect();
        for k in 0..4 {
            if acts[k] == s.active_sched[k] {
                continue;
            }
            let prev = s.active_sched[k];
            s.active_sched[k] = acts[k];
            let action = acts[k].map(|i| s.scheds[k].entries[i].action.clone());
            match k {
                0 => apply_power(action.as_ref(), &mut s),
                1 => {
                    let set = match &action {
                        Some(a) if a.get("profile").is_some() => serde_json::from_value::<PoolSet>(a["profile"].clone())
                            .ok()
                            .map(|p| p.normalized())
                            .filter(|p| p.validate().is_ok()),
                        _ => None,
                    };
                    match set {
                        Some(p) => {
                            s.profile_name = acts[k]
                                .map(|i| s.scheds[1].entries[i].name.clone())
                                .filter(|n| !n.is_empty())
                                .unwrap_or_else(|| "Scheduled".into());
                            s.engine.set_config(p, now);
                        }
                        None => {
                            if prev.is_some() || action.is_none() {
                                let base = s.base_pools.clone();
                                s.engine.set_config(base, now);
                                s.profile_name = "Base".into();
                            }
                        }
                    }
                }
                2 => apply_led(action.as_ref()),
                _ => {
                    s.lcd_sched_brightness = action
                        .as_ref()
                        .and_then(|a| a.get("brightness"))
                        .and_then(|v| v.as_u64())
                        .filter(|&b| b > 0)
                        .map(|b| b.min(100) as u8);
                    s.lcd_sleep_by_schedule = action
                        .as_ref()
                        .map(|a| {
                            a.get("sleep").and_then(|v| v.as_bool()).unwrap_or(false)
                                || a.get("brightness").and_then(|v| v.as_u64()) == Some(0)
                        })
                        .unwrap_or(false);
                    if let Some(page) = action.as_ref().and_then(|a| a.get("page")).and_then(|v| v.as_str()) {
                        // beta.2: accept "clock" and the legacy beta.1 "hc-clock" form.
                        let page = page.strip_prefix("hc-").unwrap_or(page);
                        if store::LCD_PAGES.contains(&page) {
                            let _ = std::fs::write(PAGE_REQUEST_FILE, format!("{page}\n"));
                        }
                    }
                }
            }
        }
        s.engine.tick(now, &sessions);
        let entries = s.engine.director_entries();
        if !entries.is_empty() && entries != s.last_applied {
            s.last_applied = entries.clone();
            if let Some(tx) = s.pool_reload_tx.clone() {
                reload = Some((tx, entries));
            }
        }
    }
    if let Some((tx, entries)) = reload {
        let _ = tx.try_send(entries);
    }
}

/// Debounced fault classification state (fan stopped / zero hashrate timers).
static FAULT_TIMERS: Mutex<(Option<Instant>, Option<Instant>)> = Mutex::new((None, None));

fn fault_tick(live: &[(String, String)], paused: bool, uptime_secs: u64) -> &'static str {
    use super::level::{classify_fault, FaultInputs};
    if live.is_empty() {
        return "";
    }
    let fan = kv("/tmp/fan_status");
    let num = |v: &str| v.trim().parse::<f64>().ok();
    let inp = FaultInputs {
        have_live: true,
        uptime_secs,
        paused,
        temp_max: num(get(live, "temp_max")),
        fan_rpm: num(get(&fan, "rpm")).map(|v| v as i64),
        fan_duty: num(get(&fan, "duty")).map(|v| v as i64),
        voltage_mv: num(get(live, "voltage_mv")).map(|v| v as i64),
        ipc_connected: match get(live, "ipc_connected") {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        },
        asics_total: num(get(live, "asics_total")).map(|v| v as i64),
        hashrate_ghs: num(get(live, "hashrate_ghs")),
    };
    let now = Instant::now();
    let mut t = FAULT_TIMERS.lock().unwrap_or_else(|e| e.into_inner());
    let fan_stopped = inp.fan_rpm == Some(0) && !paused;
    if fan_stopped {
        t.0.get_or_insert(now);
    } else {
        t.0 = None;
    }
    let zero = inp.hashrate_ghs == Some(0.0) && !paused;
    if zero {
        t.1.get_or_insert(now);
    } else {
        t.1 = None;
    }
    let fan_secs = t.0.map(|x| now.duration_since(x).as_secs()).unwrap_or(0);
    let zero_secs = t.1.map(|x| now.duration_since(x).as_secs()).unwrap_or(0);
    classify_fault(&inp, fan_secs, zero_secs)
}

/// beta.9: feed the on-device hashrate history (same source as the dashboard total).
fn hrhist_sample() {
    let live = kv("/tmp/nano3s_live.txt");
    let ghs: f64 = get(&live, "hashrate_ghs").parse().unwrap_or(0.0);
    let ths = if ghs > 0.0 {
        ghs / 1000.0
    } else {
        let s = lock();
        s.telemetry
            .as_ref()
            .map(|r| r.borrow().hashrate as f64 / 1e12)
            .unwrap_or(0.0)
    };
    super::hrhist::sample(unix_now(), ths);
}

#[cfg(test)]
pub(super) fn load_initial_pools_for_test(dir: &std::path::Path, legacy: impl FnOnce() -> Vec<PoolEntry>) -> PoolSet {
    load_initial_pools_from(dir, legacy)
}
#[cfg(test)]
pub(super) fn startup_pools_for_test(dir: &std::path::Path, legacy: impl FnOnce() -> Vec<PoolEntry>) -> Vec<PoolEntry> {
    startup_pools_from(dir, legacy)
}
#[cfg(test)]
pub(super) fn record_slot_job_for_test(i: usize, url: &str, bits: bitcoin::CompactTarget, template: Option<super::coin::TemplateInfo>) {
    record_slot_job(i, url, bits, template);
}
