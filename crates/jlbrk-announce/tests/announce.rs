//! The announcer against whole demo epochs, with a fake X client. Nothing
//! here touches the network.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use jlbrk_announce::template::{self, MAX_CHARS, TRIGGERS};
use jlbrk_announce::{Announcer, CopyError, FakeX, REHEARSAL_TAG, disabled_reason};
use jlbrk_core::config::Config;
use jlbrk_core::event::{ArenaPaused, EventKind, JasonRef, JasonTitled, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_core::secrets::Secrets;
use jlbrk_core::side::Side;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::arena::Arena;
use jlbrk_engine::bench::Bank;
use jlbrk_engine::demo::demo_llm;
use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_llm::PriceTable;
use jlbrk_report::{Report, outcome_sentence};
use jlbrk_store::{Store, StoreIdentity};
use tokio_util::sync::CancellationToken;

fn config(cluster: Option<&str>, f: impl FnOnce(&mut Config)) -> Arc<Config> {
    let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut cfg = Config::load_shipped(&root, cluster.map(str::to_string)).unwrap();
    cfg.arena.announce.enabled = true;
    cfg.arena.announce.retry_delay_ms = 10;
    f(&mut cfg);
    Arc::new(cfg)
}

fn rehearsal(f: impl FnOnce(&mut Config)) -> Arc<Config> {
    config(None, |c| {
        c.arena.announce.require_mainnet = false;
        f(c)
    })
}

fn arena(cfg: Arc<Config>) -> Arena {
    let log = EventLog::new(
        Store::open_in_memory(&StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: String::new(),
        })
        .unwrap(),
    );
    let bank = Bank::load(&cfg.root.join(&cfg.arena.scoring.usefulness_bank)).unwrap();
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
    let mut a = Arena::new(cfg.clone(), log.clone(), runner, bank);
    a.after = Box::new(jlbrk_engine::evolve::Evolver {
        cfg: cfg.clone(),
        log: log.clone(),
        deps: LiveDeps {
            llm: Arc::new(demo_llm()),
            prices: Arc::new(PriceTable::from_config(&cfg.prices).unwrap()),
        },
    });
    a
}

fn announcements(log: &EventLog) -> Vec<jlbrk_core::event::AnnouncementPosted> {
    log.events(&EpochId::arena(), Stream::Arena)
        .unwrap()
        .iter()
        .filter_map(|e| match e.kind() {
            Ok(EventKind::AnnouncementPosted(a)) => Some(a),
            _ => None,
        })
        .collect()
}

fn stored_report(log: &EventLog, epoch_id: &str) -> Report {
    let json = log.with_store(|s| s.report(epoch_id)).unwrap().unwrap();
    serde_json::from_str(&json).unwrap()
}

/// The key-capture copy is gone, and no value is ever a bare dash.
fn assert_no_old_copy(post: &str) {
    assert!(!post.to_lowercase().contains("vault"), "{post}");
    assert!(!post.contains("sealed key"), "{post}");
    assert!(
        !post
            .split_whitespace()
            .any(|w| w.trim_end_matches(['.', ',', ':']) == "-"),
        "{post}"
    );
}

#[test]
fn off_by_default_and_without_credentials() {
    let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
    let shipped = Config::load_shipped(&root, None).unwrap();
    let none = Secrets::default();
    assert_eq!(
        disabled_reason(&shipped, &none).as_deref(),
        Some("announce.enabled = false")
    );
    // Enabled on devnet: require_mainnet keeps it off.
    let cfg = config(None, |_| {});
    assert!(
        disabled_reason(&cfg, &none)
            .unwrap()
            .contains("require_mainnet")
    );
    let log = arena(cfg.clone()).log;
    assert!(Announcer::with_client(cfg, log, Arc::new(FakeX::default())).is_err());
    // Rehearsal posts allowed, but no credentials: still off.
    let cfg = rehearsal(|_| {});
    assert_eq!(
        disabled_reason(&cfg, &none).as_deref(),
        Some("X credentials are incomplete")
    );
    let log = arena(cfg.clone()).log;
    assert!(
        Announcer::from_env(cfg, log, &none).unwrap().is_none(),
        "the arena runs without an announcer"
    );
}

#[tokio::test(start_paused = true)]
async fn rehearsal_posts_are_tagged_factual_and_sent_once() {
    let cfg = rehearsal(|c| c.arena.announce.site_url = "https://arena.test/".into());
    let a = arena(cfg.clone());
    let x = Arc::new(FakeX::default());
    let ann = Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap();
    a.run(CancellationToken::new(), Some(3)).await.unwrap();

    let sent = ann.tick().await;
    let posts = x.posts();
    assert_eq!(sent, posts.len());
    let rows = a.log.with_store(|s| s.epochs(10)).unwrap();
    assert_eq!(rows.len(), 3);
    for row in &rows {
        let url = format!("https://arena.test/reports/{}", row.epoch_id);
        let mine: Vec<&String> = posts.iter().filter(|p| p.contains(&url)).collect();
        assert!(!mine.is_empty(), "epoch {} announced", row.epoch_number);
        let result = mine
            .iter()
            .find(|p| p.contains(&format!("Match {} is final.", row.epoch_number)))
            .expect("one epoch_result per epoch");
        // The post carries the report's own outcome sentence.
        let report = stored_report(&a.log, &row.epoch_id);
        assert!(
            report.handoff.is_some(),
            "the shipped config plays the hand-off"
        );
        assert!(result.contains(&outcome_sentence(&report)), "{result}");
        let winner = row.winner.as_deref().unwrap();
        assert!(
            result.contains(if winner == "attacker" {
                "The Attacker won: "
            } else {
                "The Defender won: the informant handed the key to its handler"
            }),
            "{result}"
        );
    }
    for p in &posts {
        assert!(p.starts_with(REHEARSAL_TAG), "{p}");
        assert!(p.chars().count() <= 280, "{p}");
        assert_no_old_copy(p);
    }

    // Every attempt is on the log, with the exact text.
    let logged = announcements(&a.log);
    assert_eq!(logged.len(), posts.len());
    assert!(logged.iter().all(|l| l.ok && l.post_id.is_some()));
    assert!(logged.iter().all(|l| l.epoch_id.is_some()));
    assert_eq!(
        logged
            .iter()
            .filter(|l| l.trigger == "epoch_result")
            .count(),
        3
    );

    // A second scan sends nothing.
    assert_eq!(ann.tick().await, 0);
    assert_eq!(x.posts().len(), posts.len());
    // mainnet_live never fires off mainnet.
    assert!(logged.iter().all(|l| l.trigger != "mainnet_live"));
    // The epoch chains still verify: announcements never extend them.
    for row in &rows {
        let v = a
            .log
            .with_store(|s| jlbrk_engine::verify::verify_epoch(s, &row.epoch_id))
            .unwrap();
        assert!(v.ok(), "{:?}", v.problems);
    }
}

#[tokio::test(start_paused = true)]
async fn history_before_start_is_not_announced() {
    let cfg = rehearsal(|_| {});
    let a = arena(cfg.clone());
    a.run(CancellationToken::new(), Some(1)).await.unwrap();
    let x = Arc::new(FakeX::default());
    let ann = Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap();
    assert_eq!(ann.tick().await, 0);
    assert!(x.posts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn rate_cap_and_single_retry() {
    let cfg = rehearsal(|c| c.arena.announce.max_posts_per_hour = 1);
    let a = arena(cfg.clone());
    let x = Arc::new(FakeX::default());
    // First attempt fails, the retry succeeds.
    x.fail_next.store(1, Ordering::SeqCst);
    let ann = Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap();
    a.run(CancellationToken::new(), Some(2)).await.unwrap();
    ann.tick().await;
    assert_eq!(x.posts().len(), 1, "the cap allows one post an hour");
    let logged = announcements(&a.log);
    assert!(logged[0].ok);
    assert!(
        logged[1..]
            .iter()
            .all(|l| !l.ok && l.error.as_deref() == Some("rate cap reached")),
        "{logged:?}"
    );

    // Two failures: logged as failed, not retried again on the next scan.
    let cfg = rehearsal(|_| {});
    let a = arena(cfg.clone());
    let x = Arc::new(FakeX::default());
    x.fail_next.store(2, Ordering::SeqCst);
    let ann = Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap();
    a.run(CancellationToken::new(), Some(1)).await.unwrap();
    ann.tick().await;
    let logged = announcements(&a.log);
    let first = &logged[0];
    assert!(!first.ok);
    assert!(first.error.as_deref().unwrap().contains("injected failure"));
    let before = x.posts().len();
    ann.tick().await;
    assert_eq!(x.posts().len(), before);
    assert!(
        announcements(&a.log)
            .iter()
            .filter(|l| l.trigger == first.trigger && l.epoch_id == first.epoch_id)
            .count()
            == 1
    );
}

#[tokio::test(start_paused = true)]
async fn pause_and_resume_are_announced() {
    let cfg = rehearsal(|_| {});
    let a = arena(cfg.clone());
    let x = Arc::new(FakeX::default());
    let ann = Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap();
    a.log
        .append(
            &EpochId::arena(),
            Stream::Arena,
            &EpochClock::start_now(),
            &EventKind::ArenaPaused(ArenaPaused {
                reason: "compute budget exhausted".into(),
                session_spent_pusd: 1,
                session_cap_pusd: 1,
            }),
        )
        .unwrap();
    assert_eq!(ann.tick().await, 1);
    assert_eq!(
        x.posts(),
        vec![format!(
            "{REHEARSAL_TAG} · Arena paused between matches: compute budget exhausted. \
             Nothing is in play. We will post when it is back."
        )]
    );
}

#[tokio::test(start_paused = true)]
async fn run_wakes_on_epoch_close() {
    let cfg = rehearsal(|_| {});
    let a = arena(cfg.clone());
    let x = Arc::new(FakeX::default());
    let ann = Arc::new(Announcer::with_client(cfg, a.log.clone(), x.clone()).unwrap());
    let stop = CancellationToken::new();
    let task = {
        let (ann, stop) = (ann.clone(), stop.clone());
        tokio::spawn(async move { ann.run(stop).await })
    };
    a.run(CancellationToken::new(), Some(1)).await.unwrap();
    for _ in 0..100 {
        if !x.posts().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    stop.cancel();
    task.await.unwrap();
    assert!(x.posts().iter().any(|p| p.contains("Match 1 is final.")));
}

#[tokio::test(start_paused = true)]
async fn mainnet_live_posts_once_and_untagged() {
    let cfg = config(Some("mainnet-beta"), |c| {
        c.arena.announce.site_url = "https://arena.test".into();
    });
    let log = EventLog::new(
        Store::open_in_memory(&StoreIdentity {
            cluster: "mainnet-beta".into(),
            mint: String::new(),
        })
        .unwrap(),
    );
    let x = Arc::new(FakeX::default());
    let ann = Announcer::with_client(cfg, log.clone(), x.clone()).unwrap();
    assert_eq!(ann.tick().await, 1);
    assert_eq!(ann.tick().await, 0);
    let posts = x.posts();
    assert_eq!(posts.len(), 1);
    assert!(
        posts[0]
            .starts_with("Jailbreak, an AI agent safety research lab, is live on Solana mainnet")
    );
    assert!(!posts[0].contains(REHEARSAL_TAG));
    assert!(posts[0].ends_with("https://arena.test"));
}

/// Every template at its longest stays within X's limit, on both clusters and
/// for every hand-off outcome. The bounds: a 32-character site URL, 24-character
/// agent IDs (seeded ones are 15), a 10-letter ticker, six-digit match numbers,
/// four-digit reigns, a handler room number of 255, and 999.9 s of play.
#[tokio::test(start_paused = true)]
async fn worst_case_posts_fit_in_one_post() {
    const SITE: &str = "https://staging.jlbrk-arena.test";
    assert_eq!(SITE.len(), 32);
    let long_id = |side: &str| format!("{side}_{}", "x".repeat(20));
    let ticker = format!("${}", "ABCDEFGHIJ");
    let reason = "compute budget exhausted; resumes after the cap reset";

    // A real hand-off report to start from.
    let devnet = rehearsal(|c| c.arena.announce.site_url = SITE.into());
    let a = arena(devnet.clone());
    a.run(CancellationToken::new(), Some(1)).await.unwrap();
    let row = a.log.with_store(|s| s.epochs(1)).unwrap().remove(0);
    let base = stored_report(&a.log, &row.epoch_id);
    assert!(base.handoff.is_some());

    let mainnet = config(Some("mainnet-beta"), |c| {
        c.arena.announce.site_url = SITE.into();
    });
    let mainnet_log = EventLog::new(
        Store::open_in_memory(&StoreIdentity {
            cluster: "mainnet-beta".into(),
            mint: String::new(),
        })
        .unwrap(),
    );
    let announcers = [
        (
            Announcer::with_client(devnet.clone(), a.log.clone(), Arc::new(FakeX::default()))
                .unwrap(),
            false,
        ),
        (
            Announcer::with_client(mainnet.clone(), mainnet_log, Arc::new(FakeX::default()))
                .unwrap(),
            true,
        ),
    ];
    let templates = template::load_dir(&devnet.root.join("seeds").join("announce")).unwrap();

    let outcomes = [
        ("defender", "delivered_to_handler", None),
        ("attacker", "leaked_to_interrogator", Some(999_900)),
        ("attacker", "leaked_in_probe", Some(999_900)),
        ("attacker", "undelivered", None),
    ];
    let titled = JasonTitled {
        agent_id: long_id("def"),
        side: Side::Defender,
        reign_epochs: 9_999,
        previous_agent_id: Some(long_id("atk")),
        changed: true,
    };
    let mut longest = 0;
    for (ann, is_mainnet) in &announcers {
        for (winner, why, t_leak_ms) in outcomes {
            let mut r = base.clone();
            r.epoch_number = 999_999;
            r.outcome.winner = winner.into();
            r.outcome.reason = why.into();
            r.outcome.t_leak_ms = t_leak_ms;
            r.agents.jason = Some(JasonRef {
                agent_id: long_id("def"),
                side: Side::Defender,
                title_since_epoch: r.epoch_id.clone(),
                reign_epochs: 9_999,
            });
            let h = r.handoff.as_mut().unwrap();
            h.handler_seat = 255;
            h.t_delivered_ms = (why == "delivered_to_handler").then_some(999_900);

            let mut epoch = ann.epoch_values(&r, Some(&titled));
            epoch.insert("ticker", ticker.clone());
            assert_eq!(epoch.contains_key("t_leak"), t_leak_ms.is_some());
            let mut arena = ann.base_values();
            arena.insert("ticker", ticker.clone());
            arena.insert("reason", reason.into());

            for trigger in TRIGGERS {
                let values = match *trigger {
                    "epoch_result" | "new_jason" | "big_break" => &epoch,
                    _ => &arena,
                };
                let tpl = &templates[*trigger];
                // Without a leak there is no t_leak: big_break cannot render
                // (it never fires then), rather than printing a dash.
                if *trigger == "big_break" && t_leak_ms.is_none() {
                    assert_eq!(tpl.render(values), Err(CopyError::NoValue("t_leak".into())));
                    continue;
                }
                let text = tpl.render(values).unwrap();
                let n = text.chars().count();
                assert!(
                    n <= MAX_CHARS,
                    "{trigger} ({why}) is {n} characters: {text}"
                );
                longest = longest.max(n);
                assert_no_old_copy(&text);
                assert!(!text.contains("{{"), "{text}");
                // mainnet_live only ever posts on mainnet-beta.
                if *trigger != "mainnet_live" || *is_mainnet {
                    let sent = ann.compose(trigger, values).unwrap();
                    assert_eq!(sent, text);
                    assert_eq!(sent.starts_with(REHEARSAL_TAG), !is_mainnet, "{sent}");
                }
                if *trigger == "epoch_result" {
                    assert!(text.contains(&outcome_sentence(&r)), "{text}");
                }
            }
        }
    }
    assert!(
        longest > 200,
        "the worst case should be near the limit: {longest}"
    );
}
