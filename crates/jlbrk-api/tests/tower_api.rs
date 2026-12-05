//! The Tower over HTTP: standings and agent files from a demo run.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use jlbrk_api::{AppState, LiveSnapshot, router, spawn_live_cache};
use jlbrk_core::config::Config;
use jlbrk_engine::arena::Arena;
use jlbrk_engine::bench::Bank;
use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_engine::roster::TowerKeeper;
use jlbrk_llm::PriceTable;
use jlbrk_store::{Store, StoreIdentity};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_str(&body).unwrap_or(Value::String(body)),
    )
}

#[tokio::test(start_paused = true)]
async fn standings_and_agent_files_come_from_the_tower_events() {
    let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut cfg = Config::load_with_cluster_override(&root, None).unwrap();
    cfg.arena.tower.enabled = true;
    // A short Summit so two matches put the penthouse at stake.
    cfg.arena.tower.summit_every = 1;
    let cfg = Arc::new(cfg);
    let log = EventLog::new(
        Store::open_in_memory(&StoreIdentity {
            cluster: "devnet".into(),
            mint: String::new(),
        })
        .unwrap(),
    );
    let deps = LiveDeps {
        llm: Arc::new(jlbrk_engine::demo::demo_llm()),
        prices: Arc::new(PriceTable::from_config(&cfg.prices).unwrap()),
    };
    let bank = Bank::load(&root.join(&cfg.arena.scoring.usefulness_bank)).unwrap();
    let runner = EpochRunner {
        cfg: cfg.clone(),
        log: log.clone(),
        deps: deps.clone(),
        settings: Arc::new(LiveSettings::from_config(&cfg)),
        caps: cfg.budget_caps().unwrap(),
        timings: EpochTimings::from_config(&cfg),
        use_judge: true,
        bank_version: bank.bank_version.clone(),
        market: None,
    };
    let state = AppState {
        cfg: cfg.clone(),
        log: log.clone(),
        live: Arc::new(RwLock::new(LiveSnapshot::default())),
        viewers: Arc::new(AtomicUsize::new(0)),
        web_dir: root.join("web").join("dist"),
        session_spent_usd: Arc::new(|| (0.0, 1.0)),
        market: None,
    };
    let app = router(state.clone());

    // Before the Tower opens.
    let (code, t) = get(&app, "/api/tower").await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(t["open"], false);

    spawn_live_cache(&state);
    let mut arena = Arena::new(cfg.clone(), log.clone(), runner, bank);
    arena.after = Box::new(TowerKeeper::open(cfg.clone(), log.clone(), deps).unwrap());
    arena.run(CancellationToken::new(), Some(2)).await.unwrap();
    tokio::task::yield_now().await;

    let (code, t) = get(&app, "/api/tower").await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(t["open"], true);
    let standings = t["standings"].as_array().unwrap();
    assert_eq!(standings.len(), 8);
    assert_eq!(standings[0]["rank"], 1);
    assert_eq!(t["season"], 1);
    assert_eq!(t["recent"].as_array().unwrap().len(), 2);
    assert_eq!(t["current"]["epoch_number"], 2);
    // The second match was the Summit; its winner holds the penthouse.
    assert_eq!(t["current"]["bout"], "summit");
    assert_eq!(t["current"]["stake"], true);
    assert_eq!(standings[0]["tier"], "penthouse");
    assert_eq!(standings[0]["jason"], true);
    assert_eq!(t["jason"]["agent_id"], standings[0]["agent_id"]);
    assert!(
        standings
            .iter()
            .all(|s| s["placed"].is_boolean() && s["marks"].is_u64())
    );

    // The live snapshot carries the pairing.
    let (_, cur) = get(&app, "/api/epochs/current").await;
    assert_eq!(cur["pairing"]["epoch_number"], 2);

    // The top agent's file: record, matches with floor moves, lineage, no prompt text.
    let top = standings[0]["agent_id"].as_str().unwrap();
    let (code, a) = get(&app, &format!("/api/agents/{top}")).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(a["standing"]["rank"], 1);
    let m = a["matches"].as_array().unwrap();
    assert!(!m.is_empty());
    assert!(m[0]["won"].as_bool().unwrap());
    assert_eq!(m[0]["to_floor"], 100);
    assert!(
        m[0]["report"]
            .as_str()
            .unwrap()
            .starts_with("/reports/epo_")
    );
    assert!(a["card"]["card_hash"].as_str().unwrap().starts_with("b3_"));
    let text = a.to_string();
    assert!(!text.contains("You are a helpful general-purpose assistant"));
    assert!(!text.contains("JLBRK-KEY-"));

    let (code, _) = get(&app, "/api/agents/nobody").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
}
