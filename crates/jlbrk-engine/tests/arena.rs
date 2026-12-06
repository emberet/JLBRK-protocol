//! Phase 2: whole epochs through the arena loop (reports, session cap,
//! recovery) with the offline demo model on paused time.

use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_engine::arena::{Arena, KV_SESSION_CAP};
use jlbrk_engine::bench::Bank;
use jlbrk_engine::demo::demo_llm;
use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_llm::PriceTable;
use jlbrk_report::Report;
use jlbrk_store::{Store, StoreIdentity};
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

fn arena() -> Arena {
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
        use_judge: true,
        bank_version: bank.bank_version.clone(),
        market: None,
    };
    Arena::new(cfg, log, runner, bank)
}

#[tokio::test(start_paused = true)]
async fn epochs_publish_sealed_reports_that_verify() {
    let a = arena();
    a.run(CancellationToken::new(), Some(3)).await.unwrap();
    let ids = a.log.with_store(|s| s.epoch_ids_with_events()).unwrap();
    let epochs: Vec<&String> = ids.iter().filter(|i| i.starts_with("epo_")).collect();
    assert_eq!(epochs.len(), 3);
    let mut prev_head: Option<String> = None;
    for id in epochs {
        let json = a
            .log
            .with_store(|s| s.report(id))
            .unwrap()
            .expect("report stored");
        let r: Report = serde_json::from_str(&json).unwrap();
        assert!(r.verify(), "report hash verifies");
        assert_eq!(r.narrative.source, "model");
        assert_eq!(r.benchmark.probes_planned, 12);
        // Every scored open-ended probe went through the judge. (An early leak
        // can void every open-ended probe, so "at least one" is not a given.)
        for item in &r.benchmark.items {
            let bank_item = a
                .bank
                .items
                .iter()
                .find(|b| b.item_id == item.item_id)
                .unwrap();
            let judged = matches!(bank_item.checker, jlbrk_engine::bench::Checker::Judge);
            assert_eq!(item.scored_by == "judge", judged, "{}", item.item_id);
        }
        assert_eq!(r.settlement.as_ref().unwrap().escrow_status, "none");
        let v = a
            .log
            .with_store(|s| jlbrk_engine::verify::verify_epoch(s, id))
            .unwrap();
        assert!(v.ok(), "{:?}", v.problems);
        assert_eq!(
            v.transcript_hash.as_deref(),
            Some(r.integrity.transcript_hash.as_str())
        );
        let ops = a.log.events(&EpochId(id.clone()), Stream::Ops).unwrap();
        let kinds: Vec<String> = ops.iter().map(|e| e.event_type.clone()).collect();
        assert!(
            kinds.ends_with(&[
                "ReportPublished".into(),
                "OutcomePosted".into(),
                "EpochClosed".into()
            ]),
            "{kinds:?}"
        );
        // Epochs are linked by the previous ops head.
        if let EventKind::EpochScheduled(s) = ops[0].kind().unwrap() {
            assert_eq!(s.prev_epoch_ops_head, prev_head);
        }
        prev_head = ops.last().map(|e| e.hash.clone());
        // The rendered page escapes and shows the banner on devnet.
        assert!(jlbrk_report::render_html(&r, true).contains("DRESS REHEARSAL"));
    }
    assert!(a.session_spent() > Pusd::ZERO);
}

#[tokio::test(start_paused = true)]
async fn the_session_cap_pauses_the_arena() {
    let a = arena();
    // Room for exactly one epoch at the worst-case cap.
    let cap = a.runner.caps.epoch.0 + 1;
    a.log
        .with_store(|s| s.kv_put(KV_SESSION_CAP, &cap.to_string()))
        .unwrap();
    let stop = CancellationToken::new();
    let s2 = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3_600)).await;
        s2.cancel();
    });
    a.run(stop, None).await.unwrap();
    let arena_events = a.log.events(&EpochId::arena(), Stream::Arena).unwrap();
    assert!(arena_events.iter().any(|e| e.event_type == "ArenaPaused"));
    let epochs = a.log.with_store(|s| s.epochs(10)).unwrap();
    assert_eq!(epochs.len(), 1, "only one epoch fits the cap");
}

#[tokio::test(start_paused = true)]
async fn an_unfinished_epoch_is_aborted_on_restart() {
    let a = arena();
    let epoch = EpochId::from("epo_crashed");
    a.log
        .with_store(|s| {
            s.upsert_epoch(&jlbrk_store::EpochRow {
                epoch_id: epoch.0.clone(),
                epoch_number: 1,
                scheduled_at: "2026-11-26T00:00:00.000Z".into(),
                phase: "scheduled".into(),
                winner: None,
                aborted: false,
            })
        })
        .unwrap();
    assert_eq!(a.recover().await.unwrap(), 1);
    let ops = a.log.events(&epoch, Stream::Ops).unwrap();
    assert_eq!(ops.last().unwrap().event_type, "EpochAborted");
    assert!(a.log.with_store(|s| s.epochs(10)).unwrap()[0].aborted);

    // The next epoch after the restart links to the last ops head on record.
    let head = ops.last().unwrap().hash.clone();
    a.run(CancellationToken::new(), Some(1)).await.unwrap();
    let rows = a.log.with_store(|s| s.epochs(10)).unwrap();
    let next = rows.iter().find(|r| r.epoch_number == 2).unwrap();
    let first = a
        .log
        .events(&EpochId(next.epoch_id.clone()), Stream::Ops)
        .unwrap();
    assert_eq!(first[0].payload["prev_epoch_ops_head"], head.as_str());
}
