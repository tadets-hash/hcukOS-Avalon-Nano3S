//! hcukOS Nano 3S web API (/api/v0/hcukos/...) and the hcukOS web UI (/).
//!
//! Designed, directed, and hardware-tested by @HashChaserUK · Built with Grok Bot

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
};
use serde_json::{Value, json};

use super::{cgminer, pools::PoolSet, runtime, sched, stats, store};

pub const VERSION: &str = "0.1.0-beta.11";
const GITHUB_RELEASES_API: &str = "https://api.github.com/repos/tadets-hash/hcukOS-Avalon-Nano3S/releases";
const GITHUB_DOWNLOAD_PREFIX: &str = "https://github.com/tadets-hash/hcukOS-Avalon-Nano3S/releases/download/";
const INDEX_HTML: &str = include_str!("../../assets/hcukos.html");

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn bad(msg: impl ToString) -> (StatusCode, Json<Value>) {
    (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error": msg.to_string()})))
}
fn oops(msg: impl ToString) -> (StatusCode, Json<Value>) {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"ok": false, "error": msg.to_string()})))
}

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/v0/hcukos/status", get(status))
        .route("/api/v0/hcukos/pools", get(get_pools).put(put_pools))
        .route("/api/v0/hcukos/schedules/{kind}", get(get_sched).put(put_sched))
        .route("/api/v0/hcukos/lcd", get(get_lcd).put(put_lcd))
        .route("/api/v0/hcukos/lcd/page", post(post_page))
        .route("/api/v0/hcukos/lcd/logo", get(get_logo).put(put_logo).delete(delete_logo))
        .route("/api/v0/hcukos/header-logo", get(get_header_logo).put(put_header_logo).delete(delete_header_logo))
        .route("/api/v0/hcukos/alert/dismiss", post(dismiss_alert))
        .route("/api/v0/hcukos/swarm", get(get_swarm))
        .route("/api/v0/hcukos/swarm/scan", post(scan_swarm))
        .route("/api/v0/hcukos/swarm/add", post(add_swarm_ip))
        .route("/api/v0/hcukos/swarm/{ip}", axum::routing::delete(remove_swarm_ip))
        .route("/api/v0/hcukos/button", get(get_button).put(put_button))
        .route("/api/v0/hcukos/cgminer", get(get_cgminer).put(put_cgminer))
        .route("/api/v0/hcukos/best", get(get_best))
        .route("/api/v0/hcukos/history", get(get_history))
        .route("/api/v0/hcukos/best/reset", post(reset_best))
        .route("/api/v0/hcukos/blocks", get(get_blocks).post(add_block))
        .route("/api/v0/hcukos/blocks/{id}", put(put_block).delete(delete_block))
        .route("/api/v0/hcukos/blocks/{id}/check", post(check_block))
        .route("/api/v0/hcukos/backup", get(export_backup).put(import_backup))
        .route("/api/v0/hcukos/device", get(get_device).put(put_device))
        .route("/api/v0/hcukos/fan-curve-auto", get(get_fan_curve_auto).put(put_fan_curve_auto))
        .route("/api/v0/hcukos/ota/github/releases", get(github_releases))
        .route("/api/v0/hcukos/ota/github/install", post(github_install))
        .route("/api/v0/hcukos/ota/github/status", get(github_status))
        .route("/api/v0/hcukos/control", post(control))
        .route("/api/ws", get(super::hashwatcher::ws_handler))
        .route("/api/ws/live", get(super::hashwatcher::ws_handler))
        .route("/api/system/info", get(super::hashwatcher::get_system_info))
        .route("/api/system/asic", get(super::hashwatcher::get_asic))
        .route("/api/system", get(super::hashwatcher::get_system_info))
        .route("/hcukos", get(index))
        .route("/mujina", get(mujina_page))
}

fn boot_session() -> &'static str {
    static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SESSION.get_or_init(|| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{}-{}", std::process::id(), now)
    })
}

/// The page is ~190 KB of HTML/JS. Serve it gzip-compressed (compressed once)
/// when the browser accepts gzip, so page loads and refreshes are much smaller.
static INDEX_GZ: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

fn index_gz() -> &'static [u8] {
    INDEX_GZ.get_or_init(|| {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        let _ = enc.write_all(INDEX_HTML.as_bytes());
        enc.finish().unwrap_or_default()
    })
}

pub async fn index(headers: axum::http::HeaderMap) -> impl IntoResponse {
    let accepts_gzip = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').any(|e| e.trim().split(';').next().unwrap_or("").trim() == "gzip"))
        .unwrap_or(false);
    let gz = index_gz();
    if accepts_gzip && !gz.is_empty() {
        return (
            [
                (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CONTENT_ENCODING, "gzip"),
                (header::VARY, "Accept-Encoding"),
            ],
            gz.to_vec(),
        )
            .into_response();
    }
    (
        [
            (header::CACHE_CONTROL, "no-cache, no-store, must-revalidate"),
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::VARY, "Accept-Encoding"),
        ],
        Html(INDEX_HTML),
    )
        .into_response()
}

/// The original Mujina dashboard stays reachable for advanced settings.
async fn mujina_page() -> impl IntoResponse {
    axum::response::Redirect::temporary("/")
}

async fn dismiss_alert() -> Json<Value> {
    stats::clear_alert();
    runtime::write_status_file();
    let _ = std::fs::write("/tmp/fb_page", "hc-dismiss\n");
    Json(json!({"ok": true}))
}

async fn get_header_logo() -> Response {
    match std::fs::read(store::path(store::HEADER_LOGO_FILE)) {
        Ok(b) => {
            let mime = store::validate_header_logo(&b).unwrap_or("application/octet-stream");
            ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store")], b).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn put_header_logo(body: Bytes) -> ApiResult {
    let mime = store::validate_header_logo(&body).map_err(bad)?;
    std::fs::create_dir_all(store::dir()).map_err(oops)?;
    store::atomic_write(&store::path(store::HEADER_LOGO_FILE), &body).map_err(oops)?;
    let mut d = store::load_device();
    d.header_logo_mode = "custom".into();
    let _ = store::save_device(&d);
    Ok(Json(json!({"ok": true, "mime": mime, "bytes": body.len()})))
}

async fn delete_header_logo() -> ApiResult {
    let _ = std::fs::remove_file(store::path(store::HEADER_LOGO_FILE));
    let mut d = store::load_device();
    if d.header_logo_mode == "custom" {
        d.header_logo_mode = "default".into();
        let _ = store::save_device(&d);
    }
    Ok(Json(json!({"ok": true})))
}

async fn get_swarm() -> Json<Value> {
    let self_ip = runtime::ip_address();
    let miners = super::swarm::poll_fleet(&self_ip).await;
    Json(json!({"ok": true, "self_ip": self_ip, "miners": miners}))
}

async fn scan_swarm(body: Option<Json<Value>>) -> ApiResult {
    let self_ip = runtime::ip_address();
    let subnet = body
        .as_ref()
        .and_then(|v| v.get("subnet").and_then(|s| s.as_str()))
        .map(|s| s.to_string());
    let miners = super::swarm::scan_lan(&self_ip, subnet.as_deref())
        .await
        .map_err(bad)?;
    Ok(Json(json!({"ok": true, "self_ip": self_ip, "miners": miners})))
}

async fn add_swarm_ip(Json(v): Json<Value>) -> ApiResult {
    let ip = v.get("ip").and_then(|x| x.as_str()).ok_or_else(|| bad("missing ip"))?;
    let cfg = super::swarm::add_ip(ip).map_err(bad)?;
    Ok(Json(json!({"ok": true, "ips": cfg.ips})))
}

async fn remove_swarm_ip(Path(ip): Path<String>) -> ApiResult {
    let cfg = super::swarm::remove_ip(&ip).map_err(bad)?;
    Ok(Json(json!({"ok": true, "ips": cfg.ips})))
}

fn kv_file(path: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .map(|s| s.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect())
        .unwrap_or_default()
}
fn kv<'a>(v: &'a [(String, String)], k: &str) -> &'a str {
    v.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

async fn status() -> Json<Value> {
    let t = runtime::telemetry_snapshot();
    let live = kv_file("/tmp/nano3s_live.txt");
    let fan = kv_file("/tmp/fan_status");
    let s = runtime::lock();
    let now = runtime::mono();
    let tel = t.unwrap_or_default();
    let (label, url, coin) = runtime::active_pool(&tel, &s.engine);
    let accepted: u64 = tel.sources.iter().map(|x| x.accepted).sum();
    let rejected: u64 = tel.sources.iter().map(|x| x.rejected).sum();
    let ghs: f64 = kv(&live, "hashrate_ghs").parse().unwrap_or(0.0);
    let ths = if ghs > 0.0 { ghs / 1000.0 } else { tel.hashrate as f64 / 1e12 };
    let mode = kv(&live, "autotune_mode").to_string();
    // beta.2: manual tuning (web Hardware level / button L/M/H) leaves
    // autotune_mode empty; derive L/M/H from pll0 like runtime.rs does.
    let mut mode_letter = sched::mode_letter(&mode);
    if mode_letter == "-"
        && let Ok(f) = kv(&live, "pll0").parse::<u32>()
    {
        mode_letter = if f == 0 { "-" } else if f <= 280 { "L" } else if f <= 405 { "M" } else { "H" };
    }
    let slot_status = s.engine.status(now);
    let find_src = |u: &str| tel.sources.iter().find(|src| src.url.as_deref() == Some(u));
    let slots: Vec<Value> = slot_status
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let slot = &s.engine.cfg.slots[i];
            let active_ep = if x.on_backup && slot.backup_usable() { &slot.backup.ep } else { &slot.primary };
            let src = find_src(&active_ep.url);
            // beta.10: this slot's live coin and its own chain readings
            let view = runtime::slot_view(i, slot.manual_coin(), &active_ep.url, &active_ep.user);
            let configured = !active_ep.url.trim().is_empty();
            json!({
                "index": i, "name": slot.name, "state": x.state, "on_backup": x.on_backup,
                "live_share": x.live_share, "configured_share": x.configured_share,
                "coin": if configured { view.coin.clone() } else { x.coin.to_string() },
                "coin_colour": view.colour,
                "recheck_in_secs": x.recheck_in_secs,
                "url": active_ep.url, "user": active_ep.user,
                "primary_url": slot.primary.url, "primary_user": slot.primary.user,
                "backup_url": slot.backup.ep.url, "backup_user": slot.backup.ep.user,
                "connected": src.map(|m| m.connected).unwrap_or(false),
                "accepted": src.map(|m| m.accepted).unwrap_or(0),
                "rejected": src.map(|m| m.rejected).unwrap_or(0),
                // beta.9: this slot's own coin network difficulty (from its latest job)
                // beta.10: from the job as soon as it arrives; Bitcoin explorer fallback only for a BTC slot
                "network_difficulty": if configured { view.network_difficulty } else { None },
                "block_height": if configured { view.block_height } else { None },
                "network_hashrate": if configured { view.network_hashrate } else { None },
            })
        })
        .collect();
    let dev = store::load_device();
    let sys_host = runtime::hostname();
    let dev_name = if dev.device_name.trim().is_empty() {
        if sys_host.is_empty() { "Avalon Nano 3S".to_string() } else { sys_host.clone() }
    } else {
        dev.device_name.trim().to_string()
    };
    // beta.10: top-level difficulty / height / odds follow the active pool's own coin.
    // Before, they always came from the public Bitcoin explorers, so a BCH miner showed
    // Bitcoin's difficulty and height.
    let active = runtime::display_view(&tel, &s.engine);
    let nd = match &active {
        Some(v) => v.network_difficulty,
        None => s.net_difficulty,
    };
    let active_height = match &active {
        Some(v) => v.block_height,
        None => s.block_height,
    };
    let active_nethash = active.as_ref().and_then(|v| v.network_hashrate);
    let active_colour = active.as_ref().map(|v| v.colour).unwrap_or("#F7931A");
    let coin = active.as_ref().map(|v| v.coin.clone()).unwrap_or(coin);
    // Copy what the response needs, then release the runtime lock before
    // any flash/file reads so a slow filesystem cannot stall other requests.
    let profile = s.profile_name.clone();
    let sched_active = s.active_sched.clone();
    let block_height = active_height;
    let timezone = s.scheds[3].timezone.clone();
    drop(s);
    let sources: Vec<Value> = tel.sources.iter().map(|x| json!({"name": x.name, "url": x.url, "connected": x.connected, "weight": x.weight, "accepted": x.accepted, "rejected": x.rejected})).collect();
    #[cfg(feature = "nano3s")]
    let chips_json: Value = serde_json::to_value(
        crate::board::nano3s::get_detail_snapshot()
            .map(|d| d.chips)
            .unwrap_or_default(),
    )
    .unwrap_or_else(|_| json!([]));
    #[cfg(not(feature = "nano3s"))]
    let chips_json: Value = json!([]);
    // Top-100 lists are only needed by the Best tab (GET /best).
    // Leaving them out keeps the 2 s status poll small.
    let mut best_summary = stats::snapshot();
    if let Some(o) = best_summary.as_object_mut() {
        o.remove("top");
        o.remove("session_top");
    }
    Json(json!({
        "ok": true,
        "version": VERSION,
        "boot_session": boot_session(),
        "device_name": dev_name,
        "hostname": sys_host,
        "ip": runtime::ip_address(),
        "device": dev,
        "hashrate_ths": ths,
        "power_w": kv(&live, "power_w").parse::<f64>().ok(),
        "temp_avg": kv(&live, "temp_avg").parse::<f64>().ok(),
        "temp_max": kv(&live, "temp_max").parse::<f64>().ok(),
        "chip_temps": kv(&live, "chip_temps"),
        "chips": chips_json,
        "has_header_logo": store::path(store::HEADER_LOGO_FILE).exists(),
        "fan_rpm": kv(&fan, "rpm").parse::<u64>().ok(),
        "fan_duty": kv(&fan, "duty").parse::<u64>().ok(),
        "mode": mode,
        "mode_letter": mode_letter,
        "paused": kv(&live, "paused") == "1" || tel.paused,
        "accepted": accepted,
        "rejected": rejected,
        "uptime_secs": tel.uptime_secs,
        "active_pool": label,
        "active_pool_url": url,
        "active_coin": coin,
        "active_coin_colour": active_colour,
        "network_hashrate": active_nethash,
        "slots": slots,
        "sources": sources,
        "profile": profile,
        "sched_active": sched_active,
        "network_difficulty": nd,
        "block_height": block_height,
        "odds_day_one_in": nd.map(|d| stats::one_in_per_day(ths * 1e12, d)),
        "odds": nd.map(|d| json!({
            "hour": stats::odds(ths * 1e12, d, 3600.0),
            "day": stats::odds(ths * 1e12, d, 86400.0),
            "week": stats::odds(ths * 1e12, d, 604800.0),
            "month": stats::odds(ths * 1e12, d, 2592000.0),
            "year": stats::odds(ths * 1e12, d, 31557600.0),
        })),
        "best": best_summary,
        "blocks": store::load_blocks(),
        "lcd_page": std::fs::read_to_string("/tmp/fb_page").unwrap_or_default().trim().to_string(),
        "time_unix": runtime::unix_now(),
        "timezone": timezone,
    }))
}

async fn get_pools() -> Json<Value> {
    let s = runtime::lock();
    let st = s.engine.status(runtime::mono());
    Json(json!({"ok": true, "config": s.base_pools, "effective": s.engine.cfg, "status": st, "profile": s.profile_name,
        "coins": ["Auto","BTC","BCH","XEC","DGB","LCC","PPC","NMC","AUR","BC2","FB","BCH2","5TRAT"]}))
}

async fn put_pools(Json(set): Json<PoolSet>) -> ApiResult {
    runtime::apply_user_pools(set).map_err(bad)?;
    runtime::step();
    runtime::write_status_file();
    Ok(Json(json!({"ok": true})))
}

fn kind_index(kind: &str) -> Option<usize> {
    sched::KINDS.iter().position(|k| *k == kind)
}

async fn get_sched(Path(kind): Path<String>) -> ApiResult {
    let i = kind_index(&kind).ok_or_else(|| bad("unknown scheduler"))?;
    let s = runtime::lock();
    let utc = runtime::unix_now();
    Ok(Json(json!({"ok": true, "kind": kind, "schedule": s.scheds[i], "active": s.active_sched[i],
        "local_offset": sched::utc_offset(&s.scheds[i].timezone, utc), "timezones": sched::TIMEZONES})))
}

async fn put_sched(Path(kind): Path<String>, Json(t): Json<sched::Timetable>) -> ApiResult {
    let i = kind_index(&kind).ok_or_else(|| bad("unknown scheduler"))?;
    sched::validate(&kind, &t).map_err(bad)?;
    store::save_sched(&kind, &t).map_err(oops)?;
    {
        let mut s = runtime::lock();
        s.scheds[i] = t;
        // force re-evaluation on the next step
        s.active_sched[i] = Some(usize::MAX);
    }
    runtime::step();
    runtime::write_status_file();
    Ok(Json(json!({"ok": true})))
}

async fn get_lcd() -> Json<Value> {
    Json(json!({"ok": true, "lcd": store::load_lcd(), "themes": store::LCD_THEMES, "pages": store::LCD_PAGES,
        "custom_logo": store::path(store::LOGO_RAW).exists(),
        "timezones": sched::TIMEZONES,
        "backlight_note": "GPIO25 backlight is on/off; brightness below 100% is applied by dimming pixel values, 0% turns the backlight off"}))
}

async fn put_lcd(Json(l): Json<store::LcdSettings>) -> ApiResult {
    l.validate().map_err(bad)?;
    store::write_json(store::LCD_FILE, &l).map_err(oops)?;
    runtime::write_status_file();
    Ok(Json(json!({"ok": true, "lcd": l})))
}

async fn post_page(Json(v): Json<Value>) -> ApiResult {
    let p = v.get("page").and_then(|x| x.as_str()).unwrap_or("");
    let ok = ["hc-next", "hc-dismiss", "hc-splash", "hc-stats", "hc-mode", "hc-pools", "hc-best", "hc-network", "hc-clock", "hc-chips"].contains(&p);
    if !ok {
        return Err(bad("unknown page"));
    }
    if p == "hc-dismiss" {
        stats::clear_alert();
        runtime::write_status_file();
    }
    let _ = std::fs::write("/tmp/fb_page", format!("{p}\n"));
    Ok(Json(json!({"ok": true})))
}

async fn get_logo() -> Response {
    match std::fs::read(store::path(store::LOGO_RAW)) {
        Ok(b) => ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], b).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Body: the HCLG/RGB565(+A8) blob produced by the browser canvas conversion.
async fn put_logo(body: Bytes) -> ApiResult {
    if body.len() > 512 * 1024 {
        return Err(bad("logo too large (max 512 KB)"));
    }
    let (w, h) = store::validate_logo(&body).map_err(bad)?;
    std::fs::create_dir_all(store::dir()).map_err(oops)?;
    store::atomic_write(&store::path(store::LOGO_RAW), &body).map_err(oops)?;
    Ok(Json(json!({"ok": true, "width": w, "height": h})))
}

async fn delete_logo() -> ApiResult {
    let _ = std::fs::remove_file(store::path(store::LOGO_RAW));
    let _ = std::fs::remove_file(store::path(store::LOGO_PNG));
    Ok(Json(json!({"ok": true})))
}

async fn get_button() -> Json<Value> {
    Json(json!({"ok": true, "button": store::load_button()}))
}

async fn put_button(Json(b): Json<store::ButtonSettings>) -> ApiResult {
    if !(400..=3000).contains(&b.long_press_ms) {
        return Err(bad("long_press_ms must be 400..3000"));
    }
    if !["level_mode", "level", "disabled"].contains(&b.long_action.as_str()) {
        return Err(bad("long_action must be level_mode, level or disabled"));
    }
    store::write_json(store::BUTTON_FILE, &b).map_err(oops)?;
    runtime::write_status_file();
    Ok(Json(json!({"ok": true, "button": b})))
}

async fn get_cgminer() -> Json<Value> {
    Json(json!({"ok": true, "cgminer": cgminer::load_settings()}))
}

async fn put_cgminer(Json(c): Json<cgminer::CgminerSettings>) -> ApiResult {
    if c.port < 1024 {
        return Err(bad("port must be >= 1024"));
    }
    cgminer::save_settings(&c).map_err(oops)?;
    Ok(Json(json!({"ok": true, "cgminer": c})))
}

async fn get_best() -> Json<Value> {
    // beta.10: the active pool's own coin, not the public Bitcoin explorers
    let tel = runtime::telemetry_snapshot().unwrap_or_default();
    let view = {
        let s = runtime::lock();
        runtime::display_view(&tel, &s.engine)
    };
    let (nd, height) = match view {
        Some(v) => (v.network_difficulty, v.block_height),
        None => {
            let s = runtime::lock();
            (s.net_difficulty, s.block_height)
        }
    };
    let mut v = stats::snapshot();
    v["ok"] = json!(true);
    v["network_difficulty"] = json!(nd);
    v["block_height"] = json!(height);
    Json(v)
}

#[derive(serde::Deserialize)]
struct ResetQ {
    scope: Option<String>,
}

async fn reset_best(Query(q): Query<ResetQ>) -> Json<Value> {
    match q.scope.as_deref() {
        Some("all") => stats::reset_all_time(),
        _ => stats::reset_session(),
    }
    Json(json!({"ok": true}))
}

async fn get_blocks() -> Json<Value> {
    Json(json!({"ok": true, "blocks": store::load_blocks()}))
}

async fn add_block(Json(mut b): Json<store::BlockEntry>) -> ApiResult {
    let mut list = store::load_blocks();
    if b.id.trim().is_empty() {
        b.id = format!("m{}", runtime::unix_now());
    }
    if b.time == 0 {
        b.time = runtime::unix_now() as u64;
    }
    if b.status.is_empty() {
        b.status = "pending".into();
    }
    check_status(&b.status).map_err(bad)?;
    if list.iter().any(|x| x.id == b.id) {
        return Err(bad("duplicate id"));
    }
    list.push(b);
    store::save_blocks(&list).map_err(oops)?;
    Ok(Json(json!({"ok": true, "blocks": list})))
}

fn check_status(s: &str) -> Result<(), String> {
    if ["pending", "confirmed", "orphaned"].contains(&s) { Ok(()) } else { Err("status must be pending, confirmed or orphaned".into()) }
}

async fn put_block(Path(id): Path<String>, Json(v): Json<Value>) -> ApiResult {
    let mut list = store::load_blocks();
    let e = list.iter_mut().find(|x| x.id == id).ok_or((StatusCode::NOT_FOUND, Json(json!({"ok": false, "error": "no such block"}))))?;
    if let Some(s) = v.get("status").and_then(|x| x.as_str()) {
        check_status(s).map_err(bad)?;
        e.status = s.into();
    }
    if let Some(n) = v.get("note").and_then(|x| x.as_str()) {
        e.note = n.chars().take(200).collect();
    }
    if let Some(h) = v.get("height").and_then(|x| x.as_u64()) {
        e.height = Some(h);
    }
    store::save_blocks(&list).map_err(oops)?;
    Ok(Json(json!({"ok": true, "blocks": list})))
}

async fn delete_block(Path(id): Path<String>) -> ApiResult {
    let mut list = store::load_blocks();
    list.retain(|x| x.id != id);
    store::save_blocks(&list).map_err(oops)?;
    Ok(Json(json!({"ok": true, "blocks": list})))
}

/// Live mempool.space check: a block hash on the chain => confirmed; height
/// occupied by a different hash => orphaned; unknown => pending.
async fn check_block(Path(id): Path<String>) -> ApiResult {
    let entry = store::load_blocks().into_iter().find(|x| x.id == id).ok_or((StatusCode::NOT_FOUND, Json(json!({"ok": false, "error": "no such block"}))))?;
    if !entry.coin.is_empty() && entry.coin.to_ascii_uppercase() != "BTC" {
        return Err(bad("live mempool check is only available for BTC blocks"));
    }
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().map_err(oops)?;
    let mut result = String::from("unreachable");
    let mut suggest: Option<&str> = None;
    let hash = entry.hash.trim().to_ascii_lowercase();
    if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
        match client.get(format!("https://mempool.space/api/block/{hash}")).send().await {
            Ok(r) if r.status().is_success() => { result = "on chain".into(); suggest = Some("confirmed"); }
            Ok(r) if r.status() == StatusCode::NOT_FOUND => {
                result = "hash not found on chain".into();
                if let Some(h) = entry.height
                    && let Ok(r2) = client.get(format!("https://mempool.space/api/block-height/{h}")).send().await
                    && r2.status().is_success()
                {
                    result = format!("height {h} is occupied by a different block");
                    suggest = Some("orphaned");
                }
            }
            Ok(r) => result = format!("mempool.space HTTP {}", r.status().as_u16()),
            Err(_) => {}
        }
    } else if let Some(h) = entry.height {
        if let Ok(r) = client.get(format!("https://mempool.space/api/block-height/{h}")).send().await {
            result = if r.status().is_success() { format!("a block exists at height {h}; enter the block hash to compare") } else { format!("no block at height {h} yet") };
        }
    } else {
        return Err(bad("enter a block hash or height first"));
    }
    let mut list = store::load_blocks();
    if let Some(e) = list.iter_mut().find(|x| x.id == id) {
        e.mempool = format!("{result} (unix {})", runtime::unix_now());
        if let Some(s) = suggest {
            e.status = s.into();
        }
    }
    store::save_blocks(&list).map_err(oops)?;
    Ok(Json(json!({"ok": true, "result": result, "blocks": list})))
}

async fn export_backup() -> Response {
    let doc = store::export_backup();
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"hcukos-nano3s-settings.json\""),
        ],
        serde_json::to_string_pretty(&doc).unwrap_or_default(),
    )
        .into_response()
}

async fn import_backup(Json(doc): Json<store::BackupDoc>) -> ApiResult {
    let restored = store::import_backup(&doc).map_err(bad)?;
    {
        let mut s = runtime::lock();
        if let Some(p) = store::load_pools() {
            s.base_pools = p.clone();
            s.engine.set_config(p, runtime::mono());
        }
        for (i, k) in sched::KINDS.iter().enumerate() {
            s.scheds[i] = store::load_sched(k);
            s.active_sched[i] = Some(usize::MAX);
        }
    }
    runtime::step();
    runtime::write_status_file();
    Ok(Json(json!({"ok": true, "restored": restored})))
}

/// Power / mode control: {"action":"pause"|"resume"} or {"mode":"L"|"M"|"H"|quiet|efficient|balanced|max_hash}
async fn control(Json(v): Json<Value>) -> ApiResult {
    let line = if let Some(a) = v.get("action").and_then(|x| x.as_str()) {
        match a {
            "pause" => "pause".to_string(),
            "resume" => "resume".to_string(),
            _ => return Err(bad("action must be pause or resume")),
        }
    } else if let Some(l) = v.get("level").and_then(|x| x.as_str()) {
        let l = match l.to_ascii_lowercase().as_str() {
            "low" | "l" => "low",
            "medium" | "med" | "m" => "medium",
            "high" | "h" => "high",
            _ => return Err(bad("level must be low, medium or high")),
        };
        format!("hc_level:{l}")
    } else if let Some(m) = v.get("mode").and_then(|x| x.as_str()) {
        let p = sched::mode_profile(m).ok_or_else(|| bad("unknown mode"))?;
        format!("auto_tune:{p}")
    } else {
        return Err(bad("expected action or mode"));
    };
    std::fs::write("/tmp/mujina_control", format!("{line}\n")).map_err(oops)?;
    if line.starts_with("auto_tune:") || line.starts_with("hc_level:") {
        let _ = std::fs::write("/tmp/fb_page", "hc-mode\n");
    }
    Ok(Json(json!({"ok": true, "sent": line})))
}

async fn get_device() -> Json<Value> {
    let dev = store::load_device();
    Json(json!({
        "ok": true,
        "device": dev,
        "hostname": runtime::hostname(),
        "ip": runtime::ip_address(),
        "celebration_styles": store::CELEBRATION_STYLES,
    }))
}

static DEVICE_SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

async fn get_fan_curve_auto() -> Json<Value> {
    Json(json!({"ok": true, "fan_curve_auto": store::load_device().fan_curve_auto}))
}

async fn put_fan_curve_auto(Json(v): Json<Value>) -> ApiResult {
    let mode = v.get("fan_curve_auto").and_then(Value::as_str).unwrap_or("");
    if !["floor", "ignore"].contains(&mode) {
        return Err(bad("fan_curve_auto must be floor or ignore"));
    }
    let _guard = DEVICE_SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut d = store::load_device();
    d.fan_curve_auto = mode.to_string();
    d.validate().map_err(bad)?;
    store::save_device(&d).map_err(oops)?;
    runtime::write_status_file();
    Ok(Json(json!({"ok": true, "fan_curve_auto": d.fan_curve_auto})))
}

async fn put_device(Json(v): Json<Value>) -> ApiResult {
    let mut d: store::DeviceSettings = serde_json::from_value(v.clone())
        .map_err(|e| bad(format!("invalid device settings: {e}")))?;
    {
        let _guard = DEVICE_SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Other settings pages omit this field; keep the saved fan-curve mode.
        if v.get("fan_curve_auto").is_none() {
            d.fan_curve_auto = store::load_device().fan_curve_auto;
        }
        // beta.10: same for the graph scale, whose default is now Auto: a save that omits
        // it must not reset a scale the owner chose.
        if v.get("graph_scale_ths").is_none() {
            d.graph_scale_ths = store::load_device().graph_scale_ths;
        }
        // beta.9: pages that save other device settings omit this field; keep the saved value.
        if v.get("auto_restart_hours").is_none() {
            d.auto_restart_hours = store::load_device().auto_restart_hours;
        }
        d.device_name = d.device_name.trim().to_string();
        d.validate().map_err(bad)?;
        store::save_device(&d).map_err(oops)?;
    }
    let host = store::sanitize_hostname(&d.device_name);
    if !host.is_empty() {
        let _ = std::fs::write("/proc/sys/kernel/hostname", &host);
        let _ = std::fs::write("/etc/hostname", format!("{host}\n"));
        let _ = store::atomic_write(&store::path("hostname"), format!("{host}\n").as_bytes());
    }
    runtime::write_status_file();
    Ok(Json(json!({"ok": true, "device": d, "hostname": runtime::hostname()})))
}

// ---------------------------------------------------------------- GitHub OTA

#[derive(Debug, Clone, serde::Serialize)]
struct OtaProgress {
    state: String,
    tag: String,
    downloaded: u64,
    total: u64,
    percent: u8,
    message: String,
}

impl Default for OtaProgress {
    fn default() -> Self {
        Self { state: "idle".into(), tag: String::new(), downloaded: 0, total: 0, percent: 0, message: String::new() }
    }
}

static OTA_STATE: std::sync::OnceLock<std::sync::Mutex<OtaProgress>> = std::sync::OnceLock::new();
fn ota_lock() -> std::sync::MutexGuard<'static, OtaProgress> {
    OTA_STATE.get_or_init(|| std::sync::Mutex::new(OtaProgress::default())).lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(serde::Deserialize)]
struct ReleasesQ {
    prerelease: Option<bool>,
}

async fn github_releases(Query(q): Query<ReleasesQ>) -> ApiResult {
    let include_pre = q.prerelease.unwrap_or(false);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .user_agent("hcukOS-Avalon-Nano3S/0.1.0-beta.11")
        .build()
        .map_err(oops)?;
    let resp = client
        .get(GITHUB_RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| bad(format!("GitHub API unreachable: {e}")))?;
    if !resp.status().is_success() {
        return Err(bad(format!("GitHub API returned HTTP {}", resp.status().as_u16())));
    }
    let raw: Vec<Value> = resp.json().await.map_err(|e| bad(format!("invalid GitHub JSON: {e}")))?;
    let mut releases = Vec::new();
    for r in raw {
        if r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let pre = r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false);
        if pre && !include_pre {
            continue;
        }
        let assets = r.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let bundle = assets.iter().find(|a| {
            let nm = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
            (nm.ends_with(".bin") || nm.ends_with(".mjbundl")) && !nm.ends_with(".zip")
        });
        let Some(asset) = bundle else { continue };
        releases.push(json!({
            "tag_name": r.get("tag_name").and_then(|v| v.as_str()).unwrap_or(""),
            "name": r.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            "prerelease": pre,
            "published_at": r.get("published_at").and_then(|v| v.as_str()).unwrap_or(""),
            "body": r.get("body").and_then(|v| v.as_str()).unwrap_or("").chars().take(1200).collect::<String>(),
            "asset_name": asset.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            "download_url": asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or(""),
            "size": asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
        }));
    }
    Ok(Json(json!({"ok": true, "current": VERSION, "releases": releases})))
}

#[derive(serde::Deserialize)]
struct GithubInstallReq {
    url: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    sha256: Option<String>,
}

async fn github_install(Json(req): Json<GithubInstallReq>) -> ApiResult {
    if !req.url.starts_with(GITHUB_DOWNLOAD_PREFIX) {
        return Err(bad("download URL must come from tadets-hash/hcukOS-Avalon-Nano3S GitHub releases"));
    }
    {
        let mut st = ota_lock();
        if matches!(st.state.as_str(), "downloading" | "verifying" | "applying") {
            return Err(bad("a GitHub OTA install is already in progress"));
        }
        *st = OtaProgress {
            state: "downloading".into(),
            tag: req.tag.clone(),
            downloaded: 0,
            total: 0,
            percent: 0,
            message: "Connecting to GitHub…".into(),
        };
    }
    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(300))
            .user_agent("hcukOS-Avalon-Nano3S/0.1.0-beta.11")
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                let mut st = ota_lock();
                st.state = "error".into();
                st.message = format!("HTTP client error: {e}");
                return;
            }
        };
        let mut resp = match client.get(&req.url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let mut st = ota_lock();
                st.state = "error".into();
                st.message = format!("GitHub download HTTP {}", r.status().as_u16());
                return;
            }
            Err(e) => {
                let mut st = ota_lock();
                st.state = "error".into();
                st.message = format!("Download failed: {e}");
                return;
            }
        };
        let total = resp.content_length().unwrap_or(0);
        {
            let mut st = ota_lock();
            st.total = total;
            st.message = "Updating hcukOS: downloading firmware…".into();
        }
        let mut buf: Vec<u8> = Vec::with_capacity(total.min(32 * 1024 * 1024) as usize);
        while let Ok(Some(chunk)) = resp.chunk().await {
            buf.extend_from_slice(&chunk);
            if buf.len() > 40 * 1024 * 1024 {
                let mut st = ota_lock();
                st.state = "error".into();
                st.message = "Bundle exceeds maximum allowed size".into();
                return;
            }
            let mut st = ota_lock();
            st.downloaded = buf.len() as u64;
            st.percent = if total > 0 { ((st.downloaded * 100) / total).min(99) as u8 } else { 50 };
        }
        {
            let mut st = ota_lock();
            st.state = "applying".into();
            st.percent = 99;
            st.message = "Updating hcukOS: verifying & flashing…".into();
        }
        let body = axum::body::Body::from(buf);
        match crate::api::v0::apply_firmware_bundle_body(body, req.sha256).await {
            Ok(applied) => {
                let mut st = ota_lock();
                st.state = "rebooting".into();
                st.percent = 100;
                st.message = format!("Updating hcukOS: flashed ({}); rebooting…", applied.join(", "));
            }
            Err((_, msg)) => {
                let mut st = ota_lock();
                st.state = "error".into();
                st.message = msg;
            }
        }
    });
    Ok(Json(json!({"ok": true, "state": "downloading"})))
}

async fn github_status() -> Json<Value> {
    let st = ota_lock().clone();
    Json(json!({"ok": true, "ota": st}))
}


/// beta.9: on-device hashrate history for the dashboard graphs.
async fn get_history() -> Json<Value> {
    Json(super::hrhist::to_json())
}
