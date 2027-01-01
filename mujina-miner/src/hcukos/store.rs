//! hcukOS Nano 3S persisted settings. Everything hcukOS writes lives under
//! `/data/userconfig/` (never `/mntapp`). `MUJINA_USERCONFIG` redirects the
//! directory for host tests, matching Mujina's own pool config.

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{pools::PoolSet, sched::Timetable};

pub const VERSION: &str = "v0.1.0-beta.11";
pub const CREDIT: &str = "Designed, directed, and hardware-tested by @HashChaserUK · Built with Grok Bot";

pub fn dir() -> PathBuf {
    crate::pool_config::userconfig_dir()
}
pub fn path(name: &str) -> PathBuf {
    dir().join(name)
}

pub fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp-hcukos");
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

pub fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    let s = std::fs::read_to_string(path(name)).ok()?;
    serde_json::from_str(&s).ok()
}

pub fn write_json<T: Serialize>(name: &str, v: &T) -> io::Result<()> {
    let mut s = serde_json::to_vec_pretty(v)?;
    s.push(b'\n');
    atomic_write(&path(name), &s)
}

pub const POOLS_FILE: &str = "hcukos-pools.json";
pub const LCD_FILE: &str = "hcukos-lcd.json";
pub const BUTTON_FILE: &str = "hcukos-button.json";
pub const LOGO_RAW: &str = "hcukos-lcd-logo.565a";
pub const LOGO_PNG: &str = "hcukos-lcd-logo.png";
pub const BLOCKS_FILE: &str = "hcukos-blocks.json";
pub const DEVICE_FILE: &str = "hcukos-device.json";
pub const SWARM_FILE: &str = "hcukos-swarm.json";
pub const HEADER_LOGO_FILE: &str = "hcukos-header-logo.bin";

pub fn sched_file(kind: &str) -> String {
    format!("hcukos-sched-{kind}.json")
}

pub fn load_pools_from(file: &std::path::Path) -> Option<PoolSet> {
    let s = std::fs::read_to_string(file).ok()?;
    serde_json::from_str::<PoolSet>(&s).ok().map(|p| p.normalized())
}
pub fn write_json_to<T: Serialize>(file: &std::path::Path, v: &T) -> io::Result<()> {
    let mut s = serde_json::to_vec_pretty(v)?;
    s.push(b'\n');
    atomic_write(file, &s)
}
pub fn load_pools() -> Option<PoolSet> {
    load_pools_from(&path(POOLS_FILE))
}
pub fn save_pools(p: &PoolSet) -> io::Result<()> {
    write_json(POOLS_FILE, p)
}
pub fn load_sched(kind: &str) -> Timetable {
    read_json::<Timetable>(&sched_file(kind)).unwrap_or_default()
}
pub fn save_sched(kind: &str, t: &Timetable) -> io::Result<()> {
    write_json(&sched_file(kind), t)
}

/// LCD customisation (web UI -> nano3s_ui).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LcdSettings {
    /// hcukos | cyan | amber | cyber
    pub theme: String,
    pub rotation: u16,
    /// seconds each carousel page stays on screen
    pub dwell_sec: u16,
    /// carousel on/off (off = stay on the page chosen by button/web)
    pub carousel: bool,
    /// enabled pages, in carousel order
    pub pages: Vec<String>,
    /// 0..100 (GPIO25 backlight is on/off: 0 = off, >0 = on)
    pub brightness: u8,
    pub show_logo: bool,
    /// show the L/M/H badge on the stats page
    pub show_mode_badge: bool,
    pub clock_24h: bool,
    /// show the carousel page dots
    #[serde(default = "yes")]
    pub show_dots: bool,
    /// screen timeout in minutes of no button/web activity; 0 = always on
    #[serde(default)]
    pub timeout_min: u16,
    /// LCD Quiet Hours (independent of the LCD scheduler)
    #[serde(default)]
    pub quiet_enabled: bool,
    /// Bit 0 = Monday ... bit 6 = Sunday (day the window starts)
    #[serde(default = "alldays")]
    pub quiet_days: u8,
    #[serde(default = "quiet_start_default")]
    pub quiet_start: String,
    #[serde(default = "quiet_end_default")]
    pub quiet_end: String,
    #[serde(default = "tz_default")]
    pub quiet_tz: String,
    /// off | dim | clock
    #[serde(default = "quiet_mode_default")]
    pub quiet_mode: String,
    #[serde(default = "yes")]
    pub wake_on_block: bool,
    /// beta.9: default on, so a New Personal Best alert wakes the LCD from sleep / dim.
    #[serde(default = "yes")]
    pub wake_on_best: bool,
    /// LCD theme follows the web UI theme
    #[serde(default)]
    pub follow_web_theme: bool,
    /// last web UI theme (hcukos | dark | cyber), used when follow_web_theme
    #[serde(default = "web_theme_default")]
    pub web_theme: String,
}

fn yes() -> bool { true }
fn alldays() -> u8 { 0x7f }
fn quiet_start_default() -> String { "23:00".into() }
fn quiet_end_default() -> String { "07:00".into() }
fn tz_default() -> String { "Europe/London".into() }
fn quiet_mode_default() -> String { "off".into() }
fn web_theme_default() -> String { "hcukos".into() }

/// Map a web UI theme to the matching LCD theme.
pub fn lcd_theme_for_web(web: &str) -> &'static str {
    match web {
        "cyber" => "cyber",
        _ => "hcukos",
    }
}

/// Is the quiet-hours window active at unix time UTC?
pub fn quiet_active(l: &LcdSettings, utc: i64) -> bool {
    if !l.quiet_enabled {
        return false;
    }
    let (wd, minute, _) = super::sched::local_day_minute(&l.quiet_tz, utc);
    let prev = (wd + 6) % 7;
    let (Some(s), Some(e)) = (super::sched::parse_hhmm(&l.quiet_start), super::sched::parse_hhmm(&l.quiet_end)) else {
        return false;
    };
    let on = |d: u8| l.quiet_days & (1 << d) != 0;
    if s == e {
        on(wd)
    } else if s < e {
        on(wd) && minute >= s && minute < e
    } else {
        (on(wd) && minute >= s) || (on(prev) && minute < e)
    }
}

pub const LCD_PAGES: [&str; 7] = ["stats", "mode", "split", "best", "network", "clock", "splash"];
pub const LCD_THEMES: [&str; 4] = ["hcukos", "cyan", "amber", "cyber"];

impl Default for LcdSettings {
    fn default() -> Self {
        Self {
            theme: "hcukos".into(),
            rotation: 0,
            dwell_sec: 10,
            carousel: true,
            pages: LCD_PAGES[..6].iter().map(|s| s.to_string()).collect(),
            brightness: 80,
            show_logo: true,
            show_mode_badge: true,
            clock_24h: true,
            show_dots: true,
            timeout_min: 0,
            quiet_enabled: false,
            quiet_days: 0x7f,
            quiet_start: quiet_start_default(),
            quiet_end: quiet_end_default(),
            quiet_tz: tz_default(),
            quiet_mode: quiet_mode_default(),
            wake_on_block: true,
            wake_on_best: true,
            follow_web_theme: false,
            web_theme: web_theme_default(),
        }
    }
}

impl LcdSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !LCD_THEMES.contains(&self.theme.as_str()) {
            return Err(format!("unknown theme {:?}", self.theme));
        }
        if ![0, 90, 180, 270].contains(&self.rotation) {
            return Err("rotation must be 0, 90, 180 or 270".into());
        }
        if !(3..=300).contains(&self.dwell_sec) {
            return Err("dwell must be 3..300 seconds".into());
        }
        if self.brightness > 100 {
            return Err("brightness must be 0..100".into());
        }
        if self.pages.is_empty() {
            return Err("enable at least one page".into());
        }
        for p in &self.pages {
            if !LCD_PAGES.contains(&p.as_str()) {
                return Err(format!("unknown page {p:?}"));
            }
        }
        if self.timeout_min > 60 {
            return Err("screen timeout must be 0 (always on) or 1..60 minutes".into());
        }
        if !["off", "dim", "clock"].contains(&self.quiet_mode.as_str()) {
            return Err("quiet hours mode must be off, dim or clock".into());
        }
        if super::sched::parse_hhmm(&self.quiet_start).is_none() || super::sched::parse_hhmm(&self.quiet_end).is_none() {
            return Err("quiet hours start/end must be HH:MM".into());
        }
        if self.quiet_days == 0 || self.quiet_days > 0x7f {
            return Err("quiet hours needs at least one day".into());
        }
        if !super::sched::TIMEZONES.contains(&self.quiet_tz.as_str()) {
            return Err(format!("unknown timezone {:?}", self.quiet_tz));
        }
        if !["hcukos", "dark", "cyber"].contains(&self.web_theme.as_str()) {
            return Err("web theme must be hcukos, dark or cyber".into());
        }
        Ok(())
    }
}

pub fn load_lcd() -> LcdSettings {
    let mut l = read_json::<LcdSettings>(LCD_FILE).unwrap_or_default();
    // beta.9 one-time migration: earlier betas saved "wake on new best" = off as the
    // default, so the alert never woke a sleeping / dimmed LCD. Turn it on once;
    // the user can still switch it off afterwards (the marker stops a second migration).
    const MIG: &str = "hcukos-lcd-wakebest-beta9";
    if !path(MIG).exists() {
        if path(LCD_FILE).exists() && !l.wake_on_best {
            l.wake_on_best = true;
            let _ = write_json(LCD_FILE, &l);
        }
        let _ = std::fs::write(path(MIG), b"1
");
    }
    l
}

/// Front-button behaviour.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ButtonSettings {
    /// buzzer on button actions: long-press mode change (and short-press click)
    pub chirp: bool,
    /// long-press threshold, ms
    pub long_press_ms: u32,
    /// level_mode (default) | level | disabled
    #[serde(default = "long_default")]
    pub long_action: String,
}
fn long_default() -> String {
    "level_mode".into()
}
impl Default for ButtonSettings {
    fn default() -> Self {
        Self { chirp: true, long_press_ms: 800, long_action: long_default() }
    }
}
pub fn load_button() -> ButtonSettings {
    read_json::<ButtonSettings>(BUTTON_FILE).unwrap_or_default()
}

/// Blocks-found list with manual status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockEntry {
    pub id: String,
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub coin: String,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub pool: String,
    #[serde(default)]
    pub difficulty: f64,
    /// pending | confirmed | orphaned
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub note: String,
    /// last live mempool check result
    #[serde(default)]
    pub mempool: String,
}

pub fn load_blocks() -> Vec<BlockEntry> {
    read_json::<Vec<BlockEntry>>(BLOCKS_FILE).unwrap_or_default()
}
pub fn save_blocks(b: &[BlockEntry]) -> io::Result<()> {
    write_json(BLOCKS_FILE, &b)
}

pub const CELEBRATION_STYLES: [&str; 5] = ["confetti", "forge_sparks", "shooting_star", "forcefield", "off"];

pub const GRAPH_SCALES: [u16; 5] = [0, 6, 7, 8, 10];
pub const BEST_ALERT_DURATIONS: [u32; 4] = [0, 15, 60, 300];
pub const HEADER_LOGO_MODES: [&str; 3] = ["default", "custom", "hidden"];

fn default_graph_scale() -> u16 { 0 }
fn default_fan_curve_auto() -> String { "floor".into() }
fn default_header_logo_mode() -> String { "default".into() }

/// Unified device name, custom pool-wallet link overrides, celebration styles,
/// dashboard preferences, alert duration, and web header logo mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSettings {
    pub device_name: String,
    pub pool_link_overrides: String,
    pub best_celebration: String,
    pub block_celebration: String,
    /// Fixed outer ring / top scale in TH/s for Hashrate Clock & Classic views (0 = Auto, default 0 = Auto since beta.10).
    #[serde(default = "default_graph_scale")]
    pub graph_scale_ths: u16,
    /// Show the 12-chip per-chip health grid card on the main Dashboard (default true).
    #[serde(default = "yes")]
    pub show_chip_grid: bool,
    /// New all-time best alert duration in seconds (0 = stay until dismissed on both web & LCD).
    #[serde(default)]
    pub best_alert_sec: u32,
    /// Web header logo mode: "default" | "custom" | "hidden".
    #[serde(default = "default_header_logo_mode")]
    pub header_logo_mode: String,
    /// Fan curve in Auto mode: "floor" (default) uses the saved curve as a
    /// minimum fan duty; "ignore" lets the chip-temperature thermostat run alone.
    #[serde(default = "default_fan_curve_auto")]
    pub fan_curve_auto: String,
    /// beta.9: Auto Restart after this many hours of uptime (0 = off, default). 1..=5000.
    #[serde(default)]
    pub auto_restart_hours: u32,
}

impl Default for DeviceSettings {
    fn default() -> Self {
        Self {
            device_name: String::new(),
            pool_link_overrides: String::new(),
            best_celebration: "forge_sparks".into(),
            block_celebration: "confetti".into(),
            graph_scale_ths: 0,
            show_chip_grid: true,
            best_alert_sec: 0,
            header_logo_mode: "default".into(),
            fan_curve_auto: default_fan_curve_auto(),
            auto_restart_hours: 0,
        }
    }
}

impl DeviceSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.device_name.chars().count() > 48 {
            return Err("device_name must be <= 48 characters".into());
        }
        if self.pool_link_overrides.len() > 4096 {
            return Err("pool_link_overrides too long".into());
        }
        if !CELEBRATION_STYLES.contains(&self.best_celebration.as_str()) {
            return Err(format!("unknown best_celebration {:?}", self.best_celebration));
        }
        if !CELEBRATION_STYLES.contains(&self.block_celebration.as_str()) {
            return Err(format!("unknown block_celebration {:?}", self.block_celebration));
        }
        if !GRAPH_SCALES.contains(&self.graph_scale_ths) {
            return Err(format!("graph_scale_ths must be one of 0(Auto), 6, 7, 8, 10"));
        }
        if !BEST_ALERT_DURATIONS.contains(&self.best_alert_sec) {
            return Err(format!("best_alert_sec must be 0, 15, 60 or 300"));
        }
        if !["floor", "ignore"].contains(&self.fan_curve_auto.as_str()) {
            return Err("fan_curve_auto must be floor or ignore".into());
        }
        if !HEADER_LOGO_MODES.contains(&self.header_logo_mode.as_str()) {
            return Err(format!("unknown header_logo_mode {:?}", self.header_logo_mode));
        }
        if self.auto_restart_hours > 5000 {
            return Err("auto_restart_hours must be 0 (off) to 5000".into());
        }
        Ok(())
    }
}

/// Detect and validate an uploaded web header logo (PNG, JPEG, WebP or SVG; max 256 KB).
pub fn validate_header_logo(data: &[u8]) -> Result<&'static str, String> {
    if data.is_empty() {
        return Err("empty logo file".into());
    }
    if data.len() > 256 * 1024 {
        return Err("header logo too large (max 256 KB)".into());
    }
    if data.len() >= 8 && &data[..8] == b"\x89PNG\r\n\x1a\n" {
        return Ok("image/png");
    }
    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        return Ok("image/jpeg");
    }
    if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Ok("image/webp");
    }
    let head = std::str::from_utf8(&data[..data.len().min(256)]).unwrap_or("").trim_start();
    if head.starts_with("<svg") || head.starts_with("<?xml") {
        let low = std::str::from_utf8(data).unwrap_or("").to_ascii_lowercase();
        if low.contains("<script") || low.contains("javascript:") {
            return Err("SVG scripts are not allowed".into());
        }
        return Ok("image/svg+xml");
    }
    Err("unsupported image format (use PNG, JPEG, WebP or SVG)".into())
}

pub fn load_device() -> DeviceSettings {
    read_json::<DeviceSettings>(DEVICE_FILE).unwrap_or_default()
}
pub fn save_device(d: &DeviceSettings) -> io::Result<()> {
    write_json(DEVICE_FILE, d)
}

/// Sanitize a human-friendly device name into an RFC 1123 mDNS hostname.
pub fn sanitize_hostname(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Logo format shared with the LCD loader (nano3s_ui/c_driver/hc_lcd.c):
/// "HCLG" + u16le w + u16le h + u8 flags (bit0 = A8 plane present) +
/// RGB565 little-endian pixels + optional w*h A8 alpha bytes. Max 200x200.
pub const LOGO_MAX_DIM: u16 = 200;

pub fn validate_logo(data: &[u8]) -> Result<(u16, u16), String> {
    if data.len() < 9 || &data[..4] != b"HCLG" {
        return Err("bad logo header (expected HCLG)".into());
    }
    let w = u16::from_le_bytes([data[4], data[5]]);
    let h = u16::from_le_bytes([data[6], data[7]]);
    let alpha = data[8] & 1 == 1;
    if w == 0 || h == 0 || w > LOGO_MAX_DIM || h > LOGO_MAX_DIM {
        return Err(format!("logo must be 1..{LOGO_MAX_DIM} px per side"));
    }
    let px = (w as usize) * (h as usize);
    if data.len() != 9 + px * 2 + if alpha { px } else { 0 } {
        return Err("logo pixel data length does not match its size".into());
    }
    Ok((w, h))
}

// ---------------------------------------------------------------- backup

const BACKUP_FILES: [&str; 10] = [
    POOLS_FILE,
    "hcukos-sched-power.json",
    "hcukos-sched-pools.json",
    "hcukos-sched-led.json",
    "hcukos-sched-lcd.json",
    LCD_FILE,
    BUTTON_FILE,
    BLOCKS_FILE,
    DEVICE_FILE,
    SWARM_FILE,
];

#[derive(Debug, Serialize, Deserialize)]
pub struct BackupDoc {
    pub format: String,
    pub version: String,
    pub files: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lcd_logo_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_logo_b64: Option<String>,
}

pub fn export_backup() -> BackupDoc {
    let mut files = std::collections::BTreeMap::new();
    for f in BACKUP_FILES {
        if let Some(v) = read_json::<serde_json::Value>(f) {
            files.insert(f.to_string(), v);
        }
    }
    // Always include device settings so a backup records the Auto fan-curve
    // mode even on a miner that has only ever used the defaults.
    let device = read_json::<DeviceSettings>(DEVICE_FILE).unwrap_or_default();
    if (!files.contains_key(DEVICE_FILE) || read_json::<DeviceSettings>(DEVICE_FILE).is_some())
        && let Ok(v) = serde_json::to_value(device)
    {
        files.insert(DEVICE_FILE.to_string(), v);
    }
    let logo = std::fs::read(path(LOGO_RAW)).ok().map(|b| b64_encode(&b));
    let header_logo = std::fs::read(path(HEADER_LOGO_FILE)).ok().map(|b| b64_encode(&b));
    BackupDoc {
        format: "hcukos-nano3s-settings".into(),
        version: VERSION.into(),
        files,
        lcd_logo_b64: logo,
        header_logo_b64: header_logo,
    }
}

/// Restore a backup. Validates every known document before writing any.
pub fn import_backup(doc: &BackupDoc) -> Result<Vec<String>, String> {
    if doc.format != "hcukos-nano3s-settings" {
        return Err("not an hcukOS Nano 3S settings backup".into());
    }
    let mut staged: Vec<(String, serde_json::Value)> = Vec::new();
    for (name, v) in &doc.files {
        if !BACKUP_FILES.contains(&name.as_str()) {
            continue;
        }
        if name == POOLS_FILE {
            let p: PoolSet = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
            p.normalized().validate().map_err(|e| format!("{name}: {e}"))?;
        } else if let Some(kind) = name.strip_prefix("hcukos-sched-").and_then(|k| k.strip_suffix(".json")) {
            let t: Timetable = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
            super::sched::validate(kind, &t).map_err(|e| format!("{name}: {e}"))?;
        } else if name == LCD_FILE {
            let l: LcdSettings = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
            l.validate().map_err(|e| format!("{name}: {e}"))?;
        } else if name == BUTTON_FILE {
            let _: ButtonSettings = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
        } else if name == BLOCKS_FILE {
            let _: Vec<BlockEntry> = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
        } else if name == DEVICE_FILE {
            let d: DeviceSettings = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
            d.validate().map_err(|e| format!("{name}: {e}"))?;
        } else if name == SWARM_FILE {
            let _: super::swarm::SwarmConfig = serde_json::from_value(v.clone()).map_err(|e| format!("{name}: {e}"))?;
        }
        staged.push((name.clone(), v.clone()));
    }
    let logo = match &doc.lcd_logo_b64 {
        Some(s) => {
            let b = b64_decode(s).ok_or("lcd logo: invalid base64")?;
            validate_logo(&b).map_err(|e| format!("lcd logo: {e}"))?;
            Some(b)
        }
        None => None,
    };
    let header_logo = match &doc.header_logo_b64 {
        Some(s) => {
            let b = b64_decode(s).ok_or("header logo: invalid base64")?;
            validate_header_logo(&b).map_err(|e| format!("header logo: {e}"))?;
            Some(b)
        }
        None => None,
    };
    let mut restored = Vec::new();
    for (name, v) in staged {
        write_json(&name, &v).map_err(|e| format!("{name}: {e}"))?;
        restored.push(name);
    }
    if let Some(b) = logo {
        atomic_write(&path(LOGO_RAW), &b).map_err(|e| e.to_string())?;
        restored.push(LOGO_RAW.into());
    }
    if let Some(b) = header_logo {
        atomic_write(&path(HEADER_LOGO_FILE), &b).map_err(|e| e.to_string())?;
        restored.push(HEADER_LOGO_FILE.into());
    }
    Ok(restored)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        let v = B64.iter().position(|&x| x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_settings_and_hostname() {
        let d = DeviceSettings::default();
        assert_eq!(d.best_celebration, "forge_sparks");
        assert_eq!(d.block_celebration, "confetti");
        assert!(d.validate().is_ok());
        assert_eq!(sanitize_hostname("Alpha Orion"), "alpha-orion");
        assert_eq!(sanitize_hostname("  Theta_Test #2!! "), "theta-test-2");
        let mut bad = d.clone();
        bad.best_celebration = "laser_beams".into();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn fan_curve_auto_setting_defaults_and_validates() {
        let old: DeviceSettings = serde_json::from_str(r#"{"device_name":"Alpha"}"#).unwrap();
        assert_eq!(old.fan_curve_auto, "floor");
        let mut d = DeviceSettings::default();
        assert_eq!(d.fan_curve_auto, "floor");
        d.fan_curve_auto = "ignore".into();
        assert!(d.validate().is_ok());
        let j = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<DeviceSettings>(&j).unwrap(), d);
        d.fan_curve_auto = "bad".into();
        assert!(d.validate().is_err());
    }

    #[test]
    fn base64_roundtrip() {
        for v in [&b""[..], b"f", b"fo", b"foo", b"foob", &[0u8, 255, 17, 3][..]] {
            assert_eq!(b64_decode(&b64_encode(v)).unwrap(), v);
        }
    }

    #[test]
    fn logo_validation() {
        let mut d = b"HCLG".to_vec();
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&[0, 0, 0, 0, 0]);
        assert_eq!(validate_logo(&d), Ok((2, 1)));
        let mut a = b"HCLG".to_vec();
        a.extend_from_slice(&2u16.to_le_bytes());
        a.extend_from_slice(&1u16.to_le_bytes());
        a.push(1);
        a.extend_from_slice(&[0; 6]);
        assert_eq!(validate_logo(&a), Ok((2, 1)));
        d.push(0);
        assert!(validate_logo(&d).is_err());
        assert!(validate_logo(b"nope").is_err());
    }

    #[test]
    fn lcd_new_settings_defaults_and_validation() {
        let l = LcdSettings::default();
        assert!(l.show_dots && l.wake_on_block && l.wake_on_best && !l.follow_web_theme);
        assert_eq!((l.timeout_min, l.quiet_enabled, l.quiet_mode.as_str()), (0, false, "off"));
        assert_eq!((l.quiet_start.as_str(), l.quiet_end.as_str(), l.quiet_tz.as_str()), ("23:00", "07:00", "Europe/London"));
        // old config files without the new keys load with defaults
        let old: LcdSettings = serde_json::from_str(r#"{"theme":"cyan","brightness":50}"#).unwrap();
        assert!(old.show_dots && old.timeout_min == 0 && old.theme == "cyan");
        let mut b = l.clone();
        b.timeout_min = 61;
        assert!(b.validate().is_err());
        let mut b = l.clone();
        b.quiet_mode = "blink".into();
        assert!(b.validate().is_err());
        let mut b = l.clone();
        b.quiet_start = "25:00".into();
        assert!(b.validate().is_err());
        let mut b = l.clone();
        b.timeout_min = 5;
        b.quiet_mode = "clock".into();
        assert!(b.validate().is_ok());
        let j = serde_json::to_string(&b).unwrap();
        assert_eq!(serde_json::from_str::<LcdSettings>(&j).unwrap(), b);
    }

    #[test]
    fn quiet_hours_window_london() {
        let mut l = LcdSettings::default();
        l.quiet_enabled = true;
        // 2026-12-23 is a Wednesday; GMT in winter.
        let t = |h: i64, m: i64, d: i64| 1_797_984_000 + d * 86_400 + h * 3600 + m * 60;
        assert!(quiet_active(&l, t(23, 30, 0)));
        assert!(quiet_active(&l, t(3, 0, 1)), "overnight continues next day");
        assert!(!quiet_active(&l, t(12, 0, 0)));
        assert!(!quiet_active(&l, t(7, 0, 1)), "end is exclusive");
        l.quiet_days = 1;
        assert!(!quiet_active(&l, t(23, 30, 0)), "Wednesday start not selected");
        l.quiet_enabled = false;
        l.quiet_days = 0x7f;
        assert!(!quiet_active(&l, t(23, 30, 0)));
    }

    #[test]
    fn web_theme_mapping() {
        assert_eq!(lcd_theme_for_web("cyber"), "cyber");
        assert_eq!(lcd_theme_for_web("hcukos"), "hcukos");
        assert_eq!(lcd_theme_for_web("dark"), "hcukos");
    }

    fn lcd_defaults_validate() {
        assert!(LcdSettings::default().validate().is_ok());
        let mut l = LcdSettings::default();
        l.dwell_sec = 1;
        assert!(l.validate().is_err());
    }
}
