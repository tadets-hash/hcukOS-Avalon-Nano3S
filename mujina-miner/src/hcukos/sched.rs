//! hcukOS four independent schedulers for the Nano 3S:
//! Power/hashing, Pools, LEDs and LCD. Each has its own persisted timetable
//! (`/data/userconfig/hcukos-sched-{power,pools,led,lcd}.json`), days +
//! time windows (overnight windows supported), evaluated in a configurable
//! timezone (default Europe/London, DST rules built in).

use serde::{Deserialize, Serialize};

pub const KINDS: [&str; 4] = ["power", "pools", "led", "lcd"];
pub const MAX_ENTRIES: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Bit 0 = Monday ... bit 6 = Sunday. For overnight windows the day is
    /// the day the window starts.
    #[serde(default = "alldays")]
    pub days: u8,
    /// "HH:MM"
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub end: String,
    /// Kind-specific action (validated per kind).
    #[serde(default)]
    pub action: serde_json::Value,
}

fn yes() -> bool {
    true
}
fn alldays() -> u8 {
    0x7f
}

impl Default for Entry {
    fn default() -> Self {
        Self { name: String::new(), enabled: true, days: 0x7f, start: "00:00".into(), end: "00:00".into(), action: serde_json::Value::Null }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timetable {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "london")]
    pub timezone: String,
    #[serde(default)]
    pub entries: Vec<Entry>,
}

fn london() -> String {
    "Europe/London".into()
}

impl Default for Timetable {
    fn default() -> Self {
        Self { enabled: false, timezone: london(), entries: Vec::new() }
    }
}

pub fn parse_hhmm(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u16 = h.parse().ok()?;
    let m: u16 = m.parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub const TIMEZONES: [&str; 8] = [
    "Europe/London",
    "UTC",
    "Europe/Paris",
    "America/New_York",
    "America/Los_Angeles",
    "Asia/Tokyo",
    "Australia/Sydney",
    "Asia/Dubai",
];

/// Days since 1970-01-01 -> (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Day of month of the last Sunday of (year, month).
fn last_sunday(y: i64, m: u32) -> u32 {
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 }
        }
    };
    // weekday of y-m-dim: compute days
    let days = days_from_civil(y, m, dim);
    let wd = (days + 4).rem_euclid(7); // 0 = Sunday
    dim - wd as u32
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// First Sunday of (year, month) day-of-month.
fn nth_sunday(y: i64, m: u32, n: u32) -> u32 {
    let wd = (days_from_civil(y, m, 1) + 4).rem_euclid(7); // 0=Sunday for day 1
    let first = 1 + ((7 - wd) % 7) as u32;
    first + 7 * (n - 1)
}

/// UTC offset in seconds for a supported timezone at unix time `utc`.
pub fn utc_offset(tz: &str, utc: i64) -> i64 {
    let year = civil_from_days(utc.div_euclid(86_400)).0;
    let at = |m: u32, d: u32, hour: i64| days_from_civil(year, m, d) * 86_400 + hour * 3600;
    match tz {
        "Europe/London" => {
            let start = at(3, last_sunday(year, 3), 1);
            let end = at(10, last_sunday(year, 10), 1);
            if utc >= start && utc < end { 3600 } else { 0 }
        }
        "Europe/Paris" => {
            let start = at(3, last_sunday(year, 3), 1);
            let end = at(10, last_sunday(year, 10), 1);
            if utc >= start && utc < end { 7200 } else { 3600 }
        }
        "America/New_York" | "America/Los_Angeles" => {
            let std = if tz == "America/New_York" { -5 * 3600 } else { -8 * 3600 };
            // DST: 2nd Sunday March 02:00 local standard -> 1st Sunday November 02:00 local DST
            let start = at(3, nth_sunday(year, 3, 2), 2) - std;
            let end = at(11, nth_sunday(year, 11, 1), 2) - std - 3600;
            if utc >= start && utc < end { std + 3600 } else { std }
        }
        "Australia/Sydney" => {
            let std = 10 * 3600;
            // DST: 1st Sunday October 02:00 -> 1st Sunday April 03:00
            let apr_end = at(4, nth_sunday(year, 4, 1), 3) - std - 3600;
            let oct_start = at(10, nth_sunday(year, 10, 1), 2) - std;
            if utc < apr_end || utc >= oct_start { std + 3600 } else { std }
        }
        "Asia/Tokyo" => 9 * 3600,
        "Asia/Dubai" => 4 * 3600,
        _ => 0,
    }
}

/// Local (weekday Monday=0, minute of day) for unix time.
pub fn local_day_minute(tz: &str, utc: i64) -> (u8, u16, i64) {
    let local = utc + utc_offset(tz, utc);
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let wd = ((days + 3).rem_euclid(7)) as u8; // 1970-01-01 was Thursday => Monday=0
    (wd, (secs / 60) as u16, local)
}

/// Index of the active entry at unix time `utc`, if any. Later entries win
/// when windows overlap.
pub fn active_entry(t: &Timetable, utc: i64) -> Option<usize> {
    if !t.enabled {
        return None;
    }
    let (wd, minute, _) = local_day_minute(&t.timezone, utc);
    let prev = (wd + 6) % 7;
    let mut found = None;
    for (i, e) in t.entries.iter().enumerate() {
        if !e.enabled {
            continue;
        }
        let (Some(s), Some(en)) = (parse_hhmm(&e.start), parse_hhmm(&e.end)) else { continue };
        let day_on = |d: u8| e.days & (1 << d) != 0;
        let active = if s == en {
            day_on(wd) // whole day
        } else if s < en {
            day_on(wd) && minute >= s && minute < en
        } else {
            // overnight
            (day_on(wd) && minute >= s) || (day_on(prev) && minute < en)
        };
        if active {
            found = Some(i);
        }
    }
    found
}

/// Validate a timetable for a kind.
pub fn validate(kind: &str, t: &Timetable) -> Result<(), String> {
    if !KINDS.contains(&kind) {
        return Err(format!("unknown scheduler {kind}"));
    }
    if !TIMEZONES.contains(&t.timezone.as_str()) {
        return Err(format!("unsupported timezone {:?}", t.timezone));
    }
    if t.entries.len() > MAX_ENTRIES {
        return Err(format!("at most {MAX_ENTRIES} entries per scheduler"));
    }
    for (i, e) in t.entries.iter().enumerate() {
        if parse_hhmm(&e.start).is_none() || parse_hhmm(&e.end).is_none() {
            return Err(format!("entry {}: start/end must be HH:MM", i + 1));
        }
        if e.days & 0x7f == 0 {
            return Err(format!("entry {}: choose at least one day", i + 1));
        }
        validate_action(kind, &e.action).map_err(|m| format!("entry {}: {m}", i + 1))?;
    }
    Ok(())
}

fn validate_action(kind: &str, a: &serde_json::Value) -> Result<(), String> {
    let s = |k: &str| a.get(k).and_then(|v| v.as_str()).map(|v| v.to_string());
    match kind {
        "power" => match s("mode").as_deref() {
            Some("pause" | "low" | "medium" | "high" | "keep" | "quiet" | "efficient" | "balanced" | "max_hash") => Ok(()),
            _ => Err("mode must be pause, low, medium, high, quiet, efficient, balanced, max_hash or keep".into()),
        },
        "pools" => {
            if a.get("profile").map(|p| p.is_object()).unwrap_or(false) {
                let set: super::pools::PoolSet = serde_json::from_value(a["profile"].clone()).map_err(|e| e.to_string())?;
                set.normalized().validate()
            } else {
                Err("pools schedule needs a profile".into())
            }
        }
        "led" => match s("effect").as_deref() {
            Some(e) if !e.is_empty() && e.len() < 32 => Ok(()),
            _ => Err("led schedule needs an effect (or off)".into()),
        },
        "lcd" => {
            if let Some(b) = a.get("brightness").and_then(|v| v.as_u64())
                && b > 100
            {
                return Err("brightness must be 0..100".into());
            }
            Ok(())
        }
        _ => Err("unknown scheduler".into()),
    }
}

/// Map the hcukOS L/M/H choice to a Mujina AutoTune profile.
pub fn mode_profile(mode: &str) -> Option<&'static str> {
    match mode {
        "low" | "quiet" | "l" => Some("quiet"),
        "medium" | "balanced" | "m" => Some("balanced"),
        "high" | "max_hash" | "h" => Some("max_hash"),
        "efficient" => Some("efficient"),
        _ => None,
    }
}

/// L / M / H letter for a Mujina autotune mode string.
pub fn mode_letter(mode: &str) -> &'static str {
    let m = mode.to_ascii_lowercase();
    if m.contains("quiet") {
        "L"
    } else if m.contains("efficient") {
        "M"
    } else if m.contains("balanced") {
        "M"
    } else if m.contains("max") {
        "H"
    } else {
        "-"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, m: u32, d: u32, h: i64, mi: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60
    }

    #[test]
    fn london_dst() {
        // 2026: BST starts 29 March, ends 25 October
        assert_eq!(utc_offset("Europe/London", utc(2026, 3, 29, 0, 59)), 0);
        assert_eq!(utc_offset("Europe/London", utc(2026, 3, 29, 1, 0)), 3600);
        assert_eq!(utc_offset("Europe/London", utc(2026, 10, 25, 0, 59)), 3600);
        assert_eq!(utc_offset("Europe/London", utc(2026, 10, 25, 1, 0)), 0);
        assert_eq!(utc_offset("Europe/London", utc(2026, 12, 23, 9, 0)), 0);
        assert_eq!(utc_offset("UTC", utc(2026, 7, 1, 0, 0)), 0);
        assert_eq!(utc_offset("America/New_York", utc(2026, 7, 1, 12, 0)), -4 * 3600);
        assert_eq!(utc_offset("America/New_York", utc(2026, 12, 1, 12, 0)), -5 * 3600);
    }

    #[test]
    fn weekday() {
        // 2026-12-23 is a Wednesday
        let (wd, min, _) = local_day_minute("UTC", utc(2026, 12, 23, 9, 30));
        assert_eq!(wd, 2);
        assert_eq!(min, 9 * 60 + 30);
    }

    fn tt(entries: Vec<Entry>) -> Timetable {
        Timetable { enabled: true, timezone: "Europe/London".into(), entries }
    }
    fn entry(days: u8, start: &str, end: &str) -> Entry {
        Entry { enabled: true, days, start: start.into(), end: end.into(), ..Default::default() }
    }

    #[test]
    fn daytime_window_and_days() {
        let t = tt(vec![entry(0b0000_0100, "08:00", "17:00")]); // Wednesday
        assert_eq!(active_entry(&t, utc(2026, 12, 23, 9, 0)), Some(0));
        assert_eq!(active_entry(&t, utc(2026, 12, 23, 17, 0)), None);
        assert_eq!(active_entry(&t, utc(2026, 12, 24, 9, 0)), None);
        let mut off = t.clone();
        off.enabled = false;
        assert_eq!(active_entry(&off, utc(2026, 12, 23, 9, 0)), None);
    }

    #[test]
    fn overnight_window() {
        let t = tt(vec![entry(0b0000_0100, "23:00", "07:00")]); // Wednesday night
        assert_eq!(active_entry(&t, utc(2026, 12, 23, 23, 30)), Some(0));
        assert_eq!(active_entry(&t, utc(2026, 12, 24, 6, 59)), Some(0));
        assert_eq!(active_entry(&t, utc(2026, 12, 24, 7, 0)), None);
        assert_eq!(active_entry(&t, utc(2026, 12, 23, 6, 0)), None);
    }

    #[test]
    fn london_local_time_used_in_summer() {
        let t = tt(vec![entry(0x7f, "10:00", "11:00")]);
        // 09:30 UTC in July = 10:30 BST
        assert_eq!(active_entry(&t, utc(2026, 7, 1, 9, 30)), Some(0));
        assert_eq!(active_entry(&t, utc(2026, 12, 1, 9, 30)), None);
    }

    #[test]
    fn four_independent_validations() {
        let mut t = tt(vec![entry(0x7f, "10:00", "11:00")]);
        t.entries[0].action = serde_json::json!({"mode": "low"});
        assert!(validate("power", &t).is_ok());
        assert!(validate("led", &t).is_err());
        t.entries[0].action = serde_json::json!({"effect": "off", "brightness": 0});
        assert!(validate("led", &t).is_ok());
        t.entries[0].action = serde_json::json!({"sleep": true});
        assert!(validate("lcd", &t).is_ok());
        t.entries[0].start = "25:00".into();
        assert!(validate("power", &t).is_err());
        assert!(validate("bogus", &t).is_err());
    }

    #[test]
    fn mode_letters() {
        assert_eq!(mode_letter("Quiet"), "L");
        assert_eq!(mode_letter("Balanced"), "M");
        assert_eq!(mode_letter("Max Hash"), "H");
        assert_eq!(mode_profile("medium"), Some("balanced"));
    }
}
