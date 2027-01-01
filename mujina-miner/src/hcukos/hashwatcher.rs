//! beta.4 (NANO-09): read-only AxeOS-compatible telemetry for HashWatcher.
//!
//! HashWatcher's logs show it polling the Nano 3S as an AxeOS device:
//! `ws://<ip>/api/ws` ("bad response from the server") and HTTP 404 for
//! system info / ASIC settings / statistics. The CGMiner :4028 API already
//! answers correctly, but HashWatcher never gets past the AxeOS path.
//!
//! This module serves `GET /api/system/info` (AxeOS field names) and a
//! minimal RFC 6455 server on `/api/ws` and `/api/ws/live` that pushes
//! `{"event":"update","data":{...}}` frames in the AxeOS format.
//! Nothing here can change miner state.

use axum::{
    Json,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{runtime, stats, store, web::VERSION};

fn kv_file(path: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .map(|s| {
            s.lines()
                .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
                .collect()
        })
        .unwrap_or_default()
}
fn kv<'a>(v: &'a [(String, String)], k: &str) -> &'a str {
    v.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn split_url(u: &str) -> (String, u16) {
    let s = u.trim();
    let s = s.split("://").nth(1).unwrap_or(s);
    match s.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().unwrap_or(3333)),
        None => (s.to_string(), 3333),
    }
}

/// AxeOS-shaped system info built from the same telemetry the hcukOS dashboard uses.
pub fn system_info() -> Value {
    let tel = runtime::telemetry_snapshot().unwrap_or_default();
    let live = kv_file("/tmp/nano3s_live.txt");
    let fan = kv_file("/tmp/fan_status");
    let s = runtime::lock();
    let (label, url, _coin) = runtime::active_pool(&tel, &s.engine);
    let accepted: u64 = tel.sources.iter().map(|x| x.accepted).sum();
    let rejected: u64 = tel.sources.iter().map(|x| x.rejected).sum();
    let ghs: f64 = kv(&live, "hashrate_ghs").parse().unwrap_or(0.0);
    let ghs = if ghs > 0.0 { ghs } else { tel.hashrate as f64 / 1e9 };
    let dev = store::load_device();
    let host = runtime::hostname();
    let name = if dev.device_name.trim().is_empty() { host.clone() } else { dev.device_name.trim().to_string() };
    let (pool_host, pool_port) = split_url(&url);
    let user = s
        .engine
        .cfg
        .slots
        .iter()
        .find(|sl| sl.primary.url == url)
        .map(|sl| sl.primary.user.clone())
        .unwrap_or_default();
    let best = stats::snapshot();
    let best_diff = best.get("all_time_best").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let sess_diff = best.get("session_best").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let temp_avg: f64 = kv(&live, "temp_avg").parse().unwrap_or(0.0);
    let temp_max: f64 = kv(&live, "temp_max").parse().unwrap_or(temp_avg);
    let power: f64 = kv(&live, "power_w").parse().unwrap_or(0.0);
    let total = accepted + rejected;
    let err_pct = if total > 0 { rejected as f64 * 100.0 / total as f64 } else { 0.0 };
    let pools: Vec<Value> = tel
        .sources
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let source_url = src.url.as_deref().unwrap_or("");
            let (h, p) = split_url(source_url);
            let owner = s.engine.describe_url(source_url);
            json!({"id": i, "stratumURL": h, "stratumPort": p, "connected": src.connected,
                   "sharesAccepted": src.accepted, "sharesRejected": src.rejected,
                   "slot": owner.map(|(slot, _)| slot),
                   "isBackup": matches!(owner, Some((_, true)))})
        })
        .collect();
    let connected = tel.sources.iter().any(|x| x.connected);
    let mut info = json!({
        "power": power,
        "voltage": 0,
        "current": 0,
        "temp": temp_avg,
        "temp2": temp_max,
        "vrTemp": 0,
        "hashRate": ghs,
        "hashRate_1m": ghs,
        "hashRate_10m": ghs,
        "hashRate_1h": ghs,
        "expectedHashrate": ghs,
        "errorPercentage": err_pct,
        "sharesAccepted": accepted,
        "sharesRejected": rejected,
        "bestDiff": best_diff,
        "bestSessionDiff": sess_diff,
        "freeHeap": 0,
        "uptimeSeconds": tel.uptime_secs,
        "miningPaused": tel.paused || kv(&live, "paused") == "1",
        "fanspeed": kv(&fan, "duty").parse::<f64>().unwrap_or(0.0),
        "fanrpm": kv(&fan, "rpm").parse::<f64>().unwrap_or(0.0),
        "wifiStatus": "Connected!",
        "isUsingFallbackStratum": runtime::using_backup(&tel, &s.engine),
        "stratumURL": pool_host,
        "stratumPort": pool_port,
        "stratumUser": user,
        "poolName": label,
        "poolConnectionInfo": if connected { "Connected" } else { "Disconnected" },
        "ASICModel": "A3197S",
        "deviceModel": "Avalon Nano 3S",
        "smallCoreCount": 0,
        "asicCount": 12,
        "version": format!("hcukOS v{VERSION}"),
        "axeOSVersion": format!("hcukOS v{VERSION}"),
        "hostname": host,
        "deviceName": name,
        "macAddr": "",
        "ipv4": runtime::ip_address(),
        "pools": pools,
    });
    if let Some(o) = info.as_object_mut() {
        // beta.10: the active pool's own coin difficulty / height (was always Bitcoin's)
        if let Some(i) = runtime::configured_primary(&s.engine) {
            let (h, p) = split_url(&s.engine.cfg.slots[i].primary.url);
            o.insert("configuredStratumURL".into(), json!(h));
            o.insert("configuredStratumPort".into(), json!(p));
        }
        match runtime::display_view(&tel, &s.engine) {
            Some(v) => {
                o.insert("networkDifficulty".into(), json!(v.network_difficulty));
                o.insert("blockHeight".into(), json!(v.block_height));
            }
            None => {
                o.insert("networkDifficulty".into(), json!(s.net_difficulty));
                o.insert("blockHeight".into(), json!(s.block_height));
            }
        }
        o.insert("blockFound".into(), json!(0));
        o.insert("showNewBlock".into(), json!(false));
        o.insert("frequency".into(), json!(kv(&live, "pll0").parse::<f64>().unwrap_or(0.0)));
        o.insert("coreVoltage".into(), json!(0));
    }
    info
}

fn cors(mut r: Response) -> Response {
    r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    r.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    r
}

pub async fn get_system_info() -> Response {
    cors(Json(system_info()).into_response())
}

pub async fn get_asic() -> Response {
    cors(Json(json!({"ASICModel": "A3197S", "deviceModel": "Avalon Nano 3S", "asicCount": 12,
        "defaultFrequency": 0, "frequencyOptions": [], "defaultVoltage": 0, "voltageOptions": []}))
    .into_response())
}

// ---------------------------------------------------------------- SHA-1 + base64 (handshake only)

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn accept_key(key: &str) -> String {
    let mut v = key.trim().as_bytes().to_vec();
    v.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64(&sha1(&v))
}

fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 10);
    f.push(0x80 | opcode);
    if payload.len() < 126 {
        f.push(payload.len() as u8);
    } else if payload.len() <= 0xFFFF {
        f.push(126);
        f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        f.push(127);
        f.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    f.extend_from_slice(payload);
    f
}

async fn serve_ws(upgraded: hyper::upgrade::Upgraded) {
    let mut io = TokioIo::new(upgraded);
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
    let mut buf = [0u8; 1024];
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3600);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let msg = json!({"event": "update", "data": system_info()}).to_string();
                if io.write_all(&frame(0x1, msg.as_bytes())).await.is_err() { break; }
            }
            r = io.read(&mut buf) => {
                match r {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // Close frame from client -> reply close and stop. Ping -> pong (payload ignored if masked; fine for monitors).
                        if n >= 1 && buf[0] & 0x0f == 0x8 {
                            let _ = io.write_all(&frame(0x8, &[])).await;
                            break;
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(deadline) => {
                let _ = io.write_all(&frame(0x8, &[])).await;
                break;
            }
        }
    }
    let _ = io.shutdown().await;
}

pub async fn ws_handler(req: Request) -> Response {
    let key = req
        .headers()
        .get("sec-websocket-key")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let upgrade = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("websocket"))
        .unwrap_or(false);
    let Some(key) = key.filter(|_| upgrade) else {
        // Plain GET (e.g. a browser or probe): answer with the same JSON instead of 404.
        return cors(Json(system_info()).into_response());
    };
    let Some(on) = req.extensions().get::<OnUpgrade>().cloned() else {
        return (StatusCode::UPGRADE_REQUIRED, "websocket upgrade unavailable").into_response();
    };
    tokio::spawn(async move {
        if let Ok(up) = on.await {
            serve_ws(up).await;
        }
    });
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(header::CONNECTION, "Upgrade")
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-accept", accept_key(&key))
        .body(axum::body::Body::empty())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_key() {
        // RFC 6455 section 1.3 example
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn sha1_known_vectors() {
        let hex = |b: [u8; 20]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(sha1(b"The quick brown fox jumps over the lazy dog")),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn text_frame_header() {
        let f = frame(1, b"hi");
        assert_eq!(f, vec![0x81, 2, b'h', b'i']);
        let big = frame(1, &vec![0u8; 200]);
        assert_eq!(&big[..4], &[0x81, 126, 0, 200]);
    }

    #[test]
    fn split_pool_url() {
        assert_eq!(split_url("stratum+tcp://stratum.directpool.io:3333"), ("stratum.directpool.io".into(), 3333));
        assert_eq!(split_url(""), ("".into(), 3333));
    }
}
