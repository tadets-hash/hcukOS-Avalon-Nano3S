//! hcukOS 4 pools + 4 dedicated backups (exact hcukOS formula).
//!
//! Each slot is one primary pool with its own dedicated backup and a
//! configured percentage. Rules (same as hcukOS NerdQX multi-pool manager):
//! * primary offline for `failover_secs` -> the slot moves to its dedicated
//!   backup and keeps its configured share;
//! * primary AND its backup offline -> the slot is taken out and its share is
//!   redistributed proportionally across the remaining live slots;
//! * while on backup or offline, every `recheck_min` (default 15) minutes the
//!   primary is probed; when it answers, the slot returns to its primary and
//!   the configured split is restored.
//!
//! The engine is pure (time and health are injected) so it is unit-tested on
//! the host; the runtime feeds it live stratum session state.

use serde::{Deserialize, Serialize};

use super::coin;

pub const SLOTS: usize = 4;
pub const DEFAULT_RECHECK_MIN: u32 = 15;
pub const DEFAULT_FAILOVER_SECS: u32 = 60;
/// With neither the primary nor its backup online, retry at least every two
/// minutes. A slot still mining on its backup keeps its configured recheck_min.
pub const OFFLINE_RECHECK_SECS: u64 = 120;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub pass: String,
}

impl Endpoint {
    pub fn configured(&self) -> bool {
        !self.url.trim().is_empty()
    }
    fn key(&self) -> (String, String) {
        (norm_url(&self.url), self.user.trim().to_string())
    }
}

pub fn norm_url(u: &str) -> String {
    u.trim().trim_end_matches('/').to_ascii_lowercase()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    #[serde(default)]
    pub enabled: bool,
    #[serde(flatten)]
    pub ep: Endpoint,
}

impl Default for Backup {
    fn default() -> Self {
        Self { enabled: false, ep: Endpoint::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slot {
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Configured percentage of hash time. Accepts integers or (legacy web UI)
    /// decimal numbers such as 33.33, which are rounded to the nearest integer.
    #[serde(default, deserialize_with = "de_weight")]
    pub weight: u16,
    /// Manual coin ticker or "Auto".
    #[serde(default = "auto")]
    pub coin: String,
    #[serde(flatten)]
    pub primary: Endpoint,
    #[serde(default)]
    pub backup: Backup,
}

fn yes() -> bool {
    true
}
fn auto() -> String {
    "Auto".into()
}

/// hcukOS beta.2: pool weights may arrive as JSON integers or floats (the
/// beta.1 web UI sent 2-decimal values, which `u16` rejected with HTTP 422).
fn de_weight<'de, D>(d: D) -> Result<u16, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct W;
    impl serde::de::Visitor<'_> for W {
        type Value = u16;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a pool share percentage (integer or decimal)")
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<u16, E> {
            u16::try_from(v).map_err(|_| E::custom("pool share out of range"))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<u16, E> {
            u16::try_from(v).map_err(|_| E::custom("pool share out of range"))
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<u16, E> {
            if !v.is_finite() || v < 0.0 || v > f64::from(u16::MAX) {
                return Err(E::custom("pool share out of range"));
            }
            Ok(v.round() as u16)
        }
    }
    d.deserialize_any(W)
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            weight: 0,
            coin: auto(),
            primary: Endpoint::default(),
            backup: Backup::default(),
        }
    }
}

impl Slot {
    pub fn active(&self) -> bool {
        self.enabled && self.primary.configured() && self.weight > 0
    }
    pub fn backup_usable(&self) -> bool {
        self.backup.enabled && self.backup.ep.configured()
    }
    pub fn manual_coin(&self) -> u8 {
        coin::from_ticker(&self.coin).unwrap_or(coin::COIN_AUTO)
    }
}

/// Persisted hcukOS pool configuration (`/data/userconfig/hcukos-pools.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolSet {
    #[serde(default = "recheck_default")]
    pub recheck_min: u32,
    #[serde(default = "failover_default")]
    pub failover_secs: u32,
    #[serde(default)]
    pub slots: Vec<Slot>,
}

fn recheck_default() -> u32 {
    DEFAULT_RECHECK_MIN
}
fn failover_default() -> u32 {
    DEFAULT_FAILOVER_SECS
}

impl Default for PoolSet {
    fn default() -> Self {
        Self {
            recheck_min: DEFAULT_RECHECK_MIN,
            failover_secs: DEFAULT_FAILOVER_SECS,
            slots: vec![Slot::default(); SLOTS],
        }
    }
}

impl PoolSet {
    pub fn normalized(mut self) -> Self {
        self.slots.resize(SLOTS, Slot::default());
        self.slots.truncate(SLOTS);
        if self.recheck_min == 0 || self.recheck_min > 24 * 60 {
            self.recheck_min = DEFAULT_RECHECK_MIN;
        }
        if self.failover_secs < 10 || self.failover_secs > 3600 {
            self.failover_secs = DEFAULT_FAILOVER_SECS;
        }
        self
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.slots.len() > SLOTS {
            return Err("at most 4 pools".into());
        }
        let active: Vec<&Slot> = self.slots.iter().filter(|s| s.active()).collect();
        if active.is_empty() {
            return Err("at least one enabled pool with a URL and a share above 0% is required".into());
        }
        let sum: u32 = active.iter().map(|s| u32::from(s.weight)).sum();
        if sum != 100 {
            return Err(format!("pool shares must add up to 100% (currently {sum}%)"));
        }
        for (i, s) in self.slots.iter().enumerate() {
            if s.primary.configured() && !crate::pool_config::stratum_url(s.primary.url.trim()) {
                return Err(format!("pool {}: URL must start with stratum+tcp://", i + 1));
            }
            if s.backup.ep.configured() && !crate::pool_config::stratum_url(s.backup.ep.url.trim()) {
                return Err(format!("pool {} backup: URL must start with stratum+tcp://", i + 1));
            }
            if coin::from_ticker(&s.coin).is_none() {
                return Err(format!("pool {}: unknown coin {:?}", i + 1, s.coin));
            }
            for e in [&s.primary, &s.backup.ep] {
                if e.url.contains(['\n', '\r']) || e.user.contains(['\n', '\r']) || e.pass.contains(['\n', '\r']) {
                    return Err("pool fields must not contain line breaks".into());
                }
            }
        }
        Ok(())
    }

    /// Build from Mujina's `pools.conf` (migration on first boot).
    pub fn from_mujina(entries: &[crate::pool_config::PoolEntry]) -> Self {
        let mut set = PoolSet::default();
        // weight-0 entries in Mujina are global failover backups: attach them
        // as dedicated backups in order.
        let mut backups = entries.iter().filter(|e| e.weight == 0);
        for (i, e) in entries.iter().filter(|e| e.weight > 0).take(SLOTS).enumerate() {
            set.slots[i] = Slot {
                enabled: true,
                weight: e.weight,
                primary: Endpoint { url: e.url.clone(), user: e.user.clone(), pass: e.pass.clone() },
                ..Default::default()
            };
        }
        for i in 0..SLOTS {
            if set.slots[i].active()
                && let Some(b) = backups.next()
            {
                set.slots[i].backup = Backup {
                    enabled: true,
                    ep: Endpoint { url: b.url.clone(), user: b.user.clone(), pass: b.pass.clone() },
                };
            }
        }
        set
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotState {
    Idle,
    Connecting,
    Primary,
    Backup,
    Redistributed,
}

impl SlotState {
    pub fn name(self) -> &'static str {
        match self {
            SlotState::Idle => "idle",
            SlotState::Connecting => "connecting",
            SlotState::Primary => "online",
            SlotState::Backup => "on_backup",
            SlotState::Redistributed => "redistributed",
        }
    }
}

/// Health of one stratum session as seen by the scheduler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHealth {
    pub url: String,
    pub up: bool,
}

#[derive(Debug, Clone)]
struct SlotRt {
    state: SlotState,
    /// Candidate currently used: 0 = primary, 1 = backup.
    cand: u8,
    since: u64,
    down_since: Option<u64>,
    last_probe: u64,
    probe_until: Option<u64>,
}

impl Default for SlotRt {
    fn default() -> Self {
        Self { state: SlotState::Idle, cand: 0, since: 0, down_since: None, last_probe: 0, probe_until: None }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotStatus {
    pub slot: usize,
    pub state: &'static str,
    pub on_backup: bool,
    pub live_share: u16,
    pub configured_share: u16,
    pub active_url: String,
    pub coin: &'static str,
    pub recheck_in_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct Engine {
    pub cfg: PoolSet,
    rt: Vec<SlotRt>,
    started: bool,
}

/// One stratum session the director should run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    pub slot: usize,
    pub backup: bool,
    pub entry: crate::pool_config::PoolEntry,
}

impl Engine {
    pub fn new(cfg: PoolSet) -> Self {
        Self { cfg: cfg.normalized(), rt: vec![SlotRt::default(); SLOTS], started: false }
    }

    /// Live edit without reboot. Sessions whose endpoint is unchanged keep
    /// their failover state.
    pub fn set_config(&mut self, cfg: PoolSet, now: u64) {
        let cfg = cfg.normalized();
        for i in 0..SLOTS {
            let old = &self.cfg.slots[i];
            let new = &cfg.slots[i];
            if old.primary != new.primary || old.backup != new.backup || old.active() != new.active() {
                self.rt[i] = SlotRt { since: now, last_probe: now, ..Default::default() };
            }
        }
        self.cfg = cfg;
    }

    fn health_of(sessions: &[SessionHealth], ep: &Endpoint) -> Option<bool> {
        let k = norm_url(&ep.url);
        sessions.iter().find(|s| norm_url(&s.url) == k).map(|s| s.up)
    }

    /// Sessions the director should run right now (weights already reflect
    /// failover + redistribution). Probe sessions carry weight 0.
    pub fn effective(&self) -> Vec<Effective> {
        let shares = self.live_shares();
        let mut out = Vec::new();
        for i in 0..SLOTS {
            let s = &self.cfg.slots[i];
            if !s.active() {
                continue;
            }
            let rt = &self.rt[i];
            let probing = rt.probe_until.is_some();
            let on_backup = rt.cand == 1 && s.backup_usable();
            let ep = if on_backup { &s.backup.ep } else { &s.primary };
            let w = if rt.state == SlotState::Redistributed { 0 } else { shares[i] };
            // keep a probing primary alive (weight 0) so the scheduler reports its health
            if on_backup && probing && norm_url(&s.primary.url) != norm_url(&ep.url) {
                out.push(Effective { slot: i, backup: false, entry: entry_of(&s.primary, 0) });
            }
            if rt.state == SlotState::Redistributed && probing {
                out.push(Effective { slot: i, backup: false, entry: entry_of(&s.primary, 0) });
                if s.backup_usable() && norm_url(&s.backup.ep.url) != norm_url(&s.primary.url) {
                    out.push(Effective { slot: i, backup: true, entry: entry_of(&s.backup.ep, 0) });
                }
                continue;
            }
            out.push(Effective { slot: i, backup: on_backup, entry: entry_of(ep, w) });
        }
        // merge duplicates (same url) by summing weights
        let mut merged: Vec<Effective> = Vec::new();
        for e in out {
            if let Some(m) = merged.iter_mut().find(|m| norm_url(&m.entry.url) == norm_url(&e.entry.url) && m.entry.user == e.entry.user) {
                m.entry.weight = m.entry.weight.saturating_add(e.entry.weight);
            } else {
                merged.push(e);
            }
        }
        merged
    }

    pub fn director_entries(&self) -> Vec<crate::pool_config::PoolEntry> {
        let v: Vec<_> = self.effective().into_iter().map(|e| e.entry).collect();
        if v.is_empty() {
            return v;
        }
        // Mujina requires the weights to sum to 100 when any is non-zero; if
        // every session is weight 0 (all redistributed) give each 0 -> the
        // allocator treats them as failover-only and uses the first live one.
        v
    }

    /// Live share per slot after failover/redistribution (sums to 100 when
    /// at least one slot is live).
    pub fn live_shares(&self) -> Vec<u16> {
        let mut out = vec![0u16; SLOTS];
        let live: Vec<usize> = (0..SLOTS)
            .filter(|&i| {
                self.cfg.slots[i].active()
                    && matches!(self.rt[i].state, SlotState::Primary | SlotState::Backup | SlotState::Connecting)
            })
            .collect();
        if live.is_empty() {
            // nothing confirmed live: fall back to configured split so the
            // miner keeps trying every slot
            let act: Vec<usize> = (0..SLOTS).filter(|&i| self.cfg.slots[i].active()).collect();
            return scale(&act, &self.cfg, SLOTS);
        }
        let _ = &mut out;
        scale(&live, &self.cfg, SLOTS)
    }

    /// Advance the state machine. `now` is seconds (monotonic).
    pub fn tick(&mut self, now: u64, sessions: &[SessionHealth]) {
        if !self.started {
            self.started = true;
            for r in self.rt.iter_mut() {
                r.since = now;
                r.last_probe = now;
            }
        }
        let failover = u64::from(self.cfg.failover_secs);
        let recheck = u64::from(self.cfg.recheck_min) * 60;
        const PROBE_WINDOW: u64 = 45;

        for i in 0..SLOTS {
            let s = self.cfg.slots[i].clone();
            let rt = &mut self.rt[i];
            if !s.active() {
                *rt = SlotRt::default();
                continue;
            }
            if rt.state == SlotState::Idle {
                rt.state = SlotState::Connecting;
                rt.cand = 0;
                rt.since = now;
                rt.last_probe = now;
            }
            let cur_ep = if rt.cand == 1 && s.backup_usable() { &s.backup.ep } else { &s.primary };
            let cur_up = Self::health_of(sessions, cur_ep).unwrap_or(false);
            let prim_up = Self::health_of(sessions, &s.primary).unwrap_or(false);

            match rt.state {
                SlotState::Connecting => {
                    if cur_up {
                        rt.state = if rt.cand == 1 { SlotState::Backup } else { SlotState::Primary };
                        rt.down_since = None;
                    } else if now.saturating_sub(rt.since) >= failover {
                        // fall through to failure handling below
                        Self::fail(rt, &s, now);
                    }
                }
                SlotState::Primary | SlotState::Backup => {
                    if cur_up {
                        rt.down_since = None;
                        if rt.state == SlotState::Backup {
                            // probe the primary every recheck interval
                            if let Some(until) = rt.probe_until {
                                if prim_up {
                                    rt.cand = 0;
                                    rt.state = SlotState::Primary;
                                    rt.probe_until = None;
                                    rt.last_probe = now;
                                    rt.since = now;
                                } else if now >= until {
                                    rt.probe_until = None;
                                    rt.last_probe = now;
                                }
                            } else if now.saturating_sub(rt.last_probe) >= recheck {
                                rt.probe_until = Some(now + PROBE_WINDOW);
                            }
                        }
                    } else {
                        let d = *rt.down_since.get_or_insert(now);
                        if now.saturating_sub(d) >= failover {
                            rt.down_since = None;
                            rt.probe_until = None;
                            Self::fail(rt, &s, now);
                        }
                    }
                }
                SlotState::Redistributed => {
                    // beta.11: a session kept open between probes may reconnect by itself.
                    let backup_up = s.backup_usable() && Self::health_of(sessions, &s.backup.ep).unwrap_or(false);
                    if rt.probe_until.is_none() && (prim_up || backup_up) {
                        rt.cand = if prim_up { 0 } else { 1 };
                        rt.state = if prim_up { SlotState::Primary } else { SlotState::Backup };
                        rt.last_probe = now;
                        rt.since = now;
                        rt.down_since = None;
                    } else if let Some(until) = rt.probe_until {
                        let back_up = Self::health_of(sessions, &s.backup.ep).unwrap_or(false);
                        if prim_up {
                            rt.cand = 0;
                            rt.state = SlotState::Primary;
                            rt.probe_until = None;
                            rt.last_probe = now;
                            rt.since = now;
                        } else if s.backup_usable() && back_up {
                            rt.cand = 1;
                            rt.state = SlotState::Backup;
                            rt.probe_until = None;
                            rt.last_probe = now;
                            rt.since = now;
                        } else if now >= until {
                            rt.probe_until = None;
                            rt.last_probe = now;
                        }
                    } else if now.saturating_sub(rt.last_probe) >= recheck.min(OFFLINE_RECHECK_SECS) {
                        rt.probe_until = Some(now + PROBE_WINDOW);
                        rt.cand = 0;
                    }
                }
                SlotState::Idle => {}
            }
        }
    }

    fn fail(rt: &mut SlotRt, s: &Slot, now: u64) {
        if rt.cand == 0 && s.backup_usable() {
            rt.cand = 1;
            rt.state = SlotState::Connecting;
            rt.since = now;
            rt.last_probe = now;
        } else {
            rt.state = SlotState::Redistributed;
            rt.since = now;
            rt.last_probe = now;
            rt.probe_until = None;
        }
    }

    pub fn status(&self, now: u64) -> Vec<SlotStatus> {
        let shares = self.live_shares();
        let recheck = u64::from(self.cfg.recheck_min) * 60;
        (0..SLOTS)
            .map(|i| {
                let s = &self.cfg.slots[i];
                let rt = &self.rt[i];
                let on_backup = rt.cand == 1 && s.backup_usable() && rt.state != SlotState::Redistributed;
                let ep = if on_backup { &s.backup.ep } else { &s.primary };
                let recheck_in = if s.active() && matches!(rt.state, SlotState::Backup | SlotState::Redistributed) {
                    Some(match rt.probe_until {
                        Some(_) => 0,
                        None => {
                            let interval = if rt.state == SlotState::Redistributed { recheck.min(OFFLINE_RECHECK_SECS) } else { recheck };
                            interval.saturating_sub(now.saturating_sub(rt.last_probe))
                        }
                    })
                } else {
                    None
                };
                // beta.10: live coin of the endpoint this slot uses now (address format first)
                let coin = crate::hcukos::runtime::slot_view(i, s.manual_coin(), &ep.url, &ep.user);
                let coin = coin::from_ticker(&coin.coin).unwrap_or(coin::COIN_BTC);
                SlotStatus {
                    slot: i,
                    state: if s.active() { rt.state.name() } else { "idle" },
                    on_backup,
                    live_share: if s.active() && rt.state != SlotState::Redistributed { shares[i] } else { 0 },
                    configured_share: if s.active() { s.weight } else { 0 },
                    active_url: if s.active() { ep.url.clone() } else { String::new() },
                    coin: coin::ticker(coin),
                    recheck_in_secs: recheck_in,
                }
            })
            .collect()
    }

    /// Slot + endpoint that owns `url` (for "active pool" display).
    pub fn describe_url(&self, url: &str) -> Option<(usize, bool)> {
        let k = norm_url(url);
        for i in 0..SLOTS {
            let s = &self.cfg.slots[i];
            if !s.active() {
                continue;
            }
            if norm_url(&s.primary.url) == k {
                return Some((i, false));
            }
            if s.backup_usable() && norm_url(&s.backup.ep.url) == k {
                return Some((i, true));
            }
        }
        None
    }

    pub fn state(&self, i: usize) -> SlotState {
        self.rt[i].state
    }
}

fn entry_of(ep: &Endpoint, weight: u16) -> crate::pool_config::PoolEntry {
    crate::pool_config::PoolEntry {
        url: ep.url.trim().to_string(),
        user: ep.user.trim().to_string(),
        pass: ep.pass.clone(),
        weight,
    }
}

fn scale(live: &[usize], cfg: &PoolSet, n: usize) -> Vec<u16> {
    let mut out = vec![0u16; n];
    if live.is_empty() {
        return out;
    }
    let sum: u32 = live.iter().map(|&i| u32::from(cfg.slots[i].weight)).sum();
    if sum == 0 {
        return out;
    }
    let mut assigned = 0u16;
    for (k, &i) in live.iter().enumerate() {
        let share = if k + 1 == live.len() {
            100 - assigned
        } else {
            ((u32::from(cfg.slots[i].weight) * 100) / sum) as u16
        };
        out[i] = share;
        assigned = assigned.saturating_add(share);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(url: &str) -> Endpoint {
        Endpoint { url: url.into(), user: "w".into(), pass: "x".into() }
    }
    fn slot(url: &str, w: u16, backup: Option<&str>) -> Slot {
        Slot {
            enabled: true,
            weight: w,
            primary: ep(url),
            backup: backup.map(|b| Backup { enabled: true, ep: ep(b) }).unwrap_or_default(),
            ..Default::default()
        }
    }
    fn cfg() -> PoolSet {
        PoolSet {
            slots: vec![
                slot("stratum+tcp://p1:3333", 40, Some("stratum+tcp://b1:3333")),
                slot("stratum+tcp://p2:3333", 30, Some("stratum+tcp://b2:3333")),
                slot("stratum+tcp://p3:3333", 20, None),
                slot("stratum+tcp://p4:3333", 10, None),
            ],
            ..Default::default()
        }
    }
    fn h(list: &[(&str, bool)]) -> Vec<SessionHealth> {
        list.iter().map(|(u, up)| SessionHealth { url: format!("stratum+tcp://{u}:3333"), up: *up }).collect()
    }
    fn weight_of(e: &Engine, host: &str) -> Option<u16> {
        e.effective().iter().find(|x| x.entry.url == format!("stratum+tcp://{host}:3333")).map(|x| x.entry.weight)
    }

    #[test]
    fn configured_split_when_all_online() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        assert_eq!(e.live_shares(), vec![40, 30, 20, 10]);
        assert_eq!(weight_of(&e, "p1"), Some(40));
    }

    #[test]
    fn primary_down_fails_over_to_dedicated_backup_keeping_share() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let p1down = h(&[("p1", false), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(10, &p1down);
        // still within failover grace
        assert_eq!(e.state(0), SlotState::Primary);
        e.tick(10 + 61, &p1down);
        assert_eq!(e.state(0), SlotState::Connecting);
        let b1up = h(&[("b1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(80, &b1up);
        assert_eq!(e.state(0), SlotState::Backup);
        assert_eq!(weight_of(&e, "b1"), Some(40));
        assert_eq!(e.live_shares(), vec![40, 30, 20, 10]);
    }

    #[test]
    fn both_down_redistributes_proportionally() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let down = h(&[("p1", false), ("b1", false), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(10, &down);
        e.tick(80, &down); // -> backup
        e.tick(90, &down);
        e.tick(160, &down); // backup failed too -> redistributed
        assert_eq!(e.state(0), SlotState::Redistributed);
        // 30:20:10 of 100 -> 50, 33, 17
        assert_eq!(e.live_shares(), vec![0, 50, 33, 17]);
        let st = e.status(160);
        assert_eq!(st[0].state, "redistributed");
    }

    #[test]
    fn pool_without_backup_redistributes_directly() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let down = h(&[("p1", true), ("p2", true), ("p3", false), ("p4", true)]);
        e.tick(10, &down);
        e.tick(75, &down);
        assert_eq!(e.state(2), SlotState::Redistributed);
        assert_eq!(e.live_shares(), vec![50, 37, 0, 13]); // 40:30:10 -> 50 / 37.5 / 12.5, last takes remainder
    }

    #[test]
    fn recheck_after_15_minutes_restores_primary_and_split() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let p1down = h(&[("p1", false), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(10, &p1down);
        e.tick(80, &p1down);
        let b1up = h(&[("b1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(85, &b1up);
        assert_eq!(e.state(0), SlotState::Backup);
        // before 15 min: no probe
        e.tick(85 + 14 * 60, &b1up);
        assert!(weight_of(&e, "p1").is_none());
        // 15 min after failover: primary probed
        let t = 80 + 15 * 60 + 1;
        e.tick(t, &b1up);
        assert_eq!(weight_of(&e, "p1"), Some(0));
        assert!(e.status(t)[0].recheck_in_secs == Some(0));
        // primary answers -> back on primary, split restored
        let back = h(&[("p1", true), ("b1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(t + 5, &back);
        assert_eq!(e.state(0), SlotState::Primary);
        assert_eq!(weight_of(&e, "p1"), Some(40));
        assert!(weight_of(&e, "b1").is_none());
    }

    #[test]
    fn redistributed_slot_returns_on_recheck() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let down = h(&[("p1", true), ("p2", true), ("p3", false), ("p4", true)]);
        e.tick(10, &down);
        e.tick(75, &down);
        assert_eq!(e.state(2), SlotState::Redistributed);
        e.tick(75 + 15 * 60, &down);
        let back = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(75 + 15 * 60 + 5, &back);
        assert_eq!(e.state(2), SlotState::Primary);
        assert_eq!(e.live_shares(), vec![40, 30, 20, 10]);
    }

    #[test]
    fn live_edit_keeps_unchanged_sessions_state() {
        let mut e = Engine::new(cfg());
        let all = h(&[("p1", true), ("p2", true), ("p3", true), ("p4", true)]);
        e.tick(0, &all);
        e.tick(5, &all);
        let mut c = cfg();
        c.slots[0].weight = 50;
        c.slots[1].weight = 20;
        e.set_config(c, 10);
        e.tick(11, &all);
        assert_eq!(e.state(0), SlotState::Primary);
        assert_eq!(e.live_shares(), vec![50, 20, 20, 10]);
    }

    #[test]
    fn validation() {
        let mut c = cfg();
        assert!(c.validate().is_ok());
        c.slots[0].weight = 41;
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.slots[1].primary.url = "stratum+ssl://x:1".into();
        assert!(c.validate().is_err());
        let mut c = cfg();
        c.slots[2].coin = "DOGE".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn migrate_from_mujina_weight_zero_backup() {
        use crate::pool_config::PoolEntry;
        let m = vec![
            PoolEntry { url: "stratum+tcp://a:1".into(), user: "u".into(), pass: "x".into(), weight: 70 },
            PoolEntry { url: "stratum+tcp://b:1".into(), user: "u".into(), pass: "x".into(), weight: 30 },
            PoolEntry { url: "stratum+tcp://c:1".into(), user: "u".into(), pass: "x".into(), weight: 0 },
        ];
        let s = PoolSet::from_mujina(&m);
        assert_eq!(s.slots[0].weight, 70);
        assert!(s.slots[0].backup_usable());
        assert_eq!(s.slots[0].backup.ep.url, "stratum+tcp://c:1");
        assert!(!s.slots[1].backup_usable());
    }

    #[test]
    fn weights_accept_integers_and_decimals() {
        // beta.2: the beta.1 web UI sent 2-decimal weights (HTTP 422 before).
        let j = r#"{"slots":[{"weight":33.33,"url":"stratum+tcp://a:1"},{"weight":33.33,"url":"stratum+tcp://b:1"},{"weight":33.34,"url":"stratum+tcp://c:1"},{"weight":0}]}"#;
        let set: PoolSet = serde_json::from_str(j).unwrap();
        assert_eq!(set.slots.iter().map(|s| s.weight).collect::<Vec<_>>(), vec![33, 33, 33, 0]);
        let j = r#"{"slots":[{"weight":70},{"weight":30},{"weight":"x"}]}"#;
        assert!(serde_json::from_str::<PoolSet>(j).is_err());
        let j = r#"{"slots":[{"weight":-1}]}"#;
        assert!(serde_json::from_str::<PoolSet>(j).is_err());
        let set: PoolSet = serde_json::from_str(r#"{"slots":[{"weight":70},{"weight":30}]}"#).unwrap();
        assert_eq!((set.slots[0].weight, set.slots[1].weight), (70, 30));
    }
}
