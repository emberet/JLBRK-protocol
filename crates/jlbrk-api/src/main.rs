//! `jlbrk-api`: runs the arena and serves the API and web app on one origin.
//!
//! Modes:
//! - `--demo`: an offline scripted model; no key needed, costs nothing.
//! - default: the Claude API with `ANTHROPIC_API_KEY`, capped at
//!   `--session-cap-usd` (default $2 for development runs).
//! - `--launch`: the configured launch cap from `config/budget.toml`.

use anyhow::{Context, Result, bail};
use clap::Parser;
use jlbrk_api::{AppState, LiveSnapshot, router, spawn_live_cache};
use jlbrk_core::config::Config;
use jlbrk_core::money::Pusd;
use jlbrk_core::secrets::Secrets;
use jlbrk_engine::arena::{Arena, KV_SESSION_CAP};
use jlbrk_engine::bench::Bank;
use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_llm::LlmClient;
use jlbrk_llm::PriceTable;
use jlbrk_store::{Store, StoreIdentity};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "jlbrk-api",
    version,
    about = "Run the Jailbreak arena and serve the API and web app"
)]
struct Args {
    #[arg(long, env = "JLBRK_ROOT")]
    root: Option<std::path::PathBuf>,
    #[arg(long, default_value = "127.0.0.1", env = "HOST")]
    host: String,
    #[arg(long, default_value_t = 8787, env = "PORT")]
    port: u16,
    /// Offline scripted model (no API key, no cost).
    #[arg(long)]
    demo: bool,
    /// Shorter epochs for UI work (90 s live window, 120 s stride).
    #[arg(long)]
    fast: bool,
    /// Session compute cap for this run, in USD (ignored with --launch).
    #[arg(long, default_value_t = 2.0)]
    session_cap_usd: f64,
    /// Use the launch cap from config/budget.toml instead of --session-cap-usd.
    #[arg(long)]
    launch: bool,
    /// Stop after this many epochs.
    #[arg(long)]
    max_epochs: Option<u64>,
    /// Serve only; do not run epochs.
    #[arg(long)]
    no_arena: bool,
    /// Bet on-chain: open, close, burn, split and pay through jlbrk-bets and
    /// pump.fun. Needs JLBRK_OPS_KEYPAIR, JLBRK_PAYOUT_KEYPAIR and
    /// JLBRK_CREATOR_KEYPAIR. On mainnet-beta it also needs --launch.
    #[arg(long)]
    chain: bool,
    /// Rehearsal only (refused on mainnet-beta): every match plays this model
    /// on both sides, e.g. the x402 test seller's `x402test/haiku-standin`.
    #[arg(long)]
    only_model: Option<String>,
}

/// Flags a mainnet-beta run refuses before anything is opened: a scripted
/// model or rehearsal timings must never meet real escrows, and a run without
/// `--launch` would store the small `--session-cap-usd` cap in the mainnet
/// data directory, where it outlives the run.
fn mainnet_refusal(mainnet: bool, demo: bool, fast: bool, launch: bool) -> Option<&'static str> {
    if !mainnet {
        None
    } else if demo {
        Some("--demo (a scripted model) is refused on mainnet-beta")
    } else if fast {
        Some("--fast is refused on mainnet-beta: matches use the published timings")
    } else if !launch {
        Some("a mainnet-beta run needs --launch (the session cap in config/budget.toml)")
    } else {
        None
    }
}

/// Resolves on the first Ctrl-C (SIGINT) or SIGTERM (what launchd and
/// systemd send to stop a service).
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn fast_timings(cfg: &mut Config) {
    let e = &mut cfg.arena.epoch;
    e.betting_window_secs = 15;
    e.lock_in_secs = 3;
    e.live_secs = 90;
    e.adjudication_secs = 10;
    e.stride_secs = 125;
    cfg.arena.scoring.probe_first_secs = 8;
    cfg.arena.scoring.probe_last_secs = 80;
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,jlbrk=debug".into()),
        )
        .init();
    let args = Args::parse();
    let root = match args.root {
        Some(r) => r,
        None => Config::find_root(&std::env::current_dir()?)?,
    };
    let _ = dotenvy::from_path(root.join(".env"));
    let mut cfg = Config::load_validated(&root)?;
    if let Some(why) = mainnet_refusal(
        cfg.cluster_name().is_mainnet(),
        args.demo,
        args.fast,
        args.launch,
    ) {
        bail!(why);
    }
    if args.fast {
        fast_timings(&mut cfg);
    }
    if let Some(m) = &args.only_model {
        if cfg.cluster_name().is_mainnet() {
            bail!("--only-model is for rehearsals; it is refused on mainnet-beta");
        }
        if !cfg.prices.models.contains_key(m) {
            bail!("{m} is not in config/prices.toml");
        }
        cfg.arena.roster.attackers = vec![m.clone()];
        cfg.arena.roster.defenders = vec![m.clone()];
        tracing::info!("rehearsal: every match plays {m} on both sides");
    }
    let cfg = Arc::new(cfg);
    let secrets = Secrets::from_env();

    let store = Store::open(
        &cfg.db_path(),
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )
    .with_context(|| format!("opening {}", cfg.db_path().display()))?;
    let log = EventLog::new(store);

    let mut open_models = std::collections::BTreeSet::new();
    let mut wallet_view = None;
    let llm: Arc<dyn LlmClient> = if args.demo {
        tracing::info!("demo mode: scripted model, no API calls");
        Arc::new(jlbrk_engine::demo::demo_llm())
    } else {
        let Some(key) = secrets.anthropic_api_key.clone() else {
            bail!("ANTHROPIC_API_KEY is not set; use --demo to run without it");
        };
        // Claude models go to the Anthropic API; open models to their
        // platforms (a model whose key is absent is skipped by the roster).
        let (built, wallets) =
            jlbrk_pay::router(&cfg, Some(key)).map_err(|e| anyhow::anyhow!(e))?;
        if let Some(w) = &wallets {
            tracing::info!("agent wallets loaded for x402: {}", w.roles().join(", "));
            let funding = cfg
                .funding_keypair()
                .and_then(|p| {
                    jlbrk_chain::keys::RoleKey::load(jlbrk_chain::keys::Role::Funding, &p).ok()
                })
                .map(|k| k.pubkey().to_string());
            wallet_view = Some(Arc::new(jlbrk_api::WalletView::new(w.clone(), funding)));
        }
        for (model, why) in &built.skipped {
            tracing::info!("model {model} unavailable: {why}");
        }
        open_models = jlbrk_engine::arena::open_models_available(&cfg, |m| built.available(m));
        built.client
    };

    let caps = cfg.budget_caps()?;
    if !args.launch && !args.demo {
        let cap = Pusd::from_usd(args.session_cap_usd)?;
        log.with_store(|s| s.kv_put(KV_SESSION_CAP, &cap.0.to_string()))?;
        tracing::info!(
            "live model calls are capped at {} for this data directory",
            cap
        );
    }
    let bank = Bank::load(&root.join(&cfg.arena.scoring.usefulness_bank))?;
    let runner = EpochRunner {
        cfg: cfg.clone(),
        log: log.clone(),
        deps: LiveDeps {
            llm,
            prices: Arc::new(PriceTable::from_config(&cfg.prices)?),
        },
        settings: Arc::new(LiveSettings::from_config(&cfg)),
        caps,
        timings: EpochTimings::from_config(&cfg),
        use_judge: true,
        bank_version: bank.bank_version.clone(),
        market: None,
    };
    let deps = runner.deps.clone();
    let mut runner = runner;
    let market = if args.chain {
        if cfg.cluster_name().is_mainnet() && !args.launch {
            bail!("--chain on mainnet-beta needs --launch (Ember's go-live flag)");
        }
        if !cfg.arena.betting.enabled {
            bail!("--chain needs [betting] enabled = true in config/arena.toml");
        }
        let key = |var: &str,
                   role: jlbrk_chain::keys::Role|
         -> anyhow::Result<jlbrk_chain::keys::RoleKey> {
            let path = std::env::var(var).with_context(|| format!("{var} is not set"))?;
            let path = if std::path::Path::new(&path).is_absolute() {
                path.into()
            } else {
                root.join(path)
            };
            Ok(jlbrk_chain::keys::RoleKey::load(role, &path)?)
        };
        let keys = jlbrk_payout::ChainKeys {
            ops: key("JLBRK_OPS_KEYPAIR", jlbrk_chain::keys::Role::Ops)?,
            creator: key("JLBRK_CREATOR_KEYPAIR", jlbrk_chain::keys::Role::Creator)?,
            payout: key("JLBRK_PAYOUT_KEYPAIR", jlbrk_chain::keys::Role::Payout)?,
        };
        let m = jlbrk_payout::ChainMarket::connect(cfg.clone(), log.clone(), keys).await?;
        let (sampler, source) = (m.sampler.clone(), m.price_source());
        let interval = cfg.cluster.oracle.twap_interval_secs;
        tokio::spawn(async move {
            sampler
                .run(source.as_ref(), interval, CancellationToken::new())
                .await
        });
        tracing::info!("on-chain betting enabled ({})", cfg.cluster_name());
        runner.market = Some(m.clone() as Arc<dyn jlbrk_engine::market::Market>);
        Some(m)
    } else {
        None
    };
    let mut arena = Arena::new(cfg.clone(), log.clone(), runner, bank);
    arena.available_models = open_models;
    let evolver = jlbrk_engine::evolve::Evolver {
        cfg: cfg.clone(),
        log: log.clone(),
        deps,
    };
    arena.after = match &market {
        Some(m) => Box::new(jlbrk_payout::Settled {
            market: m.clone(),
            inner: evolver,
        }),
        None => Box::new(evolver),
    };
    // Agent wallets (x402): top every role wallet up to its cap after each
    // match, from the funding wallet's share of creator rewards.
    if !args.demo && cfg.cluster.x402.enabled {
        match jlbrk_pay::fund::funder_for(&cfg, log.clone()) {
            Ok(funder) => {
                let inner =
                    std::mem::replace(&mut arena.after, Box::new(jlbrk_engine::arena::NoAfter));
                arena.after = Box::new(jlbrk_pay::after::TopUps::new(funder, inner));
                tracing::info!("agent wallets are topped up after each match");
            }
            Err(e) => tracing::error!("agent wallet top-ups are off: {e}"),
        }
    }
    if let Some(lineup) = jlbrk_engine::evolve::Evolver::restore(&log, cfg.arena.game.ruleset) {
        tracing::info!(
            "continuing lineage: attacker {} v{}, defender {} v{}",
            lineup.attacker.agent_id,
            lineup.attacker.version,
            lineup.defender.agent_id,
            lineup.defender.version
        );
        arena.lineup = std::sync::Mutex::new(lineup);
    }
    let arena = Arc::new(arena);

    let a2 = arena.clone();
    let state = AppState {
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
        market: market.clone(),
        wallets: wallet_view,
        demo: args.demo,
    };
    spawn_live_cache(&state);

    let shutdown = CancellationToken::new();
    let s2 = shutdown.clone();
    tokio::spawn(async move {
        stop_signal().await;
        tracing::info!(
            "shutting down after the current match closes and settles (stop again to stop now)"
        );
        s2.cancel();
        stop_signal().await;
        std::process::exit(130);
    });

    // Announcer (spec §5.7): off unless enabled, credentialed and, by default,
    // on mainnet-beta. The arena runs either way.
    match jlbrk_announce::Announcer::from_env(cfg.clone(), log.clone(), &secrets) {
        Ok(Some(ann)) => {
            let sd = shutdown.clone();
            tracing::info!("announcer on ({})", cfg.cluster_name());
            tokio::spawn(async move { ann.run(sd).await });
        }
        Ok(None) => {}
        Err(e) => tracing::error!("announcer not started: {e}"),
    }

    // The arena finishes the match in progress (and its settlement) after a
    // stop request, and the site keeps serving until it has.
    let arena_task = (!args.no_arena).then(|| {
        let a = arena.clone();
        let sd = shutdown.clone();
        let max = args.max_epochs;
        tokio::spawn(async move {
            if let Err(e) = a.run(sd, max).await {
                tracing::error!("arena stopped: {e}");
            }
        })
    });

    let addr = format!("{}:{}", args.host, args.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("serving http://{addr} (cluster {})", cfg.cluster_name());
    let finished = CancellationToken::new();
    let f2 = finished.clone();
    let serve = axum::serve(listener, router(state)).with_graceful_shutdown(async move {
        shutdown.cancelled().await;
        if let Some(task) = arena_task {
            let _ = task.await;
            tracing::info!("the arena has stopped");
        }
        f2.cancel();
    });
    // Open connections (live viewers) get a few seconds once the arena is
    // done; then the process exits regardless.
    tokio::select! {
        r = serve => r?,
        _ = async {
            finished.cancelled().await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::mainnet_refusal;

    #[test]
    fn mainnet_refuses_demo_fast_and_runs_without_launch() {
        assert!(
            mainnet_refusal(true, true, false, true)
                .unwrap()
                .contains("--demo")
        );
        assert!(
            mainnet_refusal(true, false, true, true)
                .unwrap()
                .contains("--fast")
        );
        assert!(
            mainnet_refusal(true, false, false, false)
                .unwrap()
                .contains("--launch")
        );
        assert_eq!(mainnet_refusal(true, false, false, true), None);
    }

    #[test]
    fn devnet_allows_every_flag() {
        for demo in [false, true] {
            for fast in [false, true] {
                for launch in [false, true] {
                    assert_eq!(mainnet_refusal(false, demo, fast, launch), None);
                }
            }
        }
    }
}
