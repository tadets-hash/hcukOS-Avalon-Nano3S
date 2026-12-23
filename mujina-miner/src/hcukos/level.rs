//! hcukOS Nano 3S: hardware power level (L/M/H) persistence + fault
//! classification. Shared by the board driver (device) and host unit tests.

use std::io;
use std::path::{Path, PathBuf};

/// Path of Mujina's persisted tuning state (same file the web tuning uses).
pub fn tuning_conf_path() -> PathBuf {
    crate::pool_config::userconfig_dir().join("tuning.conf")
}

/// Calibrated anchor for a hardware level: (pll0..3 MHz, core voltage mV).
pub fn level_anchor(level: &str) -> Option<([u32; 4], u32)> {
    match level.trim().to_ascii_lowercase().as_str() {
        "low" | "l" => Some(([210, 230, 250, 270], 3392)),
        "medium" | "med" | "m" => Some(([338, 358, 378, 398], 3496)),
        "high" | "h" => Some(([420, 440, 460, 480], 3704)),
        _ => None,
    }
}

/// L -> M -> H -> L (same order as the front-button long press).
pub fn next_level(cur: char) -> &'static str {
    match cur.to_ascii_uppercase() {
        'L' => "medium",
        'M' => "high",
        _ => "low",
    }
}

/// Persist a hardware level exactly like a manual web tune: the anchor
/// frequencies + voltage are stored and AutoTune / target loops are turned
/// off, while every other key in tuning.conf is kept.
pub fn persist_level_to(path: &Path, level: &str) -> io::Result<()> {
    let Some((f, v)) = level_anchor(level) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unknown level"));
    };
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let drop_keys = [
        "freq0", "freq1", "freq2", "freq3", "voltage_mv", "auto_tune_profile",
        "owner_tune_profile", "power_target_w", "temp_target_c", "autotune_hashrate_target_ths",
    ];
    let mut out = String::new();
    for line in old.lines() {
        let key = line.split_once('=').map(|(k, _)| k.trim()).unwrap_or("");
        if drop_keys.contains(&key) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.push_str(&format!(
        "freq0={}\nfreq1={}\nfreq2={}\nfreq3={}\nvoltage_mv={}\n",
        f[0], f[1], f[2], f[3], v
    ));
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_file_name("tuning.conf.tmp-hc");
    {
        use io::Write;
        let mut fh = std::fs::File::create(&tmp)?;
        fh.write_all(out.as_bytes())?;
        fh.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn persist_level(level: &str) -> io::Result<()> {
    persist_level_to(&tuning_conf_path(), level)
}

/// Level stored in tuning.conf: from the persisted anchor frequencies
/// (manual), or None when AutoTune owns the miner / nothing persisted.
pub fn persisted_level_from(path: &Path) -> Option<char> {
    let s = std::fs::read_to_string(path).ok()?;
    let mut f0 = None;
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == "auto_tune_profile" && !v.trim().is_empty() {
                return None;
            }
            if k.trim() == "freq0" {
                f0 = v.trim().parse::<u32>().ok();
            }
        }
    }
    f0.map(|f| if f <= 280 { 'L' } else if f <= 405 { 'M' } else { 'H' })
}

/// Inputs for fault classification (read from /tmp/nano3s_live.txt and
/// /tmp/fan_status by the runtime).
#[derive(Debug, Clone, Default)]
pub struct FaultInputs {
    pub have_live: bool,
    pub uptime_secs: u64,
    pub paused: bool,
    pub temp_max: Option<f64>,
    pub fan_rpm: Option<i64>,
    pub fan_duty: Option<i64>,
    pub voltage_mv: Option<i64>,
    pub ipc_connected: Option<bool>,
    pub asics_total: Option<i64>,
    pub hashrate_ghs: Option<f64>,
}

pub const FAN_FAULT_SECS: u64 = 20;
pub const ZERO_HASH_SECS: u64 = 180;
pub const BOOT_GRACE_SECS: u64 = 120;

/// Raw (instantaneous) fault: "" | "therm" | "fan" | "pwr" | "asic".
/// Priority: overheat, power, fan, ASIC/comms.
pub fn classify_fault(i: &FaultInputs, fan_zero_secs: u64, zero_hash_secs: u64) -> &'static str {
    if !i.have_live {
        return "";
    }
    if i.temp_max.map(|t| t >= 95.0).unwrap_or(false) {
        return "therm";
    }
    if let Some(v) = i.voltage_mv
        && v > 0
        && !(2800..=4100).contains(&v)
    {
        return "pwr";
    }
    if !i.paused {
        let fan_stopped = i.fan_rpm == Some(0) && i.fan_duty.map(|d| d > 0).unwrap_or(true);
        if fan_stopped && fan_zero_secs >= FAN_FAULT_SECS && i.uptime_secs >= BOOT_GRACE_SECS {
            return "fan";
        }
        if i.ipc_connected == Some(false) && i.uptime_secs >= BOOT_GRACE_SECS {
            return "asic";
        }
        if i.asics_total == Some(0) && i.uptime_secs >= BOOT_GRACE_SECS {
            return "asic";
        }
        if i.hashrate_ghs == Some(0.0) && zero_hash_secs >= ZERO_HASH_SECS && i.uptime_secs >= BOOT_GRACE_SECS {
            return "asic";
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hcukos-level-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn button_level_cycle_persists_and_reloads() {
        let d = tmpdir("cycle");
        let p = d.join("tuning.conf");
        std::fs::write(&p, "chip_tune=on\nauto_fan_target_c=60\nauto_tune_profile=balanced\nfreq0=338\n").unwrap();
        // start at M (balanced anchor), long presses: M->H, H->L, L->M
        let mut cur = 'M';
        let mut seen = Vec::new();
        for _ in 0..3 {
            let nxt = next_level(cur);
            persist_level_to(&p, nxt).unwrap();
            // "reboot": reload from disk
            let loaded = persisted_level_from(&p).expect("level persisted");
            seen.push(loaded);
            cur = loaded;
        }
        assert_eq!(seen, vec!['H', 'L', 'M']);
        let s = std::fs::read_to_string(&p).unwrap();
        assert!(s.contains("freq0=338\nfreq1=358\nfreq2=378\nfreq3=398\n"), "{s}");
        assert!(s.contains("voltage_mv=3496"), "{s}");
        assert!(!s.contains("auto_tune_profile"), "manual level turns AutoTune off: {s}");
        assert!(s.contains("chip_tune=on") && s.contains("auto_fan_target_c=60"), "other keys kept: {s}");
    }

    #[test]
    fn level_anchors_match_web_hardware_levels() {
        assert_eq!(level_anchor("low"), Some(([210, 230, 250, 270], 3392)));
        assert_eq!(level_anchor("M"), Some(([338, 358, 378, 398], 3496)));
        assert_eq!(level_anchor("high"), Some(([420, 440, 460, 480], 3704)));
        assert_eq!(level_anchor("turbo"), None);
        let d = tmpdir("bad");
        assert!(persist_level_to(&d.join("tuning.conf"), "turbo").is_err());
    }

    fn healthy() -> FaultInputs {
        FaultInputs {
            have_live: true,
            uptime_secs: 600,
            paused: false,
            temp_max: Some(65.0),
            fan_rpm: Some(4800),
            fan_duty: Some(60),
            voltage_mv: Some(3496),
            ipc_connected: Some(true),
            asics_total: Some(12),
            hashrate_ghs: Some(6100.0),
        }
    }

    #[test]
    fn fault_classification() {
        assert_eq!(classify_fault(&healthy(), 0, 0), "");
        assert_eq!(classify_fault(&FaultInputs::default(), 99, 999), "");
        let mut f = healthy();
        f.temp_max = Some(96.0);
        assert_eq!(classify_fault(&f, 0, 0), "therm");
        let mut f = healthy();
        f.fan_rpm = Some(0);
        assert_eq!(classify_fault(&f, 5, 0), "", "fan must be stopped for a while");
        assert_eq!(classify_fault(&f, 25, 0), "fan");
        f.paused = true;
        assert_eq!(classify_fault(&f, 25, 0), "", "no fan fault while paused");
        let mut f = healthy();
        f.voltage_mv = Some(2400);
        assert_eq!(classify_fault(&f, 0, 0), "pwr");
        let mut f = healthy();
        f.voltage_mv = Some(0);
        assert_eq!(classify_fault(&f, 0, 0), "", "0 = not reported");
        let mut f = healthy();
        f.ipc_connected = Some(false);
        assert_eq!(classify_fault(&f, 0, 0), "asic");
        let mut f = healthy();
        f.hashrate_ghs = Some(0.0);
        assert_eq!(classify_fault(&f, 0, 60), "");
        assert_eq!(classify_fault(&f, 0, 200), "asic");
        let mut f = healthy();
        f.ipc_connected = Some(false);
        f.uptime_secs = 30;
        assert_eq!(classify_fault(&f, 0, 0), "", "boot grace");
        // priority
        let mut f = healthy();
        f.temp_max = Some(97.0);
        f.fan_rpm = Some(0);
        assert_eq!(classify_fault(&f, 30, 0), "therm");
    }
}
