//! Read-only CGMiner-compatible API on TCP :4028 for HashWatcher and other
//! monitoring apps. Response layouts follow Canaan's Avalon Nano 3S API
//! (canaan-sdk apps/miner/miner_core/api): both plain-text commands
//! (\`estats\`) and JSON (\`{"command":"estats"}\`) are accepted.
//!
//! Strictly read-only: any command that would change the miner (ascset,
//! addpool, switchpool, reboot, ...) is refused with "Access denied".

use serde::{Deserialize, Serialize};

use super::{runtime, sched, store};

pub const DEFAULT_PORT: u16 = 4028;
const SETTINGS_FILE: &str = "hcukos-cgminer.json";
const AM_VER: &str = "hcukOS-nano3s-0.1.0-beta.11";
const CGMINER_VER: &str = "4.11.1";
const API_VER: &str = "3.7";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CgminerSettings {
    pub enabled: bool,
    pub port: u16,
}
impl Default for CgminerSettings {
    fn default() -> Self {
        Self { enabled: true, port: DEFAULT_PORT }
    }
}
pub fn load_settings() -> CgminerSettings {
    store::read_json::<CgminerSettings>(SETTINGS_FILE).unwrap_or_default()
}
pub fn save_settings(s: &CgminerSettings) -> std::io::Result<()> {
    store::write_json(SETTINGS_FILE, s)
}

/// Snapshot of live telemetry used to build replies (injectable for tests).
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub elapsed: u64,
    pub when: u64,
    pub ghs: f64,
    pub ghs_avg: f64,
    pub temp_avg: i32,
    pub temp_max: i32,
    pub fan_rpm: i32,
    pub fan_pct: i32,
    pub power_w: f64,
    pub accepted: u64,
    pub rejected: u64,
    pub best_share: f64,
    pub mode: String,
    pub mode_letter: String,
    pub paused: bool,
    pub mac: String,
    pub dna: String,
    pub net_difficulty: f64,
    pub block_height: u64,
    pub pools: Vec<PoolSnap>,
}

#[derive(Debug, Clone, Default)]
pub struct PoolSnap {
    pub url: String,
    pub user: String,
    pub active: bool,
    pub accepted: u64,
    pub rejected: u64,
    pub priority: i32,
}

fn kv(path: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .map(|s| s.lines().filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect())
        .unwrap_or_default()
}
fn get<'a>(k: &'a [(String, String)], key: &str) -> &'a str {
    k.iter().find(|(a, _)| a == key).map(|(_, v)| v.as_str()).unwrap_or("")
}

pub fn live_snapshot() -> Snapshot {
    let live = kv("/tmp/nano3s_live.txt");
    let fan = kv("/tmp/fan_status");
    let t = runtime::telemetry_snapshot().unwrap_or_default();
    let ghs: f64 = get(&live, "hashrate_ghs").parse().unwrap_or(t.hashrate as f64 / 1e9);
    let mode = get(&live, "autotune_mode").to_string();
    let mac = std::fs::read_to_string("/sys/class/net/wlan0/address").map(|s| s.trim().replace(':', "")).unwrap_or_default();
    let (net, height, pools) = {
        let s = runtime::lock();
        let st = s.engine.status(runtime::mono());
        let mut pools = Vec::new();
        for (i, slot) in s.engine.cfg.slots.iter().enumerate() {
            if !slot.primary.configured() {
                continue;
            }
            let state = st.get(i).map(|x| x.state).unwrap_or("idle");
            let src = |url: &str| t.sources.iter().find(|x| x.url.as_deref().map(super::pools::norm_url) == Some(super::pools::norm_url(url)));
            let p = src(&slot.primary.url);
            pools.push(PoolSnap {
                url: slot.primary.url.clone(),
                user: slot.primary.user.clone(),
                active: p.map(|x| x.connected).unwrap_or(false) && state == "online",
                accepted: p.map(|x| x.accepted).unwrap_or(0),
                rejected: p.map(|x| x.rejected).unwrap_or(0),
                priority: (i * 2) as i32,
            });
            if slot.backup_usable() {
                let b = src(&slot.backup.ep.url);
                pools.push(PoolSnap {
                    url: slot.backup.ep.url.clone(),
                    user: slot.backup.ep.user.clone(),
                    active: b.map(|x| x.connected).unwrap_or(false) && state == "on_backup",
                    accepted: b.map(|x| x.accepted).unwrap_or(0),
                    rejected: b.map(|x| x.rejected).unwrap_or(0),
                    priority: (i * 2 + 1) as i32,
                });
            }
        }
        // beta.10: the active pool's own coin difficulty / height (was always Bitcoin's)
        match runtime::display_view(&t, &s.engine) {
            Some(v) => (v.network_difficulty.unwrap_or(0.0), v.block_height.unwrap_or(0), pools),
            None => (s.net_difficulty.unwrap_or(0.0), s.block_height.unwrap_or(0), pools),
        }
    };
    let best = super::stats::snapshot()["all_time_best"].as_f64().unwrap_or(0.0);
    Snapshot {
        elapsed: t.uptime_secs,
        when: runtime::unix_now().max(0) as u64,
        ghs,
        ghs_avg: ghs,
        temp_avg: get(&live, "temp_avg").parse::<f64>().unwrap_or(0.0).round() as i32,
        temp_max: get(&live, "temp_max").parse::<f64>().unwrap_or(0.0).round() as i32,
        fan_rpm: get(&fan, "rpm").parse().unwrap_or(0),
        fan_pct: get(&fan, "duty").parse().unwrap_or(0),
        power_w: get(&live, "power_w").parse().unwrap_or(0.0),
        accepted: t.sources.iter().map(|x| x.accepted).sum(),
        rejected: t.sources.iter().map(|x| x.rejected).sum(),
        best_share: best,
        mode_letter: sched::mode_letter(&mode).to_string(),
        mode,
        paused: get(&live, "paused") == "1" || t.paused,
        mac,
        dna: String::new(),
        net_difficulty: net,
        block_height: height,
        pools,
    }
}

/// Parse a request into (command, parameter, is_json).
pub fn parse_request(req: &str) -> (String, String, bool) {
    let body = req.trim_start_matches([' ', '\t', '\r', '\n', '\0']);
    let body = body.trim_end_matches(['\0', '\r', '\n', ' ']);
    if body.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
        let cmd = v.get("command").and_then(|c| c.as_str()).unwrap_or("").to_ascii_lowercase();
        let param = v
            .get("parameter")
            .map(|p| match p {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        (cmd, param, true)
    } else {
        let (c, p) = body.split_once('|').unwrap_or((body, ""));
        (c.trim().to_ascii_lowercase(), p.trim().to_string(), false)
    }
}

fn safe(s: &str) -> String {
    s.replace(['|', ','], "_")
}

fn status_text(s: &Snapshot, st: char, code: u32, msg: &str) -> String {
    format!("STATUS={st},When={},Code={code},Msg={msg},Description=AvalonMiner {AM_VER}|", s.when)
}
fn status_json(s: &Snapshot, code: u32, msg: &str) -> serde_json::Value {
    serde_json::json!([{"STATUS":"S","When":s.when,"Code":code,"Msg":msg,"Description":format!("AvalonMiner {AM_VER}")}])
}

fn mhs(ghs: f64) -> f64 {
    ghs * 1000.0
}

fn workmode(s: &Snapshot) -> i32 {
    match s.mode_letter.as_str() {
        "L" => 0,
        "M" => 1,
        "H" => 2,
        _ => -1,
    }
}

fn mm_id0(s: &Snapshot) -> String {
    let state = if s.paused { "In Idle" } else { "In Work" };
    let pw = s.power_w.round().max(0.0) as i64;
    format!(
        "Ver[Nano3s-{AM_VER}] DNA[{}] Elapsed[{}] Temp[{}] TMax[{}] TAvg[{}] Fan1[{}] FanR[{}%] PS[0 {} 0 0 0 0 {}] GHSspd[{:.2}] GHSmm[{:.2}] GHSavg[{:.2}] WU[{:.2}] SYSTEMSTATU[Work: {}, Hash Board: 1] WORKMODE[{}] WORKLEVEL[0] HCLMODE[{}] HCLLEVEL[{}] MAC[{}] POOLS[{}]",
        s.dna,
        s.elapsed,
        s.temp_max,
        s.temp_max,
        s.temp_avg,
        s.fan_rpm,
        s.fan_pct,
        pw,
        pw,
        s.ghs,
        s.ghs,
        s.ghs_avg,
        if s.elapsed > 0 { s.accepted as f64 / s.elapsed as f64 * 60.0 } else { 0.0 },
        state,
        workmode(s),
        s.mode,
        s.mode_letter,
        s.mac,
        s.pools.len(),
    )
}

const READ_ONLY: [&str; 14] = [
    "version", "summary", "pools", "devs", "edevs", "stats", "estats", "devdetails", "coin", "config", "lcd", "litestats", "check", "hcukos",
];

/// Build the reply for one request. Always terminated like cgminer (text:
/// trailing '|', JSON: no NUL needed for TCP close).
pub fn handle(req: &str, s: &Snapshot) -> String {
    let (cmd, param, json) = parse_request(req);
    let denied = !READ_ONLY.contains(&cmd.as_str());
    if denied {
        let known_write = ["ascset", "addpool", "switchpool", "enablepool", "disablepool", "removepool", "reboot", "restart", "quit", "ascenable", "ascdisable", "privileged", "poolpriority", "setconfig", "lcdon", "lcdoff", "time", "netset"].contains(&cmd.as_str());
        return if json {
            let (code, msg) = if known_write { (45, "Access denied to '?' command".to_string()) } else { (14, "Invalid command".to_string()) };
            serde_json::json!({"STATUS":[{"STATUS":"E","When":s.when,"Code":code,"Msg":msg,"Description":format!("AvalonMiner {AM_VER}")}],"id":1}).to_string()
        } else if known_write {
            format!("STATUS=E,When={},Code=45,Msg=Access denied to '{cmd}' command,Description=AvalonMiner {AM_VER}|", s.when)
        } else {
            format!("STATUS=E,When={},Code=14,Msg=Invalid command|", s.when)
        };
    }
    let _ = param;
    if json { json_reply(&cmd, s) } else { text_reply(&cmd, s) }
}

fn pool_status(p: &PoolSnap) -> &'static str {
    if p.active { "Alive" } else { "Dead" }
}

fn text_reply(cmd: &str, s: &Snapshot) -> String {
    let m = mhs(s.ghs);
    let ma = mhs(s.ghs_avg);
    match cmd {
        "version" => format!(
            "{}VERSION,CGMiner={CGMINER_VER},API={API_VER},AvalonMiner={AM_VER},PROD=Avalon Nano3s,MODEL=Nano3s,HWTYPE=MM3v1,SWTYPE=hcukOS,FWVERSION={AM_VER},DNA={},MAC={},UPAPI=2|",
            status_text(s, 'S', 22, "CGMiner versions"), s.dna, s.mac
        ),
        "summary" => format!(
            "{}SUMMARY,Elapsed={},MHS av={ma:.2},MHS 5s={m:.2},MHS 1m={m:.2},MHS 5m={m:.2},MHS 15m={m:.2},Found Blocks=0,Getworks={},Accepted={},Rejected={},Hardware Errors=0,Utility={:.2},Discarded=0,Stale=0,Get Failures=0,Local Work={},Remote Failures=0,Network Blocks={},Total MH={:.4},Work Utility={:.2},Difficulty Accepted={:.8},Difficulty Rejected={:.8},Difficulty Stale=0.00000000,Best Share={:.0},Device Hardware%=0.0000,Device Rejected%=0.0000,Pool Rejected%={:.4},Pool Stale%=0.0000,Last getwork=0|",
            status_text(s, 'S', 11, "Summary"),
            s.elapsed, s.accepted + s.rejected, s.accepted, s.rejected,
            utility(s), s.accepted, s.block_height, ma * s.elapsed as f64,
            utility(s), s.accepted as f64, s.rejected as f64, s.best_share, rej_pct(s)
        ),
        "devs" | "edevs" => format!(
            "{}ASC=0,Name=AVALON,ID=0,Enabled=Y,Status={},Temperature={:.2},MHS av={ma:.2},MHS 5s={m:.2},MHS 1m={m:.2},MHS 5m={m:.2},MHS 15m={m:.2},Accepted={},Rejected={},Hardware Errors=0,Utility={:.2},Last Share Pool=0,Last Share Time=0,Total MH={:.4},Diff1 Work={:.0},Difficulty Accepted={:.8},Difficulty Rejected={:.8},Last Share Difficulty=0.00000000,Last Valid Work=0,Device Hardware%=0.0000,Device Rejected%=0.0000,Device Elapsed={:.0}|",
            status_text(s, 'S', 9, "1 ASC(s)"),
            if s.paused { "Idle" } else { "Alive" },
            s.temp_max as f64, s.accepted, s.rejected, utility(s), ma * s.elapsed as f64, s.accepted as f64,
            s.accepted as f64, s.rejected as f64, s.elapsed as f64
        ),
        "pools" => {
            if s.pools.is_empty() {
                return format!("STATUS=E,When={},Code=8,Msg=No pools,Description=AvalonMiner {AM_VER}|", s.when);
            }
            let mut out = format!("{}{}", status_text(s, 'S', 7, &format!("{} Pool(s)", s.pools.len())), "");
            for (i, p) in s.pools.iter().enumerate() {
                out.push_str(&format!(
                    "POOL={i},URL={},Status={},Priority={},Quota=1,Long Poll=N,Getworks={},Accepted={},Rejected={},Works=0,Discarded=0,Stale=0,Get Failures=0,Remote Failures=0,User={},Last Share Time=0,Diff1 Shares={:.0},Proxy Type=,Proxy=,Difficulty Accepted={:.8},Difficulty Rejected={:.8},Difficulty Stale=0.00000000,Last Share Difficulty=0.00000000,Work Difficulty=0.00000000,Has Stratum=true,Stratum Active={},Stratum URL={},Stratum Difficulty=0.00000000,Has Vmask=true,Has GBT=false,Best Share={:.0},Pool Rejected%=0.0000,Pool Stale%=0.0000,Bad Work=0,Current Block Height={},Current Block Version=0|",
                    safe(&p.url), pool_status(p), p.priority, p.accepted + p.rejected, p.accepted, p.rejected, safe(&p.user),
                    p.accepted as f64, p.accepted as f64, p.rejected as f64,
                    if p.active { "true" } else { "false" }, safe(&p.url), s.best_share, s.block_height
                ));
            }
            out
        }
        "stats" | "estats" => format!(
            "{}STATS=0,ID=AVALON0,Elapsed={},Calls=0,Wait=0.000000,Max=0.000000,Min=99999999.000000,MM ID0={},MM Count=1,Nonce Mask=25|STATS=1,ID=POOL0,Elapsed={},Calls=0,Wait=0.000000,Max=0.000000,Min=99999999.000000,Pool Calls=0,Pool Attempts=0,Pool Wait=0.000000,Pool Max=0.000000,Pool Min=99999999.000000,Pool Av=0.000000,Work Had Roll Time=false,Work Can Roll=false,Work Had Expire=false,Work Roll Time=0,Work Diff=0.00000000,Min Diff=0.00000000,Max Diff=0.00000000,Min Diff Count=0,Max Diff Count=0,Times Sent={},Bytes Sent=0,Times Recv={},Bytes Recv=0,Net Bytes Sent=0,Net Bytes Recv=0|",
            status_text(s, 'S', 70, "CGMiner stats"), s.elapsed, mm_id0(s), s.elapsed, s.accepted + s.rejected, s.accepted
        ),
        "litestats" => format!("{}MM ID0={},MM Count=1,Nonce Mask=25|", status_text(s, 'S', 70, "AvalonMiner stats"), mm_id0(s)),
        "devdetails" => format!("{}DEVDETAILS=0,Name=AVALON,ID=0,Driver=avalon,Kernel=,Model=Nano3s,Device Path=|", status_text(s, 'S', 69, "Device Details")),
        "coin" => format!("{}COIN,Hash Method=sha256,Current Block Time=0.000000,Current Block Hash=,LP=true,Network Difficulty={:.8}|", status_text(s, 'S', 78, "AvalonMiner coin"), s.net_difficulty),
        "config" => format!("{}CONFIG,ASC Count=1,PGA Count=0,Pool Count={},Strategy=Failover,Log Interval=5,Device Code=AVALON,OS=Linux,Hotplug=None|", status_text(s, 'S', 33, "AvalonMiner config"), s.pools.len()),
        "lcd" => format!("{}LCD,Elapsed={},GHS av={:.2},TAvg={},TMax={},FanR={}%,Mode={}({}),Accepted={},Rejected={},Best Share={:.0},Power={:.1}W|", status_text(s, 'S', 7, "LCD"), s.elapsed, s.ghs_avg, s.temp_avg, s.temp_max, s.fan_pct, s.mode, s.mode_letter, s.accepted, s.rejected, s.best_share, s.power_w),
        "check" => format!("{}CHECK,Exists=Y,Access=Y|", status_text(s, 'S', 72, "Check command")),
        "hcukos" => format!("{}HCUKOS,Version={},Mode={},Level={},Power={:.1},Active pools={}|", status_text(s, 'S', 7, "hcukOS"), store::VERSION, s.mode, s.mode_letter, s.power_w, s.pools.iter().filter(|p| p.active).count()),
        _ => format!("STATUS=E,When={},Code=14,Msg=Invalid command|", s.when),
    }
}

fn utility(s: &Snapshot) -> f64 {
    if s.elapsed > 0 { s.accepted as f64 / s.elapsed as f64 * 60.0 } else { 0.0 }
}
fn rej_pct(s: &Snapshot) -> f64 {
    let t = s.accepted + s.rejected;
    if t > 0 { s.rejected as f64 * 100.0 / t as f64 } else { 0.0 }
}

fn json_reply(cmd: &str, s: &Snapshot) -> String {
    let m = mhs(s.ghs);
    let ma = mhs(s.ghs_avg);
    let (status, key, val): (serde_json::Value, &str, serde_json::Value) = match cmd {
        "version" => (
            status_json(s, 22, "CGMiner versions"),
            "VERSION",
            serde_json::json!([{"CGMiner":CGMINER_VER,"API":API_VER,"AvalonMiner":AM_VER,"PROD":"Avalon Nano3s","MODEL":"Nano3s","HWTYPE":"MM3v1","SWTYPE":"hcukOS","FWVERSION":AM_VER,"DNA":s.dna,"MAC":s.mac,"UPAPI":"2"}]),
        ),
        "summary" => (
            status_json(s, 11, "Summary"),
            "SUMMARY",
            serde_json::json!([{"Elapsed":s.elapsed,"MHS av":ma,"MHS 5s":m,"MHS 1m":m,"MHS 5m":m,"MHS 15m":m,"Found Blocks":0,"Accepted":s.accepted,"Rejected":s.rejected,"Hardware Errors":0,"Utility":utility(s),"Stale":0,"Network Blocks":s.block_height,"Total MH":ma * s.elapsed as f64,"Best Share":s.best_share,"Pool Rejected%":rej_pct(s)}]),
        ),
        "devs" | "edevs" => (
            status_json(s, 9, "1 ASC(s)"),
            "DEVS",
            serde_json::json!([{"ASC":0,"Name":"AVALON","ID":0,"Enabled":"Y","Status": if s.paused {"Idle"} else {"Alive"},"Temperature":s.temp_max,"MHS av":ma,"MHS 5s":m,"MHS 1m":m,"MHS 5m":m,"MHS 15m":m,"Accepted":s.accepted,"Rejected":s.rejected,"Hardware Errors":0,"Utility":utility(s)}]),
        ),
        "pools" => (
            status_json(s, 7, &format!("{} Pool(s)", s.pools.len())),
            "POOLS",
            serde_json::Value::Array(
                s.pools
                    .iter()
                    .enumerate()
                    .map(|(i, p)| serde_json::json!({"POOL":i,"URL":p.url,"Status":pool_status(p),"Priority":p.priority,"Accepted":p.accepted,"Rejected":p.rejected,"User":p.user,"Stratum Active":p.active,"Stratum URL":p.url,"Best Share":s.best_share}))
                    .collect(),
            ),
        ),
        "stats" | "estats" | "litestats" => {
            let pw = s.power_w.round().max(0.0) as i64;
            (
                status_json(s, 70, "CGMiner stats"),
                "STATS",
                serde_json::json!([
                    {
                        "STATS":0,"ID":"AVALON0","Elapsed":s.elapsed,"Calls":0,"Wait":0.0,"Max":0.0,"Min":99999999.0,
                        "MM ID0":mm_id0(s),"MM Count":1,"Nonce Mask":25,
                        "Ver":format!("Nano3s-{AM_VER}"),"Elapsed_s":s.elapsed,
                        "TAvg":s.temp_avg,"TMax":s.temp_max,"Fan1":s.fan_rpm,"FanR":s.fan_pct,
                        "PS":[0, pw, 0, 0, 0, 0, pw],
                        "GHSmm":s.ghs,"GHSavg":s.ghs_avg,"WORKMODE":workmode(s),"WORKLEVEL":0,
                        "HCLMODE":s.mode,"HCLLEVEL":s.mode_letter,"Power":s.power_w
                    },
                    {
                        "STATS":1,"ID":"POOL0","Elapsed":s.elapsed,"Calls":0,"Wait":0.0,"Max":0.0,"Min":99999999.0,
                        "Pool Calls":0,"Pool Attempts":0,"Pool Wait":0.0,"Pool Max":0.0,"Pool Min":99999999.0,"Pool Av":0.0,
                        "Work Had Roll Time":false,"Work Can Roll":false,"Work Had Expire":false,"Work Roll Time":0,
                        "Work Diff":0.0,"Min Diff":0.0,"Max Diff":0.0,"Min Diff Count":0,"Max Diff Count":0,
                        "Times Sent":s.accepted + s.rejected,"Bytes Sent":0,"Times Recv":s.accepted,"Bytes Recv":0,
                        "Net Bytes Sent":0,"Net Bytes Recv":0
                    }
                ]),
            )
        },
        "devdetails" => (
            status_json(s, 69, "Device Details"),
            "DEVDETAILS",
            serde_json::json!([{"DEVDETAILS":0,"Name":"AVALON","ID":0,"Driver":"avalon","Kernel":"","Model":"Nano3s","Device Path":""}]),
        ),
        "coin" => (
            status_json(s, 78, "AvalonMiner coin"),
            "COIN",
            serde_json::json!([{"Hash Method":"sha256","Current Block Time":0.0,"Current Block Hash":"","LP":"true","Network Difficulty":s.net_difficulty}]),
        ),
        "config" => (
            status_json(s, 33, "AvalonMiner config"),
            "CONFIG",
            serde_json::json!([{"ASC Count":1,"PGA Count":0,"Pool Count":s.pools.len(),"Strategy":"Failover","Log Interval":5,"Device Code":"AVALON","OS":"Linux","Hotplug":"None"}]),
        ),
        _ => (
            status_json(s, 7, "hcukOS"),
            "HCUKOS",
            serde_json::json!([{"Version":store::VERSION,"Mode":s.mode,"Level":s.mode_letter,"Power":s.power_w}]),
        ),
    };
    let mut obj = serde_json::Map::new();
    obj.insert("STATUS".into(), status);
    obj.insert(key.into(), val);
    obj.insert("id".into(), serde_json::json!(1));
    serde_json::Value::Object(obj).to_string()
}

/// Run the TCP server; re-reads the enable setting, so the web toggle
/// applies without a reboot.
pub async fn serve(shutdown: tokio_util::sync::CancellationToken) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut listener: Option<(u16, tokio::net::TcpListener)> = None;
    loop {
        let cfg = load_settings();
        if !cfg.enabled {
            listener = None;
        } else if listener.as_ref().map(|(p, _)| *p != cfg.port).unwrap_or(true) {
            match tokio::net::TcpListener::bind(("0.0.0.0", cfg.port)).await {
                Ok(l) => listener = Some((cfg.port, l)),
                Err(e) => {
                    tracing::warn!("hcukOS cgminer API: cannot bind port {}: {e}", cfg.port);
                    listener = None;
                }
            }
        }
        let Some((_, l)) = listener.as_ref() else {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {}
            }
            continue;
        };
        tokio::select! {
            _ = shutdown.cancelled() => return,
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {}
            acc = l.accept() => {
                if let Ok((mut sock, _)) = acc {
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 4096];
                        let mut data = Vec::new();
                        loop {
                            match tokio::time::timeout(std::time::Duration::from_secs(3), sock.read(&mut buf)).await {
                                Ok(Ok(0)) => break,
                                Ok(Ok(n)) => {
                                    data.extend_from_slice(&buf[..n]);
                                    // request complete when JSON closes or newline/NUL seen or plain command arrived
                                    let txt = String::from_utf8_lossy(&data);
                                    let t = txt.trim_start();
                                    if data.len() >= 4096 || txt.contains('\n') || data.contains(&0)
                                        || (!t.starts_with('{') && !t.is_empty())
                                        || (t.starts_with('{') && serde_json::from_str::<serde_json::Value>(t.trim_end_matches('\0')).is_ok())
                                    {
                                        break;
                                    }
                                }
                                _ => break,
                            }
                        }
                        if data.is_empty() {
                            return;
                        }
                        let req = String::from_utf8_lossy(&data).to_string();
                        let snap = live_snapshot();
                        let mut reply = handle(&req, &snap);
                        if parse_request(&req).2 {
                            // cgminer JSON replies are NUL terminated
                        } else {
                            reply.push('\0');
                        }
                        let _ = sock.write_all(reply.as_bytes()).await;
                        let _ = sock.shutdown().await;
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot {
            elapsed: 3600,
            when: 1_790_000_000,
            ghs: 5310.0,
            ghs_avg: 5290.0,
            temp_avg: 51,
            temp_max: 55,
            fan_rpm: 4820,
            fan_pct: 62,
            power_w: 98.0,
            accepted: 18342,
            rejected: 12,
            best_share: 4.21e9,
            mode: "Balanced".into(),
            mode_letter: "M".into(),
            paused: false,
            mac: "aabbccddeeff".into(),
            dna: "0123456789abcdef".into(),
            net_difficulty: 1.1e14,
            block_height: 880000,
            pools: vec![
                PoolSnap { url: "stratum+tcp://p1:3333".into(), user: "worker1".into(), active: true, accepted: 100, rejected: 1, priority: 0 },
                PoolSnap { url: "stratum+tcp://b1:3333".into(), user: "worker1".into(), active: false, accepted: 0, rejected: 0, priority: 1 },
            ],
        }
    }

    #[test]
    fn parse_plain_and_json() {
        assert_eq!(parse_request("estats"), ("estats".into(), "".into(), false));
        assert_eq!(parse_request("summary\n"), ("summary".into(), "".into(), false));
        assert_eq!(parse_request("{\"command\":\"estats\"}"), ("estats".into(), "".into(), true));
        assert_eq!(parse_request("check|summary"), ("check".into(), "summary".into(), false));
    }

    #[test]
    fn text_commands_match_canaan_layout() {
        let s = snap();
        let v = handle("version", &s);
        assert!(v.starts_with("STATUS=S,"));
        for f in ["VERSION,", "PROD=Avalon Nano3s", "MODEL=Nano3s", "MAC=aabbccddeeff"] {
            assert!(v.contains(f), "{f} missing in {v}");
        }
        let sum = handle("summary", &s);
        assert!(sum.contains("SUMMARY,Elapsed=3600"));
        assert!(sum.contains("MHS av=5290000.00"));
        assert!(sum.contains("Accepted=18342,Rejected=12"));
        assert!(sum.contains("Best Share=4210000000"));
        let p = handle("pools", &s);
        assert!(p.contains("POOL=0,URL=stratum+tcp://p1:3333,Status=Alive"));
        assert!(p.contains("POOL=1,URL=stratum+tcp://b1:3333,Status=Dead"));
        for c in ["stats", "estats"] {
            let e = handle(c, &s);
            assert!(e.contains("STATS=0,ID=AVALON0"));
            assert!(e.contains("MM ID0=Ver[Nano3s-"));
            assert!(e.contains("GHSmm[5310.00]"));
            assert!(e.contains("TMax[55]"));
            assert!(e.contains("Fan1[4820]"));
            assert!(e.contains("FanR[62%]"));
            assert!(e.contains("HCLLEVEL[M]"));
            assert!(e.contains("WORKMODE[1]"));
        }
        for c in ["devs", "edevs"] {
            assert!(handle(c, &s).contains("ASC=0,Name=AVALON"));
        }
        assert!(handle("devdetails", &s).contains("DEVDETAILS=0,Name=AVALON"));
        assert!(handle("devdetails", &s).contains("Model=Nano3s"));
    }

    #[test]
    fn json_commands_match_canaan_layout() {
        let s = snap();
        for c in ["version", "summary", "pools", "stats", "estats", "devs", "edevs", "devdetails"] {
            let r = handle(&format!("{{\"command\":\"{c}\"}}"), &s);
            let v: serde_json::Value = serde_json::from_str(&r).unwrap_or_else(|e| panic!("{c}: {e}: {r}"));
            assert_eq!(v["STATUS"][0]["STATUS"], "S", "{c}");
            assert_eq!(v["id"], 1);
            let key = match c {
                "version" => "VERSION",
                "summary" => "SUMMARY",
                "pools" => "POOLS",
                "devs" | "edevs" => "DEVS",
                "devdetails" => "DEVDETAILS",
                _ => "STATS",
            };
            assert!(v[key].is_array(), "{c} missing {key}");
        }
        let v: serde_json::Value = serde_json::from_str(&handle("{\"command\":\"version\"}", &s)).unwrap();
        assert_eq!(v["VERSION"][0]["CGMiner"], "4.11.1");
        assert_eq!(v["VERSION"][0]["PROD"], "Avalon Nano3s");
        assert_eq!(v["VERSION"][0]["MODEL"], "Nano3s");
        let v: serde_json::Value = serde_json::from_str(&handle("{\"command\":\"estats\"}", &s)).unwrap();
        assert_eq!(v["STATS"].as_array().unwrap().len(), 2);
        assert_eq!(v["STATS"][0]["ID"], "AVALON0");
        assert_eq!(v["STATS"][1]["ID"], "POOL0");
        assert_eq!(v["STATS"][0]["HCLLEVEL"], "M");
        assert_eq!(v["STATS"][0]["Fan1"], 4820);
        assert_eq!(v["STATS"][0]["PS"][6], 98);
        assert!(v["STATS"][0]["MM ID0"].as_str().unwrap().contains("PS[0 98 0 0 0 0 98]"));
        assert!(v["STATS"][0]["GHSmm"].as_f64().unwrap() > 5300.0);
        let v: serde_json::Value = serde_json::from_str(&handle("{\"command\":\"summary\"}", &s)).unwrap();
        assert_eq!(v["SUMMARY"][0]["Accepted"], 18342);
    }

    #[test]
    fn writes_are_refused() {
        let s = snap();
        assert!(handle("ascset|0,reboot,0", &s).contains("Access denied"));
        assert!(handle("{\"command\":\"addpool\"}", &s).contains("\"STATUS\":\"E\""));
        assert!(handle("frobnicate", &s).contains("Invalid command"));
    }

    #[test]
    fn enabled_by_default() {
        assert!(CgminerSettings::default().enabled);
        assert_eq!(CgminerSettings::default().port, 4028);
    }
}
