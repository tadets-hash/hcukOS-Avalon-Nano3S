//! hcukOS Avalon Nano 3S front-button controller.
//!
//! event2 is exclusively grabbed for display/mode control; event1 supplies
//! audible confirmation through the PWM beeper. event0 (system reset) is
//! not touched.
//!
//! hcukOS button behaviour (Albireo DESIGN-SPEC-NANO3S.md):
//!   * short press  (< long_press_ms, default 800 ms) -> next LCD page,
//!     decided on RELEASE so a long press never advances the page first;
//!     also dismisses a best-share / block / fault alert.
//!   * long press   (>= long_press_ms, fires when the threshold is reached
//!     while still held) -> cycle the hardware level L -> M -> H -> L live via
//!     /tmp/mujina_control (hc_level:low|medium|high), jump the LCD to the
//!     Mode screen and double-beep (sound ON by default, mutable in the
//!     Web UI through /data/userconfig/hcukos-button.json).
//!
//! Designed, directed, and hardware-tested by @HashChaserUK - Built with Grok Bot
//! SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::raw::{c_int, c_ulong};
use std::thread;
use std::time::{Duration, Instant};

const BUTTON_DEV: &str = "/dev/input/event2";
const BEEPER_DEV: &str = "/dev/input/event1";
const PAGE_FILE: &str = "/tmp/fb_page";
const CONTROL_FILE: &str = "/tmp/mujina_control";
const LIVE_FILE: &str = "/tmp/nano3s_live.txt";
const BUTTON_CONF: &str = "/data/userconfig/hcukos-button.json";
const LEVEL_FILE: &str = "/tmp/hcukos_level";
const DARK_FILE: &str = "/tmp/hcukos_lcd_dark";
const WAKE_FILE: &str = "/tmp/hcukos_lcd_wake";

/// LCD is dark (screen timeout, Quiet Hours "off", brightness 0 or LCD
/// schedule sleep): nano3s_ui publishes "1" to /tmp/hcukos_lcd_dark.
fn lcd_is_dark() -> bool {
    fs::read_to_string(DARK_FILE).map(|s| s.trim() == "1").unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PressAction { Next, Long, Wake }

/// Decide what a finished gesture does. A press that began while the LCD
/// was dark only wakes it (30 s) and never changes page or level.
fn decide(started_dark: bool, long: bool) -> PressAction {
    if started_dark { PressAction::Wake } else if long { PressAction::Long } else { PressAction::Next }
}

fn wake_lcd() {
    let n = fs::read_to_string(WAKE_FILE).ok().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
    let _ = fs::write(WAKE_FILE, format!("{}\n", n + 1));
    eprintln!("fb_button: LCD was dark -> wake for 30 s (no page/level change)");
}
const EV_KEY: u16 = 0x01;
const EV_SND: u16 = 0x12;
const EV_SYN: u16 = 0x00;
const SND_TONE: u16 = 0x02;
const EVIOCGRAB: c_ulong = 0x4004_4590;
const DEFAULT_LONG_MS: u64 = 800;
const DEBOUNCE_MS: u64 = 40;

#[repr(C)]
struct PollFd { fd: c_int, events: i16, revents: i16 }

unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: c_int) -> c_int;
}

fn write_event(file: &mut File, typ: u16, code: u16, value: i32) -> std::io::Result<()> {
    // struct input_event on the K230's 64-bit Linux ABI: timeval + type/code/value.
    let mut event = [0u8; 24];
    event[16..18].copy_from_slice(&typ.to_ne_bytes());
    event[18..20].copy_from_slice(&code.to_ne_bytes());
    event[20..24].copy_from_slice(&value.to_ne_bytes());
    file.write_all(&event)
}

fn beep(beeper: &mut File, millis: u64) { tone(beeper, millis); }

fn tone(beeper: &mut File, millis: u64) {
    let _ = write_event(beeper, EV_SND, SND_TONE, 2200);
    let _ = write_event(beeper, EV_SYN, 0, 0);
    thread::sleep(Duration::from_millis(millis));
    let _ = write_event(beeper, EV_SND, SND_TONE, 0);
    let _ = write_event(beeper, EV_SYN, 0, 0);
}

/// Tiny JSON field reader (no serde in this crate): raw value text after "key":
fn json_field<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let i = s.find(&pat)? + pat.len();
    let rest = s[i..].trim_start().strip_prefix(':')?.trim_start();
    let end = rest.find(|c: char| c == ',' || c == '}' || c.is_whitespace()).unwrap_or(rest.len());
    Some(&rest[..end])
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LongAction { LevelMode, Level, Disabled }

#[derive(Clone, Copy, Debug, PartialEq)]
struct ButtonConf { chirp: bool, long_ms: u64, long_action: LongAction }

fn read_conf() -> ButtonConf {
    let mut c = ButtonConf { chirp: true, long_ms: DEFAULT_LONG_MS, long_action: LongAction::LevelMode };
    if let Ok(raw) = fs::read_to_string(BUTTON_CONF) {
        if let Some(v) = json_field(&raw, "chirp") { c.chirp = v != "false" && v != "0"; }
        if let Some(v) = json_field(&raw, "long_press_ms") {
            if let Ok(n) = v.parse::<u64>() { c.long_ms = n.clamp(400, 3000); }
        }
        if let Some(v) = json_field(&raw, "long_action") {
            c.long_action = match v.trim_matches('"') {
                "level" => LongAction::Level,
                "disabled" => LongAction::Disabled,
                _ => LongAction::LevelMode,
            };
        }
    }
    c
}

fn set_page(p: &str) {
    if let Err(e) = fs::write(PAGE_FILE, format!("{p}\n")) {
        eprintln!("fb_button: write {PAGE_FILE} failed: {e}");
    }
}

fn live_val(key: &str) -> String {
    let raw = fs::read_to_string(LIVE_FILE).unwrap_or_default();
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key { return v.trim().to_ascii_lowercase(); }
        }
    }
    String::new()
}

/// Current hardware level from the AutoTune profile, else from pll0
/// (manual tuning): LOW <= 280 MHz < MED <= 405 MHz < HIGH.
fn current_level() -> char {
    let m = live_val("autotune_mode");
    if m.contains("quiet") { return 'L'; }
    if m.contains("efficient") || m.contains("balanced") { return 'M'; }
    if m.contains("max") { return 'H'; }
    if let Ok(f) = live_val("pll0").parse::<u32>() {
        if f > 0 { return if f <= 280 { 'L' } else if f <= 405 { 'M' } else { 'H' }; }
    }
    if let Ok(l) = fs::read_to_string(LEVEL_FILE) {
        let c = l.trim().chars().next().unwrap_or(' ');
        if "LMH".contains(c) { return c; }
    }
    'L'
}

/// L -> M -> H -> L on the calibrated hardware levels.
fn next_level(cur: char) -> (&'static str, char) {
    match cur {
        'L' => ("medium", 'M'),
        'M' => ("high", 'H'),
        _ => ("low", 'L'),
    }
}

fn cycle_level(show_mode: bool) -> char {
    let (name, letter) = next_level(current_level());
    if let Err(e) = fs::write(CONTROL_FILE, format!("hc_level:{name}\n")) {
        eprintln!("fb_button: write {CONTROL_FILE} failed: {e}");
    }
    let _ = fs::write(LEVEL_FILE, format!("{letter}\n"));
    if show_mode { set_page("hc-mode"); }
    letter
}

/// Long press: cycle hardware level L -> M -> H -> L, jump to the Mode
/// screen (unless "level only"), double beep when sound is enabled.
fn do_long(beeper: &mut File, conf: &ButtonConf) {
    if conf.long_action == LongAction::Disabled {
        set_page("hc-next");
        return;
    }
    let l = cycle_level(conf.long_action == LongAction::LevelMode);
    eprintln!("fb_button: long press -> hardware level {l}");
    if conf.chirp {
        tone(beeper, 50);
        thread::sleep(Duration::from_millis(60));
        tone(beeper, 50);
    }
}

#[derive(Default)]
struct Press { down_at: Option<Instant>, long_fired: bool, last_release: Option<Instant>, started_dark: bool }

fn main() {
    let mut button = OpenOptions::new().read(true).open(BUTTON_DEV)
        .unwrap_or_else(|e| panic!("open {BUTTON_DEV}: {e}"));
    let grabbed = unsafe { ioctl(button.as_raw_fd(), EVIOCGRAB, 1i32) };
    if grabbed != 0 { panic!("EVIOCGRAB {BUTTON_DEV} failed: {}", std::io::Error::last_os_error()); }
    let mut beeper = OpenOptions::new().write(true).open(BEEPER_DEV)
        .unwrap_or_else(|e| panic!("open {BEEPER_DEV}: {e}"));
    eprintln!("fb_button: hcukOS button: short press (release) = next page, long press = hardware level L/M/H");

    let mut st = Press::default();
    let mut event = [0u8; 24];
    loop {
        let conf = read_conf();
        // While held, poll with a short timeout so the long press can fire
        // exactly at the threshold without waiting for release.
        let timeout: c_int = match st.down_at {
            Some(t) if !st.long_fired => {
                let held = t.elapsed().as_millis() as u64;
                conf.long_ms.saturating_sub(held).max(1) as c_int
            }
            _ => -1,
        };
        let mut fds = PollFd { fd: button.as_raw_fd(), events: 1, revents: 0 };
        let ready = unsafe { poll(&mut fds, 1, timeout) };
        if ready == 0 {
            if let Some(t) = st.down_at {
                if !st.long_fired && t.elapsed().as_millis() as u64 >= conf.long_ms {
                    st.long_fired = true;
                    if decide(st.started_dark, true) == PressAction::Long { do_long(&mut beeper, &conf); }
                }
            }
            continue;
        }
        if ready < 0 || button.read_exact(&mut event).is_err() { continue; }
        let typ = u16::from_ne_bytes([event[16], event[17]]);
        let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
        if typ != EV_KEY { continue; }
        match value {
            1 => {
                // key-down: only remember the time (no action yet)
                if st.last_release.map(|r| r.elapsed() < Duration::from_millis(DEBOUNCE_MS)).unwrap_or(false) {
                    continue;
                }
                st.down_at = Some(Instant::now());
                st.long_fired = false;
                st.started_dark = lcd_is_dark();
                if st.started_dark {
                    // wake right away on key-down; the release/threshold do nothing else
                    wake_lcd();
                    st.long_fired = true;
                }
            }
            0 => {
                // key-up: short press acts on release
                if let Some(t) = st.down_at.take() {
                    let held = t.elapsed().as_millis() as u64;
                    if !st.long_fired {
                        if held >= conf.long_ms {
                            do_long(&mut beeper, &conf);
                        } else {
                            set_page("hc-next");
                            if conf.chirp { tone(&mut beeper, 20); }
                        }
                    }
                    st.long_fired = false;
                    st.last_release = Some(Instant::now());
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_screen_press_only_wakes() {
        assert_eq!(decide(true, false), PressAction::Wake);
        assert_eq!(decide(true, true), PressAction::Wake);
    }

    #[test]
    fn lit_screen_press_behaves_normally() {
        assert_eq!(decide(false, false), PressAction::Next);
        assert_eq!(decide(false, true), PressAction::Long);
    }

    #[test]
    fn next_level_cycles_l_m_h() {
        assert_eq!(next_level('L'), ("medium", 'M'));
        assert_eq!(next_level('M'), ("high", 'H'));
        assert_eq!(next_level('H'), ("low", 'L'));
    }
}
