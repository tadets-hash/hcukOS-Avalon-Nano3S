//! hcukOS Nano 3S persisted settings. Everything hcukOS writes lives under
//! `/data/userconfig/` (never `/mntapp`). `MUJINA_USERCONFIG` redirects the
//! directory for host tests, matching Mujina's own pool config.

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{pools::PoolSet, sched::Timetable};

pub const VERSION: &str = "v0.1.0-beta.1";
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

pub fn sched_file(kind: &str) -> String {
    format!("hcukos-sched-{kind}.json")
}

pub fn load_pools() -> Option<PoolSet> {
    read_json::<PoolSet>(POOLS_FILE).map(|p| p.normalized())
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
        Ok(())
    }
}

pub fn load_lcd() -> LcdSettings {
    read_json::<LcdSettings>(LCD_FILE).unwrap_or_default()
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

const BACKUP_FILES: [&str; 8] = [
    POOLS_FILE,
    "hcukos-sched-power.json",
    "hcukos-sched-pools.json",
    "hcukos-sched-led.json",
    "hcukos-sched-lcd.json",
    LCD_FILE,
    BUTTON_FILE,
    BLOCKS_FILE,
];

#[derive(Debug, Serialize, Deserialize)]
pub struct BackupDoc {
    pub format: String,
    pub version: String,
    pub files: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lcd_logo_b64: Option<String>,
}

pub fn export_backup() -> BackupDoc {
    let mut files = std::collections::BTreeMap::new();
    for f in BACKUP_FILES {
        if let Some(v) = read_json::<serde_json::Value>(f) {
            files.insert(f.to_string(), v);
        }
    }
    let logo = std::fs::read(path(LOGO_RAW)).ok().map(|b| b64_encode(&b));
    BackupDoc { format: "hcukos-nano3s-settings".into(), version: VERSION.into(), files, lcd_logo_b64: logo }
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
    let mut restored = Vec::new();
    for (name, v) in staged {
        write_json(&name, &v).map_err(|e| format!("{name}: {e}"))?;
        restored.push(name);
    }
    if let Some(b) = logo {
        atomic_write(&path(LOGO_RAW), &b).map_err(|e| e.to_string())?;
        restored.push(LOGO_RAW.into());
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
    fn lcd_defaults_validate() {
        assert!(LcdSettings::default().validate().is_ok());
        let mut l = LcdSettings::default();
        l.dwell_sec = 1;
        assert!(l.validate().is_err());
    }
}
