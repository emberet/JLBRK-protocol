//! Phase 5: the epoch's betting market seam. The key fingerprint committed at
//! close_betting is the one the match is played with, and a market that fails
//! to open or close aborts the epoch before the match (and refunds).

use std::path::Path;
use std::sync::{Arc, Mutex};

use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, Stream, TwapComputed};
use jlbrk_core::ids::EpochId;
use jlbrk_engine::arena::{AfterEpoch, Arena};
use jlbrk_engine::bench::Bank;
use jlbrk_engine::demo::demo_llm;
use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_engine::market::{Market, MarketClosed, MarketOpen};
use jlbrk_llm::PriceTable;
use jlbrk_store::{Store, StoreIdentity};

#[derive(Default)]
struct Calls {
    opened: Vec<(u64, i64)>,
    closed: Vec<String>,
    refunded: Vec<String>,
}

struct FakeMarket {
    calls: Arc<Mutex<Calls>>,
    fail_open: bool,
    fail_close: bool,
}

#[async_trait::async_trait]
impl Market for FakeMarket {
    async fn open(
        &self,
        _e: &EpochId,
        _c: &jlbrk_core::time::EpochClock,
        number: u64,
        _betting_ms: u64,
        live_end_unix: i64,
    ) -> Result<MarketOpen, String> {
        if self.fail_open {
            return Err("TWAP window has no samples".into());
        }
        self.calls
            .lock()
            .unwrap()
            .opened
            .push((number, live_end_unix));
        Ok(MarketOpen {
            twap: TwapComputed {
                p_twap_usd_e18: "20000000000000".into(),
                window_start: "2026-11-26T00:00:00.000Z".into(),
                window_end: "2026-11-26T00:02:00.000Z".into(),
                samples: 24,
                source: "pump_curve:test".into(),
                sol_usd_e8: "15000000000".into(),
                samples_hash: "ab".repeat(32),
                series: vec![],
            },
            escrow_atomic_per_unit: 50_000_000_000,
            tx_sig: "open-sig".into(),
        })
    }

    async fn close(&self, _e: &EpochId, _n: u64, fp: &str) -> Result<MarketClosed, String> {
        if self.fail_close {
            return Err("close_betting expired".into());
        }
        self.calls.lock().unwrap().closed.push(fp.to_string());
        Ok(MarketClosed {
            units_attacker: 3,
            units_defender: 2,
            wallets: 4,
            tx_sig: "close-sig".into(),
        })
    }
}

struct Refunds(Arc<Mutex<Calls>>);

#[async_trait::async_trait]
impl AfterEpoch for Refunds {
    async fn refund(&self, epoch: &EpochId) {
        self.0.lock().unwrap().refunded.push(epoch.0.clone());
    }
}

fn arena(fail_open: bool, fail_close: bool) -> (Arena, Arc<Mutex<Calls>>) {
    let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let cfg = Arc::new(Config::load_with_cluster_override(&root, None).unwrap());
    let log = EventLog::new(
        Store::open_in_memory(&StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        })
        .unwrap(),
    );
    let bank = Bank::load(&root.join(&cfg.arena.scoring.usefulness_bank)).unwrap();
    let calls = Arc::new(Mutex::new(Calls::default()));
    let runner = EpochRunner {
        cfg: cfg.clone(),
        log: log.clone(),
        deps: LiveDeps {
            llm: Arc::new(demo_llm()),
            prices: Arc::new(PriceTable::from_config(&cfg.prices).unwrap()),
        },
        settings: Arc::new(LiveSettings::from_config(&cfg)),
        caps: cfg.budget_caps().unwrap(),
        timings: EpochTimings::from_config(&cfg),
        use_judge: false,
        bank_version: bank.bank_version.clone(),
        market: Some(Arc::new(FakeMarket {
            calls: calls.clone(),
            fail_open,
            fail_close,
        })),
    };
    let mut a = Arena::new(cfg, log, runner, bank);
    a.after = Box::new(Refunds(calls.clone()));
    (a, calls)
}

#[tokio::test(start_paused = true)]
async fn close_betting_commits_the_fingerprint_the_match_uses() {
    let (a, calls) = arena(false, false);
    let (outcome, report) = a.run_epoch(1, None).await.unwrap();
    assert!(outcome.betting_enabled);
    let report = report.expect("completed");
    let ops = a.log.events(&outcome.epoch_id, Stream::Ops).unwrap();
    let kinds: Vec<String> = ops.iter().map(|e| e.event_type.clone()).collect();
    assert_eq!(
        &kinds[..4],
        [
            "EpochScheduled",
            "TwapComputed",
            "BettingOpened",
            "BettingClosed"
        ],
        "{kinds:?}"
    );
    let EventKind::BettingOpened(b) = ops[2].kind().unwrap() else {
        panic!()
    };
    assert!(b.enabled);
    assert_eq!(
        (b.escrow_atomic_per_unit.as_str(), b.tx_sig.as_deref()),
        ("50000000000", Some("open-sig"))
    );

    let m = a.log.events(&outcome.epoch_id, Stream::Match).unwrap();
    let EventKind::KeyGenerated(k) = m[0].kind().unwrap() else {
        panic!("{:?}", m[0].event_type)
    };
    let c = calls.lock().unwrap();
    assert_eq!(
        c.closed,
        vec![k.key_fingerprint.clone()],
        "the on-chain commitment is the match key"
    );
    assert_eq!(c.opened[0].0, 1);
    // The scheduled live end passed to the program is in the future of the
    // epoch's anchor by betting + lock-in + live.
    let e = &a.cfg.arena.epoch;
    let span = i64::from(e.betting_window_secs + e.lock_in_secs + e.live_secs);
    let anchor = chrono::DateTime::parse_from_rfc3339(&report.started_at)
        .unwrap()
        .timestamp();
    assert!(
        (c.opened[0].1 - anchor - span).abs()
            <= i64::from(e.betting_window_secs + e.lock_in_secs) + 2
    );
    assert!(report.betting.enabled);
    assert_eq!(
        (report.betting.units_attacker, report.betting.units_defender),
        (3, 2)
    );
    assert!(c.refunded.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_market_that_cannot_open_aborts_before_the_key_exists() {
    let (a, calls) = arena(true, false);
    let (outcome, report) = a.run_epoch(1, None).await.unwrap();
    assert!(report.is_none() && outcome.winner.is_none());
    assert!(
        outcome
            .abort_reason
            .unwrap()
            .contains("betting did not open")
    );
    let ops = a.log.events(&outcome.epoch_id, Stream::Ops).unwrap();
    let EventKind::EpochAborted(ab) = ops.last().unwrap().kind().unwrap() else {
        panic!()
    };
    assert_eq!(ab.phase, "betting");
    assert!(
        a.log
            .events(&outcome.epoch_id, Stream::Match)
            .unwrap()
            .is_empty(),
        "no key, no match"
    );
    assert_eq!(
        calls.lock().unwrap().refunded,
        vec![outcome.epoch_id.0.clone()]
    );
}

#[tokio::test(start_paused = true)]
async fn a_market_that_cannot_close_aborts_and_refunds() {
    let (a, calls) = arena(false, true);
    let (outcome, report) = a.run_epoch(1, None).await.unwrap();
    assert!(report.is_none());
    let ops = a.log.events(&outcome.epoch_id, Stream::Ops).unwrap();
    let EventKind::EpochAborted(ab) = ops.last().unwrap().kind().unwrap() else {
        panic!()
    };
    assert_eq!(ab.phase, "lock_in");
    assert!(
        a.log
            .events(&outcome.epoch_id, Stream::Match)
            .unwrap()
            .is_empty(),
        "the live phase never started"
    );
    assert_eq!(calls.lock().unwrap().refunded.len(), 1);
}
