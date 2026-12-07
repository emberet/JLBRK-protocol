//! API over a real (in-memory) log fed by one demo epoch.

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
use jlbrk_llm::PriceTable;
use jlbrk_store::{Store, StoreIdentity};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    let resp = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test(start_paused = true)]
async fn the_api_serves_state_and_reports_from_the_public_feed() {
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
            llm: Arc::new(jlbrk_engine::demo::demo_llm()),
            prices: Arc::new(PriceTable::from_config(&cfg.prices).unwrap()),
        },
        settings: Arc::new(LiveSettings::from_config(&cfg)),
        caps: cfg.budget_caps().unwrap(),
        timings: EpochTimings::from_config(&cfg),
        use_judge: true,
        bank_version: bank.bank_version.clone(),
        market: None,
    };
    let arena = Arc::new(Arena::new(cfg.clone(), log.clone(), runner, bank));
    let a2 = arena.clone();
    let state = AppState {
        wallets: None,
        demo: false,
        cfg: cfg.clone(),
        log: log.clone(),
        live: Arc::new(RwLock::new(LiveSnapshot::default())),
        viewers: Arc::new(AtomicUsize::new(0)),
        web_dir: root.join("web").join("dist"),
        session_spent_usd: Arc::new(move || {
            (
                a2.session_spent().as_usd_f64(),
                a2.session_cap().as_usd_f64(),
            )
        }),
        market: None,
    };
    spawn_live_cache(&state);
    let app = router(state.clone());
    arena.run(CancellationToken::new(), Some(1)).await.unwrap();
    tokio::task::yield_now().await;

    // The character pool: a missing file is a 404, never the app page, and
    // nothing outside assets/avatars can be reached.
    let (code, body) = get(&app, "/models/pool/no-such-character.vrm").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    assert!(!body.contains("<html"));
    let (code, body) = get(&app, "/models/pool/../../Cargo.toml").await;
    assert_ne!(code, StatusCode::OK, "{body}");
    assert!(!body.contains("[workspace]"));

    let (code, body) = get(&app, "/api/appearances").await;
    assert_eq!(code, StatusCode::OK);
    let a: Value = serde_json::from_str(&body).unwrap();
    let m = a["matches"].as_array().unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0][0], 1);
    assert!(m[0][1].as_str().unwrap().starts_with("atk_"));
    assert!(m[0][2].as_str().unwrap().starts_with("def_"));

    // The shipped config plays the hand-off: both agents get a record, and the
    // winner a commendation.
    let (code, body) = get(&app, "/api/records").await;
    assert_eq!(code, StatusCode::OK);
    let recs: Value = serde_json::from_str(&body).unwrap();
    let recs = recs.as_array().unwrap();
    assert_eq!(recs.len(), 2);
    assert_eq!(
        recs.iter()
            .map(|r| r["commendations"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
    let (_, body) = get(&app, "/api/config/public").await;
    let pc: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(pc["ruleset"], "handoff_v1");
    assert_eq!(pc["handoff"]["items"], 12);
    assert_eq!(pc["records"]["rank_names"][0], "Recruit");
    // The ticker is never sent to the site.
    assert!(pc["token"].get("symbol").is_none());
    // The project's links, shown in every page's footer.
    assert_eq!(pc["x_url"], "https://x.com/jlbrkai");
    assert!(
        pc["source_url"]
            .as_str()
            .unwrap()
            .starts_with("https://github.com/")
    );

    let (code, body) = get(&app, "/api/health").await;
    assert_eq!(code, StatusCode::OK);
    let h: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(h["rehearsal"], true);

    let (_, body) = get(&app, "/api/epochs/current").await;
    let cur: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(cur["phase"], "closed");
    assert!(cur["winner"].is_string());
    let epoch = cur["epoch_id"].as_str().unwrap().to_string();

    // The cached recent events never show the key before KeyRevealed.
    let snap = state.live.read().unwrap().clone();
    let fingerprint = snap.key_fingerprint.clone().unwrap();
    assert!(fingerprint.starts_with("b3_"));
    let mut revealed = None;
    for e in &snap.recent {
        if e.event.event_type == "KeyRevealed" {
            revealed = e.event.payload["key"].as_str().map(str::to_string);
        }
    }
    let key = revealed.expect("reveal is in the feed");
    let body_part = &key[10..];
    for e in snap
        .recent
        .iter()
        .take_while(|e| e.event.event_type != "KeyRevealed")
    {
        assert!(!serde_json::to_string(&e.event).unwrap().contains(body_part));
    }

    let (code, body) = get(&app, &format!("/api/reports/{epoch}")).await;
    assert_eq!(code, StatusCode::OK);
    let r: jlbrk_report::Report = serde_json::from_str(&body).unwrap();
    assert!(r.verify());
    let (code, html) = get(&app, &format!("/reports/{epoch}")).await;
    assert_eq!(code, StatusCode::OK);
    assert!(html.contains("DEVNET / DRESS REHEARSAL"));
    let (_, index) = get(&app, "/api/reports").await;
    assert_eq!(serde_json::from_str::<Vec<Value>>(&index).unwrap().len(), 1);
    let (code, _) = get(&app, "/api/reports/epo_missing").await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    // No page may be framed (wallet prompts must not be click-jacked).
    for uri in [
        "/api/health",
        "/",
        &format!("/reports/{epoch}"),
        "/stadium-full",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let h = resp.headers();
        assert_eq!(h["x-frame-options"], "DENY", "{uri}");
        assert_eq!(
            h["content-security-policy"], "frame-ancestors 'none'",
            "{uri}"
        );
    }

    // Betting is off here (no market): nothing is offered for a wallet to sign.
    let w = "11111111111111111111111111111112";
    let (code, body) = get(&app, &format!("/api/compliance/message/{w}")).await;
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("\"betting_off\""), "{body}");
    let resp = app
        .clone()
        .oneshot(
            Request::post("/api/bets/build")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"wallet":"{w}","side":"attacker"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}
