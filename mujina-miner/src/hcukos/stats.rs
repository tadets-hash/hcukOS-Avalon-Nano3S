//! Best shares & blocks found, block template & odds (hcukOS Nano 3S).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareRecord {
    pub difficulty: f64,
    pub time: u64,
    pub pool: String,
    pub coin: String,
}

#[derive(Default)]
struct Inner {
    session_best: f64,
    all_time_best: f64,
    top: Vec<ShareRecord>,
    session_started: u64,
    last_block_diff: Option<f64>,
    blocks_session: u32,
    alert_until: u64,
    alert_kind: String,
}

static STATE: Mutex<Option<Inner>> = Mutex::new(None);
const BEST_FILE: &str = "hcukos-best.json";

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn with<R>(f: impl FnOnce(&mut Inner) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let mut inner = Inner { session_started: now(), ..Default::default() };
        if let Some(v) = super::store::read_json::<serde_json::Value>(BEST_FILE) {
            inner.all_time_best = v.get("all_time_best").and_then(|x| x.as_f64()).unwrap_or(0.0);
            if let Some(t) = v.get("top").and_then(|x| x.as_array()) {
                inner.top = t.iter().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect();
            }
        }
        *g = Some(inner);
    }
    f(g.as_mut().unwrap())
}

/// Network difficulty -> expected hashes for one block.
pub fn expected_hashes(net_diff: f64) -> f64 {
    net_diff * 4_294_967_296.0
}

/// Record a share result. `network_diff` = current network difficulty if known.
pub fn record_share(diff: f64, accepted: bool, pool: &str, coin: &str, network_diff: Option<f64>) {
    if !accepted || !(diff > 0.0) {
        return;
    }
    let t = now();
    let mut persist = None;
    with(|s| {
        if let Some(n) = network_diff {
            s.last_block_diff = Some(n);
        }
        if diff > s.session_best {
            s.session_best = diff;
        }
        let new_best = diff > s.all_time_best;
        if new_best {
            s.all_time_best = diff;
            s.alert_until = t + 20;
            s.alert_kind = "best".into();
        }
        if let Some(n) = network_diff
            && diff >= n
        {
            s.blocks_session += 1;
            s.alert_until = t + 60;
            s.alert_kind = "block".into();
            let mut blocks = super::store::load_blocks();
            blocks.push(super::store::BlockEntry {
                id: format!("{t}-{}", blocks.len() + 1),
                time: t,
                coin: coin.into(),
                hash: String::new(),
                height: None,
                pool: pool.into(),
                difficulty: diff,
                status: "pending".into(),
                note: String::new(),
                mempool: String::new(),
            });
            let _ = super::store::save_blocks(&blocks);
        }
        if s.top.last().map(|r| diff > r.difficulty).unwrap_or(true) || s.top.len() < 10 {
            s.top.push(ShareRecord { difficulty: diff, time: t, pool: pool.into(), coin: coin.into() });
            s.top.sort_by(|a, b| b.difficulty.partial_cmp(&a.difficulty).unwrap_or(std::cmp::Ordering::Equal));
            s.top.truncate(10);
            persist = Some(serde_json::json!({"all_time_best": s.all_time_best, "top": s.top}));
        } else if new_best {
            persist = Some(serde_json::json!({"all_time_best": s.all_time_best, "top": s.top}));
        }
    });
    if let Some(p) = persist {
        let _ = super::store::write_json(BEST_FILE, &p);
    }
}

pub fn reset_session() {
    with(|s| {
        s.session_best = 0.0;
        s.session_started = now();
        s.blocks_session = 0;
    });
}

pub fn reset_all_time() {
    with(|s| {
        s.all_time_best = 0.0;
        s.session_best = 0.0;
        s.top.clear();
    });
    let _ = super::store::write_json(BEST_FILE, &serde_json::json!({"all_time_best": 0.0, "top": []}));
}

pub fn snapshot() -> serde_json::Value {
    with(|s| {
        let t = now();
        serde_json::json!({
            "session_best": s.session_best,
            "all_time_best": s.all_time_best,
            "top": s.top,
            "session_started": s.session_started,
            "blocks_session": s.blocks_session,
            "alert": if t < s.alert_until { s.alert_kind.clone() } else { String::new() },
        })
    })
}

/// Odds of finding a block in a period: 1 - exp(-hashes / expected).
pub fn odds(hashrate_hs: f64, net_diff: f64, seconds: f64) -> f64 {
    if hashrate_hs <= 0.0 || net_diff <= 0.0 {
        return 0.0;
    }
    1.0 - (-(hashrate_hs * seconds) / expected_hashes(net_diff)).exp()
}

/// Human "1 in N" odds per day.
pub fn one_in_per_day(hashrate_hs: f64, net_diff: f64) -> f64 {
    let p = odds(hashrate_hs, net_diff, 86_400.0);
    if p <= 0.0 { 0.0 } else { 1.0 / p }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odds_math() {
        // 1 TH/s at difficulty 1e6: expected ~4.29e15 hashes, per day 8.64e10
        let p = odds(1e12, 1e11, 86_400.0);
        assert!(p > 0.0 && p < 0.001);
        let n = one_in_per_day(1e12, 1e11);
        assert!((n - 1.0 / p).abs() < 1e-6);
        assert_eq!(odds(0.0, 1e6, 1.0), 0.0);
    }
}
