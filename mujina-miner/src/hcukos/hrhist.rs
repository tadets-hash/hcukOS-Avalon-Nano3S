//! beta.9: on-device hashrate history for the dashboard Clock / Classic graphs (NerdQX parity).
//! Before beta.9 the Nano 3S kept graph history only in each browser's localStorage, so the
//! 7-day clock started empty on every new browser or device. The miner now samples its own
//! hashrate: 60 s samples for the last 48 h (24 h clock + previous day) and 10-minute averages
//! for 14 days (7-day clock, this week vs last week). Written to flash at most every 10 minutes.
// SPDX-License-Identifier: GPL-3.0-or-later

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

const FILE: &str = "hcukos-hrhist.json";
const FINE_STEP: i64 = 60;
const COARSE_STEP: i64 = 600;
const FINE_KEEP: i64 = 48 * 3600;
const COARSE_KEEP: i64 = 14 * 86400;
const VALID_EPOCH: i64 = 1_700_000_000;
const SAVE_EVERY: i64 = 600;

#[derive(Default, Serialize, Deserialize)]
struct Hist {
    #[serde(default)]
    fine: Vec<(i64, f32)>,
    #[serde(default)]
    coarse: Vec<(i64, f32)>,
}

struct State {
    h: Hist,
    loaded: bool,
    bucket_start: i64,
    bucket_sum: f64,
    bucket_n: u32,
    last_fine: i64,
    last_save: i64,
    dirty: bool,
}

static S: Mutex<State> = Mutex::new(State {
    h: Hist { fine: Vec::new(), coarse: Vec::new() },
    loaded: false,
    bucket_start: 0,
    bucket_sum: 0.0,
    bucket_n: 0,
    last_fine: 0,
    last_save: 0,
    dirty: false,
});

fn load(st: &mut State) {
    if st.loaded {
        return;
    }
    st.loaded = true;
    if let Ok(b) = std::fs::read(super::store::path(FILE)) {
        if let Ok(h) = serde_json::from_slice::<Hist>(&b) {
            st.h = h;
        }
    }
}

/// Called every runtime step (2 s). Records at most one fine sample per minute.
pub fn sample(now: i64, ths: f64) {
    if now < VALID_EPOCH || !(ths >= 0.0) || !ths.is_finite() {
        return;
    }
    // Impossible readings (more than ~3x the Nano 3S maximum of ~6 TH/s) are not recorded.
    if ths > 20.0 {
        return;
    }
    let mut save: Option<Hist> = None;
    {
        let mut st = S.lock().unwrap_or_else(|e| e.into_inner());
        load(&mut st);
        if st.bucket_start == 0 {
            st.bucket_start = now - now % COARSE_STEP;
        }
        if now - st.last_fine >= FINE_STEP {
            st.last_fine = now;
            st.h.fine.push((now, ths as f32));
            st.bucket_sum += ths;
            st.bucket_n += 1;
            st.dirty = true;
            let cut = now - FINE_KEEP;
            st.h.fine.retain(|p| p.0 >= cut && p.0 <= now + 3600);
        }
        let b = now - now % COARSE_STEP;
        if b > st.bucket_start {
            if st.bucket_n > 0 {
                let avg = (st.bucket_sum / st.bucket_n as f64) as f32;
                let bs = st.bucket_start; st.h.coarse.push((bs, avg));
            }
            st.bucket_start = b;
            st.bucket_sum = 0.0;
            st.bucket_n = 0;
            let cut = now - COARSE_KEEP;
            st.h.coarse.retain(|p| p.0 >= cut && p.0 <= now + 3600);
        }
        if st.dirty && now - st.last_save >= SAVE_EVERY {
            st.last_save = now;
            st.dirty = false;
            save = Some(Hist { fine: st.h.fine.clone(), coarse: st.h.coarse.clone() });
        }
    }
    if let Some(h) = save {
        let _ = super::store::write_json(FILE, &h);
    }
}

pub fn to_json() -> Value {
    let mut st = S.lock().unwrap_or_else(|e| e.into_inner());
    load(&mut st);
    let r = |v: f32| (v * 1000.0).round() / 1000.0;
    json!({
        "fine_step_s": FINE_STEP,
        "coarse_step_s": COARSE_STEP,
        "fine": st.h.fine.iter().map(|p| json!([p.0 * 1000, r(p.1)])).collect::<Vec<_>>(),
        "coarse": st.h.coarse.iter().map(|p| json!([p.0 * 1000, r(p.1)])).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn samples_once_per_minute_and_buckets() {
        let t0 = 1_800_000_000 - 1_800_000_000 % 600;
        for i in 0..1200 {
            sample(t0 + i * 2, 4.5);
        }
        let v = to_json();
        let fine = v["fine"].as_array().unwrap().len();
        let coarse = v["coarse"].as_array().unwrap().len();
        assert!((39..=41).contains(&fine), "fine {fine}");
        assert_eq!(coarse, 3); // 40 min: three 10-minute buckets closed, the fourth still open
    }
}
