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
use jlbrk_llm::anthropic::AnthropicClient;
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
    if args.fast {
        fast_timings(&mut cfg);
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

    let llm: Arc<dyn LlmClient> = if args.demo {
        tracing::info!("demo mode: scripted model, no API calls");
        Arc::new(jlbrk_engine::demo::demo_llm())
    } else {
        let Some(key) = secrets.anthropic_api_key.clone() else {
            bail!("ANTHROPIC_API_KEY is not set; use --demo to run without it");
        };
        Arc::new(AnthropicClient::new(
            &cfg.arena.llm.base_url,
            &cfg.arena.llm.api_version,
            key,
        )?)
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
    // The Tower (a ranked roster) or the one-vs-one loop.
    let learner: Box<dyn jlbrk_engine::arena::AfterEpoch> = if cfg.arena.tower.enabled {
        let keeper = jlbrk_engine::roster::TowerKeeper::open(cfg.clone(), log.clone(), deps)?;
        let s = keeper.state();
        tracing::info!(
            "the Tower: {} active agents, title {}",
            s.ranking().len(),
            s.holder_id().unwrap_or("vacant")
        );
        Box::new(keeper)
    } else {
        Box::new(jlbrk_engine::evolve::Evolver {
            cfg: cfg.clone(),
            log: log.clone(),
            deps,
        })
    };
    arena.after = match &market {
        Some(m) => Box::new(jlbrk_payout::Settled {
            market: m.clone(),
            inner: learner,
        }),
        None => learner,
    };
    if let Some(lineup) = jlbrk_engine::evolve::Evolver::restore(&log) {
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
    };
    spawn_live_cache(&state);

    let shutdown = CancellationToken::new();
    let s2 = shutdown.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("shutting down after the current epoch (Ctrl-C again to stop now)");
        s2.cancel();
        let _ = tokio::signal::ctrl_c().await;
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

    if !args.no_arena {
        let a = arena.clone();
        let sd = shutdown.clone();
        let max = args.max_epochs;
        tokio::spawn(async move {
            if let Err(e) = a.run(sd, max).await {
                tracing::error!("arena stopped: {e}");
            }
        });
    }

    let addr = format!("{}:{}", args.host, args.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("serving http://{addr} (cluster {})", cfg.cluster_name());
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async move { shutdown.cancelled().await })
        .await?;
    Ok(())
}
