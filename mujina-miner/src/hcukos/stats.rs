//! Best shares & blocks found, block template & odds (hcukOS Nano 3S).
//!
//! beta.5:
//! - True Top 100 persisted all-time shares AND Top 100 session shares.
//! - Flash-safe debounced writes (at most once per 30 s for routine Top-100
//!   updates; immediate on new all-time best, block found, or explicit reset).
//! - Pre-NTP clock guard: backfills first_seen_unix / session_started once
//!   wall clock syncs (>= 1_700_000_000) so shares are never mis-aged.
//! - New-best alert duration controlled by DeviceSettings.best_alert_sec
//!   (0 = stay until dismissed on both web and LCD; 15 / 60 / 300 s timed).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const TOP_LIMIT: usize = 100;
const FLASH_DEBOUNCE: Duration = Duration::from_secs(30);
const VALID_EPOCH: u64 = 1_700_000_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareRecord {
    pub difficulty: f64,
    pub time: u64,
    pub pool: String,
    pub coin: String,
    /// beta.9: worker name at the time of the share ("" for older records)
    #[serde(default)]
    pub worker: String,
}

#[derive(Default)]
struct Inner {
    session_best: f64,
    all_time_best: f64,
    top: Vec<ShareRecord>,
    session_top: Vec<ShareRecord>,
    history: Vec<ShareRecord>,
    first_seen_unix: u64,
    session_started: u64,
    last_block_diff: Option<f64>,
    blocks_session: u32,
    alert_until: u64,
    alert_kind: String,
    alert_diff: f64,
    alert_pool: String,
    alert_coin: String,
    alert_id: u64,
    dirty: bool,
    last_persist: Option<Instant>,
}

static STATE: Mutex<Option<Inner>> = Mutex::new(None);
const BEST_FILE: &str = "hcukos-best.json";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn persist_payload(s: &Inner) -> serde_json::Value {
    serde_json::json!({
        "all_time_best": s.all_time_best,
        "first_seen_unix": s.first_seen_unix,
        "top": s.top,
        "history": s.history,
    })
}

fn insert_top(list: &mut Vec<ShareRecord>, rec: ShareRecord, limit: usize) -> bool {
    let qualifies = list.len() < limit
        || list.last().map(|r| rec.difficulty > r.difficulty).unwrap_or(true);
    if !qualifies {
        return false;
    }
    list.push(rec);
    list.sort_by(|a, b| {
        b.difficulty
            .partial_cmp(&a.difficulty)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.time.cmp(&a.time))
    });
    list.truncate(limit);
    true
}

fn with<R>(f: impl FnOnce(&mut Inner) -> R) -> R {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let n = now();
        let mut inner = Inner {
            session_started: n,
            first_seen_unix: n,
            ..Default::default()
        };
        if let Some(v) = super::store::read_json::<serde_json::Value>(BEST_FILE) {
            inner.all_time_best = v.get("all_time_best").and_then(|x| x.as_f64()).unwrap_or(0.0);
            if let Some(fs) = v
                .get("first_seen_unix")
                .and_then(|x| x.as_u64())
                .filter(|&x| x >= VALID_EPOCH)
            {
                inner.first_seen_unix = fs;
            }
            if let Some(t) = v.get("top").and_then(|x| x.as_array()) {
                inner.top = t
                    .iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect();
                inner.top.sort_by(|a, b| {
                    b.difficulty
                        .partial_cmp(&a.difficulty)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                inner.top.truncate(TOP_LIMIT);
            }
            if let Some(h) = v.get("history").and_then(|x| x.as_array()) {
                inner.history = h
                    .iter()
                    .filter_map(|x| serde_json::from_value(x.clone()).ok())
                    .collect();
            }
            if let Some(max_top) = inner.top.first().map(|r| r.difficulty) {
                if max_top > inner.all_time_best {
                    inner.all_time_best = max_top;
                }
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
    record_share_w(diff, accepted, pool, coin, network_diff, "")
}

pub fn record_share_w(diff: f64, accepted: bool, pool: &str, coin: &str, network_diff: Option<f64>, worker: &str) {
    if !accepted || !(diff > 0.0) || !diff.is_finite() {
        return;
    }
    let t = now();
    let mut persist = None;
    with(|s| {
        if let Some(n) = network_diff {
            s.last_block_diff = Some(n);
        }
        if t >= VALID_EPOCH {
            if s.first_seen_unix < VALID_EPOCH {
                s.first_seen_unix = t;
            }
            if s.session_started < VALID_EPOCH {
                s.session_started = t;
            }
        }
        if diff > s.session_best {
            s.session_best = diff;
        }
        let new_best = diff > s.all_time_best;
        if new_best {
            s.all_time_best = diff;
            let dur = super::store::load_device().best_alert_sec;
            s.alert_until = if dur == 0 { u64::MAX } else { t.saturating_add(dur as u64) };
            s.alert_kind = "best".into();
            s.alert_diff = diff;
            s.alert_pool = pool.into();
            s.alert_coin = coin.into();
            s.alert_id = s.alert_id.saturating_add(1);
        }
        let mut found_block = false;
        if let Some(n) = network_diff
            && diff >= n
        {
            found_block = true;
            s.blocks_session += 1;
            s.alert_until = u64::MAX;
            s.alert_kind = "block".into();
            s.alert_diff = diff;
            s.alert_pool = pool.into();
            s.alert_coin = coin.into();
            s.alert_id = s.alert_id.saturating_add(1);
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
        let rec = ShareRecord {
            difficulty: diff,
            time: t,
            pool: pool.into(),
            coin: coin.into(),
            worker: worker.into(),
        };
        // Keep a compact rolling history of notable shares (per-day/window bests)
        if t >= VALID_EPOCH {
            let cutoff = t.saturating_sub(366 * 86_400);
            s.history.retain(|r| r.time >= cutoff || r.time < VALID_EPOCH);
        }
        if s.history
            .last()
            .map(|r| t.saturating_sub(r.time) >= 3600 || diff > r.difficulty)
            .unwrap_or(true)
        {
            s.history.push(rec.clone());
            if s.history.len() > 500 {
                let excess = s.history.len() - 500;
                s.history.drain(0..excess);
            }
        }
        insert_top(&mut s.session_top, rec.clone(), TOP_LIMIT);
        let top_changed = insert_top(&mut s.top, rec, TOP_LIMIT);
        if new_best || found_block {
            s.dirty = false;
            s.last_persist = Some(Instant::now());
            persist = Some(persist_payload(s));
        } else if top_changed {
            s.dirty = true;
            let due = s
                .last_persist
                .map(|p| p.elapsed() >= FLASH_DEBOUNCE)
                .unwrap_or(true);
            if due {
                s.dirty = false;
                s.last_persist = Some(Instant::now());
                persist = Some(persist_payload(s));
            }
        }
    });
    if let Some(p) = persist {
        let _ = super::store::write_json(BEST_FILE, &p);
    }
}

/// beta.9: write pending best-share changes to flash immediately (before a restart).
pub fn flush_now() {
    let mut persist = None;
    with(|s| {
        if s.dirty {
            s.dirty = false;
            persist = Some(persist_payload(s));
        }
    });
    if let Some(p) = persist {
        let _ = super::store::write_json(BEST_FILE, &p);
    }
}

/// Flush pending Top-100 changes to flash if at least FLASH_DEBOUNCE has elapsed.
pub fn flush_if_dirty() {
    let mut persist = None;
    with(|s| {
        if !s.dirty {
            return;
        }
        let due = s
            .last_persist
            .map(|p| p.elapsed() >= FLASH_DEBOUNCE)
            .unwrap_or(true);
        if due {
            s.dirty = false;
            s.last_persist = Some(Instant::now());
            persist = Some(persist_payload(s));
        }
    });
    if let Some(p) = persist {
        let _ = super::store::write_json(BEST_FILE, &p);
    }
}

pub fn reset_session() {
    with(|s| {
        s.session_best = 0.0;
        s.session_top.clear();
        s.session_started = now();
        s.blocks_session = 0;
    });
}

pub fn clear_alert() {
    with(|s| {
        s.alert_until = 0;
        s.alert_kind.clear();
        s.alert_diff = 0.0;
        s.alert_pool.clear();
        s.alert_coin.clear();
    });
}

pub fn reset_all_time() {
    let n = now();
    with(|s| {
        s.all_time_best = 0.0;
        s.session_best = 0.0;
        s.top.clear();
        s.session_top.clear();
        s.history.clear();
        s.first_seen_unix = n;
        s.dirty = false;
        s.last_persist = Some(Instant::now());
    });
    let _ = super::store::write_json(
        BEST_FILE,
        &serde_json::json!({"all_time_best": 0.0, "first_seen_unix": n, "top": [], "history": []}),
    );
}

pub fn snapshot() -> serde_json::Value {
    with(|s| {
        let t = now();
        let first_seen = if s.first_seen_unix >= VALID_EPOCH {
            s.first_seen_unix
        } else {
            s.history
                .iter()
                .chain(s.top.iter())
                .map(|r| r.time)
                .filter(|&x| x >= VALID_EPOCH)
                .min()
                .unwrap_or(t)
        };
        let best_in = |days: u64| -> f64 {
            let cut = t.saturating_sub(days * 86_400);
            s.history
                .iter()
                .chain(s.top.iter())
                .filter(|r| r.time >= cut)
                .map(|r| r.difficulty)
                .fold(0.0_f64, f64::max)
                .max(if days >= 1 { s.session_best } else { 0.0 })
        };
        let alert_active = !s.alert_kind.is_empty() && (s.alert_until == u64::MAX || t < s.alert_until);
        serde_json::json!({
            "session_best": s.session_best,
            "all_time_best": s.all_time_best,
            "first_seen_unix": first_seen,
            "windows": {
                "1d": best_in(1),
                "7d": best_in(7),
                "30d": best_in(30),
                "60d": best_in(60),
                "90d": best_in(90),
                "120d": best_in(120),
                "150d": best_in(150),
                "180d": best_in(180),
                "210d": best_in(210),
                "240d": best_in(240),
                "270d": best_in(270),
                "300d": best_in(300),
                "330d": best_in(330),
                "365d": best_in(365),
            },
            "top": s.top,
            "session_top": s.session_top,
            "session_started": s.session_started,
            "blocks_session": s.blocks_session,
            "alert": if alert_active { s.alert_kind.clone() } else { String::new() },
            "alert_diff": if alert_active { s.alert_diff } else { 0.0 },
            "alert_pool": if alert_active { s.alert_pool.clone() } else { String::new() },
            "alert_coin": if alert_active { s.alert_coin.clone() } else { String::new() },
            "alert_id": s.alert_id,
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
        let p = odds(1e12, 1e11, 86_400.0);
        assert!(p > 0.0 && p < 0.001);
        let n = one_in_per_day(1e12, 1e11);
        assert!((n - 1.0 / p).abs() < 1e-6);
        assert_eq!(odds(0.0, 1e6, 1.0), 0.0);
    }

    #[test]
    fn top_100_keeps_highest_not_recent() {
        let mut list: Vec<ShareRecord> = Vec::new();
        for i in 1..=150 {
            let d = if i <= 100 { (i as f64) * 1000.0 } else { (i as f64) * 10.0 };
            insert_top(
                &mut list,
                ShareRecord {
                    difficulty: d,
                    time: 1_798_600_000 + i,
                    pool: "p".into(),
                    coin: "BTC".into(),
                    worker: String::new(),
                },
                TOP_LIMIT,
            );
        }
        assert_eq!(list.len(), 100);
        assert_eq!(list[0].difficulty, 100_000.0);
        assert_eq!(list[99].difficulty, 1_500.0);
    }
}
