//! hcukOS Swarm — Tabit-style LAN miner discovery & fleet monitor.
//!
//! Persists the fleet IP list in `/data/userconfig/hcukos-swarm.json` and
//! probes both hcukOS Nano 3S (`/api/v0/hcukos/status`) and AxeOS / hcukOS
//! NerdQX / Bitaxe / BitForge / CYD / Procyon (`/api/system/info`).

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use super::store;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SwarmConfig {
    pub ips: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwarmMiner {
    pub ip: String,
    pub online: bool,
    pub is_self: bool,
    pub name: String,
    pub model: String,
    pub firmware: String,
    pub hashrate_ghs: f64,
    pub power_w: Option<f64>,
    pub temp_c: Option<f64>,
    pub fan_pct: Option<f64>,
    pub best_diff: String,
    pub uptime_secs: u64,
    pub pool: String,
}

pub fn load_config() -> SwarmConfig {
    store::read_json::<SwarmConfig>(store::SWARM_FILE).unwrap_or_default()
}

pub fn save_config(cfg: &SwarmConfig) -> std::io::Result<()> {
    store::write_json(store::SWARM_FILE, cfg)
}

pub fn normalize_ip(raw: &str) -> Result<String, String> {
    let s = raw.trim().trim_start_matches("http://").trim_start_matches("https://");
    let host = s.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
    let ip: Ipv4Addr = host.parse().map_err(|_| format!("invalid IPv4 address: {raw:?}"))?;
    Ok(ip.to_string())
}

pub fn add_ip(raw: &str) -> Result<SwarmConfig, String> {
    let ip = normalize_ip(raw)?;
    let mut cfg = load_config();
    if !cfg.ips.contains(&ip) {
        if cfg.ips.len() >= 128 {
            return Err("swarm limit reached (128 miners)".into());
        }
        cfg.ips.push(ip);
        save_config(&cfg).map_err(|e| e.to_string())?;
    }
    Ok(cfg)
}

pub fn remove_ip(raw: &str) -> Result<SwarmConfig, String> {
    let ip = normalize_ip(raw)?;
    let mut cfg = load_config();
    cfg.ips.retain(|x| x != &ip);
    save_config(&cfg).map_err(|e| e.to_string())?;
    Ok(cfg)
}

fn fmt_diff_short(d: f64) -> String {
    if !(d > 0.0) {
        return "0".into();
    }
    for (u, s) in [(1e12, "T"), (1e9, "G"), (1e6, "M"), (1e3, "K")] {
        if d >= u {
            return format!("{:.2}{}", d / u, s);
        }
    }
    format!("{:.0}", d)
}

fn parse_nano3s(ip: &str, v: &serde_json::Value, is_self: bool) -> Option<SwarmMiner> {
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        return None;
    }
    let name = v
        .get("device_name")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("hostname").and_then(|x| x.as_str()))
        .unwrap_or(ip)
        .to_string();
    let ver = v.get("version").and_then(|x| x.as_str()).unwrap_or("");
    let ths = v.get("hashrate_ths").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let best = v
        .get("best")
        .and_then(|b| b.get("all_time_best"))
        .and_then(|x| x.as_f64())
        .map(fmt_diff_short)
        .unwrap_or_else(|| "0".into());
    let pool = v
        .get("active_pool")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("active_pool_url").and_then(|x| x.as_str()))
        .unwrap_or("")
        .to_string();
    Some(SwarmMiner {
        ip: ip.into(),
        online: true,
        is_self,
        name,
        model: "Avalon Nano 3S".into(),
        firmware: if ver.is_empty() { "hcukOS".into() } else { format!("hcukOS {ver}") },
        hashrate_ghs: ths * 1000.0,
        power_w: v.get("power_w").and_then(|x| x.as_f64()),
        temp_c: v.get("temp_max").and_then(|x| x.as_f64()).or_else(|| v.get("temp_avg").and_then(|x| x.as_f64())),
        fan_pct: v.get("fan_duty").and_then(|x| x.as_f64()),
        best_diff: best,
        uptime_secs: v.get("uptime_secs").and_then(|x| x.as_u64()).unwrap_or(0),
        pool,
    })
}

fn parse_axeos(ip: &str, v: &serde_json::Value, is_self: bool) -> Option<SwarmMiner> {
    // Must look like an AxeOS / hcukOS / ESP-Miner / Procyon JSON object
    if v.get("hashRate").is_none() && v.get("ASICModel").is_none() && v.get("deviceModel").is_none() && v.get("version").is_none() {
        return None;
    }
    let name = v
        .get("deviceName")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| v.get("hostname").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()))
        .unwrap_or(ip)
        .to_string();
    let model = v
        .get("deviceModel")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("ASICModel").and_then(|x| x.as_str()))
        .or_else(|| v.get("boardVersion").and_then(|x| x.as_str()))
        .unwrap_or("AxeOS Miner")
        .to_string();
    let firmware = v
        .get("version")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("axeOSVersion").and_then(|x| x.as_str()))
        .unwrap_or("AxeOS")
        .to_string();
    let ghs = v.get("hashRate").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let best = match v.get("bestDiff") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Number(n)) => fmt_diff_short(n.as_f64().unwrap_or(0.0)),
        _ => "0".into(),
    };
    let pool = v
        .get("stratumURL")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Some(SwarmMiner {
        ip: ip.into(),
        online: true,
        is_self,
        name,
        model,
        firmware,
        hashrate_ghs: ghs,
        power_w: v.get("power").and_then(|x| x.as_f64()),
        temp_c: v.get("temp").and_then(|x| x.as_f64()),
        fan_pct: v.get("fanspeed").and_then(|x| x.as_f64()),
        best_diff: best,
        uptime_secs: v.get("uptimeSeconds").and_then(|x| x.as_u64()).unwrap_or(0),
        pool,
    })
}

async fn probe_one(client: &reqwest::Client, ip: &str, self_ip: &str) -> Option<SwarmMiner> {
    let is_self = !self_ip.is_empty() && ip == self_ip;
    // Try hcukOS Nano 3S endpoint first
    if let Ok(resp) = client.get(format!("http://{ip}/api/v0/hcukos/status")).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                if let Some(m) = parse_nano3s(ip, &v, is_self) {
                    return Some(m);
                }
            }
        }
    }
    // Fallback to AxeOS / NerdQX / Bitaxe / BitForge / CYD / Procyon
    if let Ok(resp) = client.get(format!("http://{ip}/api/system/info")).send().await {
        if resp.status().is_success() {
            if let Ok(v) = resp.json::<serde_json::Value>().await {
                if let Some(m) = parse_axeos(ip, &v, is_self) {
                    return Some(m);
                }
            }
        }
    }
    None
}

fn offline_entry(ip: &str, self_ip: &str) -> SwarmMiner {
    SwarmMiner {
        ip: ip.into(),
        online: false,
        is_self: !self_ip.is_empty() && ip == self_ip,
        name: ip.into(),
        model: "Offline".into(),
        firmware: "–".into(),
        hashrate_ghs: 0.0,
        power_w: None,
        temp_c: None,
        fan_pct: None,
        best_diff: "–".into(),
        uptime_secs: 0,
        pool: String::new(),
    }
}

pub async fn poll_fleet(self_ip: &str) -> Vec<SwarmMiner> {
    let cfg = load_config();
    let mut ips = cfg.ips;
    if !self_ip.is_empty() && !ips.iter().any(|x| x == self_ip) {
        ips.insert(0, self_ip.to_string());
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_millis(1600))
        .connect_timeout(Duration::from_millis(900))
        .build()
    {
        Ok(c) => c,
        Err(_) => return ips.iter().map(|ip| offline_entry(ip, self_ip)).collect(),
    };
    let sem = Arc::new(Semaphore::new(16));
    let mut handles = Vec::with_capacity(ips.len());
    for ip in ips {
        let c = client.clone();
        let s = sem.clone();
        let sip = self_ip.to_string();
        handles.push(tokio::spawn(async move {
            let _permit = s.acquire_owned().await.ok();
            probe_one(&c, &ip, &sip)
                .await
                .unwrap_or_else(|| offline_entry(&ip, &sip))
        }));
    }
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(m) = h.await {
            out.push(m);
        }
    }
    out.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| b.hashrate_ghs.partial_cmp(&a.hashrate_ghs).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.ip.cmp(&b.ip))
    });
    out
}

pub async fn scan_lan(self_ip: &str, subnet_override: Option<&str>) -> Result<Vec<SwarmMiner>, String> {
    let base_ip = subnet_override
        .and_then(|s| s.trim().strip_suffix('.').or(Some(s.trim())))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            let parts: Vec<&str> = self_ip.split('.').collect();
            if parts.len() == 4 {
                format!("{}.{}.{}", parts[0], parts[1], parts[2])
            } else {
                String::new()
            }
        });
    let octets: Vec<u8> = base_ip.split('.').filter_map(|p| p.parse::<u8>().ok()).collect();
    if octets.len() != 3 {
        return Err("could not determine /24 LAN subnet (pass e.g. 192.168.50)".into());
    }
    let prefix = format!("{}.{}.{}", octets[0], octets[1], octets[2]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(900))
        .connect_timeout(Duration::from_millis(450))
        .build()
        .map_err(|e| e.to_string())?;
    let sem = Arc::new(Semaphore::new(32));
    let mut handles = Vec::with_capacity(254);
    for host in 1u8..=254u8 {
        let ip = format!("{prefix}.{host}");
        let c = client.clone();
        let s = sem.clone();
        let sip = self_ip.to_string();
        handles.push(tokio::spawn(async move {
            let _permit = s.acquire_owned().await.ok();
            probe_one(&c, &ip, &sip).await
        }));
    }
    let mut found = Vec::new();
    for h in handles {
        if let Ok(Some(m)) = h.await {
            found.push(m);
        }
    }
    let mut cfg = load_config();
    for m in &found {
        if !cfg.ips.contains(&m.ip) && cfg.ips.len() < 128 {
            cfg.ips.push(m.ip.clone());
        }
    }
    let _ = save_config(&cfg);
    found.sort_by(|a, b| {
        b.hashrate_ghs
            .partial_cmp(&a.hashrate_ghs)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.ip.cmp(&b.ip))
    });
    Ok(found)
}
