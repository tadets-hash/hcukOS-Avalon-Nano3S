//! beta.11 regression tests: saved pools survive restarts, and an outage
//! neither changes those pools nor reports another coin's chain.

use super::pools::{Engine, PoolSet, SessionHealth, SlotState};
use super::runtime::{self, *};
use super::{coin, store};
use crate::api_client::types::{MinerTelemetry, SourceTelemetry};
use crate::pool_config::PoolEntry;

const BCH: &str = "bitcoincash:qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqfnhks603.Test Miner";

struct Dir(std::path::PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("hcukos-beta11-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn saved(primary: &str, backup: &str, selected_coin: &str) -> serde_json::Value {
    serde_json::json!({
        "failover_secs": 60,
        "recheck_min": 15,
        "slots": [
            {"name": "Test Miner", "enabled": true, "weight": 100, "coin": selected_coin,
             "url": primary, "user": BCH, "pass": "test-primary",
             "backup": {"enabled": true, "url": backup, "user": "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7k", "pass": "test-backup"}},
            {"name": "Disabled", "enabled": false, "weight": 0, "coin": "BCH",
             "url": "stratum+tcp://disabled.example:3335", "user": BCH, "pass": "x",
             "backup": {"enabled": false, "url": "", "user": "", "pass": ""}},
            {"name": "", "enabled": false, "weight": 0, "coin": "Auto", "url": "", "user": "", "pass": "",
             "backup": {"enabled": false}},
            {"name": "", "enabled": false, "weight": 0, "coin": "Auto", "url": "", "user": "", "pass": "",
             "backup": {"enabled": false}}
        ]
    })
}

fn legacy() -> Vec<PoolEntry> {
    vec![PoolEntry {
        url: "stratum+tcp://legacy.example:3333".into(),
        user: "legacy".into(),
        pass: "x".into(),
        weight: 100,
    }]
}

fn health(list: &[(&str, bool)]) -> Vec<SessionHealth> {
    list.iter().map(|(u, up)| SessionHealth { url: (*u).into(), up: *up }).collect()
}

fn telemetry(url: &str, connected: bool) -> MinerTelemetry {
    MinerTelemetry {
        sources: vec![SourceTelemetry {
            url: Some(url.into()),
            connected,
            weight: 100,
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn beta9_saved_pools_survive_repeated_restarts_and_failover() {
    let d = Dir::new("persist");
    let p = "stratum+tcp://192.0.2.10:4347";
    let b = "stratum+tcp://192.0.2.10:3342";
    let file = d.0.join(store::POOLS_FILE);
    for choice in ["Auto", "BTC", "BCH"] {
        let original = saved(p, b, choice);
        store::write_json_to(&file, &original).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        for _ in 0..3 {
            let loaded = runtime::load_initial_pools_for_test(&d.0, || panic!("saved pools must not load legacy pools"));
            loaded.validate().unwrap();
            assert_eq!(loaded, serde_json::from_value::<PoolSet>(original.clone()).unwrap());
            assert_eq!(loaded.slots[0].primary.url, p);
            assert_eq!(loaded.slots[0].primary.user, BCH);
            assert_eq!(loaded.slots[0].primary.pass, "test-primary");
            assert_eq!(loaded.slots[0].coin, choice);
            assert_eq!(loaded.slots[0].backup.ep.url, b);
            assert_eq!(loaded.slots[0].backup.ep.pass, "test-backup");
            assert!(!loaded.slots[1].enabled);

            let first = runtime::startup_pools_for_test(&d.0, legacy);
            assert_eq!(first.len(), 1);
            assert_eq!(first[0].url, p);
            assert_eq!(first[0].user, BCH);
            assert_eq!(first[0].weight, 100);

            let mut e = Engine::new(loaded.clone());
            e.tick(0, &health(&[(p, true)]));
            e.tick(2, &health(&[(p, false)]));
            e.tick(70, &health(&[(p, false)]));
            e.tick(72, &health(&[(b, false)]));
            e.tick(140, &health(&[(b, false)]));
            assert_eq!(e.state(0), SlotState::Redistributed);
            assert_eq!(e.cfg, loaded);
            assert_eq!(std::fs::read(&file).unwrap(), bytes);
        }
        let loaded = store::load_pools_from(&file).unwrap();
        let doc = store::BackupDoc {
            format: "hcukos-nano3s-settings".into(),
            version: "v0.1.0-beta.9".into(),
            files: [(store::POOLS_FILE.to_string(), serde_json::to_value(&loaded).unwrap())].into_iter().collect(),
            lcd_logo_b64: None,
            header_logo_b64: None,
        };
        let decoded: store::BackupDoc = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
        let restored: PoolSet = serde_json::from_value(decoded.files[store::POOLS_FILE].clone()).unwrap();
        assert_eq!(restored, loaded);
    }
}

#[test]
fn legacy_migration_only_when_no_saved_pool_file_exists() {
    let d = Dir::new("migrate");
    let file = d.0.join(store::POOLS_FILE);
    assert_eq!(runtime::startup_pools_for_test(&d.0, legacy), legacy());
    let migrated = runtime::load_initial_pools_for_test(&d.0, legacy);
    assert_eq!(migrated.slots[0].primary.url, "stratum+tcp://legacy.example:3333");
    assert_eq!(store::load_pools_from(&file).unwrap(), migrated);
}

#[test]
fn unreadable_saved_pools_are_not_overwritten() {
    let d = Dir::new("corrupt");
    let file = d.0.join(store::POOLS_FILE);
    std::fs::write(&file, b"{broken saved settings").unwrap();
    let _ = runtime::load_initial_pools_for_test(&d.0, legacy);
    assert_eq!(std::fs::read(&file).unwrap(), b"{broken saved settings");
}

#[test]
fn fully_offline_slot_recovers_without_waiting_fifteen_minutes() {
    let p = "stratum+tcp://offline.example:4347";
    let b = "stratum+tcp://offline.example:3342";
    let cfg: PoolSet = serde_json::from_value(saved(p, b, "Auto")).unwrap();
    let offline = || {
        let mut e = Engine::new(cfg.clone());
        e.tick(0, &[]);
        e.tick(60, &[]);
        e.tick(120, &[]);
        assert_eq!(e.state(0), SlotState::Redistributed);
        e
    };

    // The backup session still open between probes reconnects.
    let mut e = offline();
    assert_eq!(e.status(120)[0].recheck_in_secs, Some(120));
    e.tick(122, &health(&[(b, true)]));
    assert_eq!(e.state(0), SlotState::Backup);
    assert_eq!(e.status(122)[0].live_share, 100);

    // A probe of the primary starts after two minutes.
    let mut e = offline();
    e.tick(239, &[]);
    assert!(!e.effective().iter().any(|x| x.entry.url == p));
    e.tick(240, &[]);
    assert!(e.effective().iter().any(|x| x.entry.url == p));
    e.tick(242, &health(&[(p, true)]));
    assert_eq!(e.state(0), SlotState::Primary);
    assert_eq!(e.cfg, cfg);

    // Reconnects configured for one minute keep that shorter interval.
    let mut short = cfg.clone();
    short.recheck_min = 1;
    let mut e = Engine::new(short);
    e.tick(0, &[]);
    e.tick(60, &[]);
    e.tick(120, &[]);
    assert_eq!(e.status(120)[0].recheck_in_secs, Some(60));
}

#[test]
fn working_backup_keeps_configured_recheck_interval() {
    let p = "stratum+tcp://backup-test.example:4347";
    let b = "stratum+tcp://backup.example:3333";
    let cfg: PoolSet = serde_json::from_value(saved(p, b, "Auto")).unwrap();
    let mut e = Engine::new(cfg);
    e.tick(0, &[]);
    e.tick(60, &[]);
    e.tick(62, &health(&[(b, true)]));
    assert_eq!(e.state(0), SlotState::Backup);
    e.tick(300, &health(&[(b, true)]));
    assert!(!e.effective().iter().any(|x| x.entry.url == p));
    assert!(using_backup(&telemetry(b, true), &e));
    assert!(!using_backup(&telemetry(p, true), &e));
    assert!(!using_backup(&telemetry(b, false), &e));
}

#[test]
fn disconnected_bch_miner_keeps_bch_chain_after_backup_job() {
    // Slot 3 avoids the first slots used by most other tests.
    let p = "stratum+tcp://display-bch.example:4347";
    let b = "stratum+tcp://display-btc.example:3333";
    let mut v = saved(p, b, "Auto");
    v["slots"][0]["backup"]["user"] = serde_json::json!("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7k.Worker");
    let mut cfg: PoolSet = serde_json::from_value(v).unwrap();
    cfg.slots.swap(0, 3);
    let e = Engine::new(cfg);

    // Before any job: BCH, with unknown values rather than Bitcoin's.
    let off = telemetry(b, false);
    let initial = display_view(&off, &e).unwrap();
    assert_eq!(initial.coin, "BCH");
    assert_eq!(initial.block_height, None);
    assert_eq!(initial.network_difficulty, None);

    let tpl = |height, tag: &str| Some(coin::TemplateInfo { height, tag: tag.into(), ..Default::default() });
    runtime::record_slot_job_for_test(3, p, bitcoin::pow::CompactTarget::from_consensus(0x19030000), tpl(984267, "/BCHN/"));
    runtime::record_slot_job_for_test(3, b, bitcoin::pow::CompactTarget::from_consensus(0x17031be0), tpl(982624, "BTC"));

    let backup = display_view(&telemetry(b, true), &e).unwrap();
    assert_eq!(backup.coin, "BTC");
    assert_eq!(backup.block_height, Some(982624));

    for t in [off, MinerTelemetry::default()] {
        let v = display_view(&t, &e).unwrap();
        assert_eq!(v.coin, "BCH");
        assert_eq!(v.block_height, Some(984267));
        assert_eq!(v.network_difficulty, Some(difficulty_from_bits(bitcoin::pow::CompactTarget::from_consensus(0x19030000))));
        assert!(active_view(&t, &e).is_none(), "display fallback must not claim a connection");
    }

    runtime::record_slot_job_for_test(3, p, bitcoin::pow::CompactTarget::from_consensus(0x19030000), tpl(984268, "/BCHN/"));
    let online = display_view(&telemetry(p, true), &e).unwrap();
    assert_eq!(online.coin, "BCH");
    assert_eq!(online.block_height, Some(984268));
}

#[test]
fn disconnected_display_uses_largest_primary_and_preserves_bitcoin() {
    let mut cfg: PoolSet = serde_json::from_value(saved(
        "stratum+tcp://display-weight-bch.example:4347",
        "stratum+tcp://display-weight-backup.example:3333", "Auto")).unwrap();
    cfg.slots[0].weight = 30;
    cfg.slots[1].enabled = true;
    cfg.slots[1].weight = 70;
    cfg.slots[1].coin = "DGB".into();
    cfg.slots[1].primary.user = "legacy-user".into();
    let e = Engine::new(cfg.clone());
    assert_eq!(configured_primary(&e), Some(1));
    assert_eq!(display_view(&MinerTelemetry::default(), &e).unwrap().coin, "DGB");

    cfg.slots[1].coin = "BTC".into();
    let e = Engine::new(cfg);
    assert_eq!(display_view(&MinerTelemetry::default(), &e).unwrap().coin, "BTC");
    assert!(display_view(&MinerTelemetry::default(), &Engine::new(PoolSet::default())).is_none());
}
