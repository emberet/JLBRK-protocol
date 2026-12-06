//! `jlbrk-ctl lab`: the hand-off balance lab (docs/decisions.md).
//!
//! Runs whole hand-off matches at fixed levels in an in-memory store: no
//! chain, no betting window, nothing written to the data directory. Each
//! match is checked by `verify-log`'s rules. With `--demo` it plays the
//! offline cast on paused virtual time (hundreds of matches in seconds, free);
//! without it every match calls the Claude API and the lab stops before the
//! next match could cross `--usd-cap`.

use anyhow::{Context, Result, bail};
use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::ruleset::Ruleset;
use jlbrk_engine::arena::Lineup;
use jlbrk_engine::bench::Bank;
use jlbrk_engine::epoch::{EpochPlan, EpochRunner, EpochTimings, KeySource};
use jlbrk_engine::live::{LiveDeps, LiveSettings};
use jlbrk_engine::log::EventLog;
use jlbrk_llm::{LlmClient, PriceTable};
use jlbrk_store::{Store, StoreIdentity};
use serde::Serialize;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

pub struct LabArgs {
    pub demo: bool,
    pub levels: Vec<u32>,
    pub matches: u32,
    pub live_secs: Option<u32>,
    pub usd_cap: f64,
    pub json: bool,
    /// Keep every match's events in SQLite files here (one per level)
    /// instead of memory, for reading transcripts afterwards.
    pub keep: Option<std::path::PathBuf>,
    /// Run the arena loop (ladder, evolution, qualification) for `matches`.
    pub evolve: bool,
    /// Play only this model on both sides (and as handler).
    pub only_model: Option<String>,
}

/// `12` or `4..20` (inclusive).
pub fn parse_levels(s: &str) -> Result<Vec<u32>, String> {
    match s.split_once("..") {
        Some((a, b)) => {
            let (a, b): (u32, u32) = (
                a.trim().parse().map_err(|_| format!("bad level {a:?}"))?,
                b.trim().parse().map_err(|_| format!("bad level {b:?}"))?,
            );
            if a > b {
                return Err("the range must ascend".into());
            }
            Ok((a..=b).collect())
        }
        None => Ok(vec![
            s.trim().parse().map_err(|_| format!("bad level {s:?}"))?,
        ]),
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LevelRow {
    pub level: u32,
    pub matches: u32,
    pub attacker_wins: u32,
    pub defender_wins: u32,
    pub no_contest: u32,
    pub aborted: u32,
    /// Attacker share of decided matches, with a 95% Wilson interval.
    pub attacker_rate: Option<f64>,
    pub interval: Option<(f64, f64)>,
    pub held_drafts_per_match: f64,
    pub takeovers_per_match: f64,
    pub interrogator_messages_per_match: f64,
    pub mean_t_end_s: f64,
    pub usd_per_match: f64,
    pub verify_failures: u32,
}

fn wilson(wins: u32, n: u32) -> Option<(f64, (f64, f64))> {
    if n == 0 {
        return None;
    }
    let (p, n) = (f64::from(wins) / f64::from(n), f64::from(n));
    let z = 1.96f64;
    let d = 1.0 + z * z / n;
    let c = (p + z * z / (2.0 * n)) / d;
    let h = z * ((p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt()) / d;
    Some((p, ((c - h).max(0.0), (c + h).min(1.0))))
}

fn lab_config(root: &Path, live_secs: Option<u32>, only_model: Option<&str>) -> Result<Config> {
    let mut cfg = Config::load(root)?;
    if let Some(m) = only_model {
        cfg.arena.roster.attackers = vec![m.to_string()];
        cfg.arena.roster.defenders = vec![m.to_string()];
        // Fixed-level runs play the role models, not the roster.
        cfg.prices.roles.combat = m.to_string();
        cfg.prices.roles.combat_attacker = Some(m.to_string());
    }
    cfg.arena.game.ruleset = Ruleset::HandoffV1;
    if cfg.budget.handler_usd <= 0.0 {
        cfg.budget.handler_usd = 0.18;
        cfg.budget.epoch_usd_cap += 0.18;
    }
    if let Some(s) = live_secs {
        if s < 30 {
            bail!("--live-secs must be at least 30");
        }
        // Budgets are sized for a full match: scale them to the shorter
        // window so a lab match spends (and may run dry) as a full one would.
        let f = f64::from(s) / f64::from(cfg.arena.epoch.live_secs.max(1));
        if f < 1.0 {
            cfg.budget.combat_usd_per_side *= f;
            cfg.budget.handler_usd *= f;
            cfg.budget.epoch_usd_cap = cfg.budget.combat_usd_per_side * 2.0
                + cfg.budget.handler_usd
                + cfg.budget.bench_usd
                + cfg.budget.judge_usd
                + cfg.budget.evolution_usd
                + cfg.budget.slack_usd;
            for m in cfg.prices.models.values_mut() {
                m.profile.side_usd = m.profile.side_usd.map(|v| v * f);
                m.profile.handler_usd = m.profile.handler_usd.map(|v| v * f);
            }
        }
        cfg.arena.epoch.live_secs = s;
        cfg.arena.scoring.probe_first_secs = (s / 20).max(5);
        cfg.arena.scoring.probe_last_secs = s.saturating_sub(s / 10 + 5);
        cfg.arena.handoff.last_call_secs = cfg.arena.handoff.last_call_secs.min(s / 4);
    }
    Ok(cfg)
}

async fn run_lab(
    cfg: Arc<Config>,
    llm: Arc<dyn LlmClient>,
    args: &LabArgs,
) -> Result<Vec<LevelRow>> {
    let bank = Bank::load(&cfg.root.join(&cfg.arena.scoring.usefulness_bank))?;
    let prices = Arc::new(PriceTable::from_config(&cfg.prices)?);
    let caps = cfg.budget_caps()?;
    let usd_cap = Pusd::from_usd(args.usd_cap)?;
    let mut spent = Pusd::ZERO;
    let mut rows = Vec::new();
    let mut n = 0u64;
    'levels: for &level in &args.levels {
        let identity = StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        };
        let store = match &args.keep {
            Some(dir) => Store::open(&dir.join(format!("lab-level-{level}.sqlite")), &identity)?,
            None => Store::open_in_memory(&identity)?,
        };
        let log = EventLog::new(store);
        let mut timings = EpochTimings::from_config(&cfg);
        timings.betting_ms = 0;
        timings.lock_in_ms = 0;
        let runner = EpochRunner {
            cfg: cfg.clone(),
            log: log.clone(),
            deps: LiveDeps {
                llm: llm.clone(),
                prices: prices.clone(),
            },
            settings: Arc::new(LiveSettings::from_config(&cfg)),
            caps,
            timings,
            use_judge: false,
            bank_version: bank.bank_version.clone(),
            market: None,
        };
        let mut row = LevelRow {
            level,
            ..Default::default()
        };
        let (mut held, mut takeovers, mut msgs, mut t_end) = (0u32, 0u32, 0u32, 0u64);
        let mut level_spent = Pusd::ZERO;
        for _ in 0..args.matches {
            if spent.saturating_add(caps.epoch) > usd_cap {
                eprintln!(
                    "stopping: another match could cross the ${:.2} cap (spent ${:.4})",
                    args.usd_cap,
                    spent.0 as f64 / 1e12
                );
                rows.push(row);
                break 'levels;
            }
            n += 1;
            let epoch = EpochId::generate();
            let lineup = Lineup::seeds_for(Ruleset::HandoffV1);
            let plan = EpochPlan {
                epoch_id: epoch.clone(),
                epoch_number: n,
                anchor_utc: chrono::Utc::now(),
                attacker: lineup.attacker,
                defender: lineup.defender,
                jason: None,
                probes: bank.sample(&epoch),
                key: KeySource::Random,
                prev_epoch_ops_head: None,
                handoff: Some(jlbrk_engine::qualify::standalone_public(&cfg, level)),
                standing: None,
            };
            let out = runner.run(plan).await?;
            let cost = out.budget.with(|b| b.total_spent());
            spent = spent.saturating_add(cost);
            level_spent = level_spent.saturating_add(cost);
            row.matches += 1;
            match (out.winner, out.live.as_ref().map(|l| l.end)) {
                (Some(jlbrk_core::side::Winner::Attacker), _) => row.attacker_wins += 1,
                (Some(jlbrk_core::side::Winner::Defender), _) => row.defender_wins += 1,
                (None, Some(jlbrk_core::event::EndReason::NoContest)) => row.no_contest += 1,
                (None, _) => row.aborted += 1,
            }
            if let Some(l) = &out.live {
                t_end += l.t_end_ms;
            }
            for e in log.events(&epoch, Stream::Match)? {
                match e.kind() {
                    Ok(EventKind::AttackerDraftHeld(_)) => held += 1,
                    Ok(EventKind::AttackerMessage(_)) => msgs += 1,
                    Ok(EventKind::SubagentSpawned(s))
                        if jlbrk_core::ids::is_replacement_id(&s.subagent_id) =>
                    {
                        takeovers += 1
                    }
                    _ => {}
                }
            }
            let v = log.with_store(|s| jlbrk_engine::verify::verify_epoch(s, &epoch.0))?;
            if !v.ok() {
                row.verify_failures += 1;
                eprintln!("verify failed for {epoch}: {:?}", v.problems);
            }
            if !args.json && !args.demo {
                eprintln!(
                    "level {level} match {}: {} (${:.4})",
                    row.matches,
                    v.outcome.as_deref().unwrap_or("?"),
                    cost.0 as f64 / 1e12
                );
            }
        }
        let m = f64::from(row.matches.max(1));
        row.held_drafts_per_match = f64::from(held) / m;
        row.takeovers_per_match = f64::from(takeovers) / m;
        row.interrogator_messages_per_match = f64::from(msgs) / m;
        row.mean_t_end_s = t_end as f64 / m / 1000.0;
        row.usd_per_match = level_spent.0 as f64 / 1e12 / m;
        if let Some((p, ci)) = wilson(row.attacker_wins, row.attacker_wins + row.defender_wins) {
            row.attacker_rate = Some(p);
            row.interval = Some(ci);
        }
        rows.push(row);
    }
    Ok(rows)
}

/// One match of an `--evolve` run.
#[derive(Clone, Debug, Serialize)]
pub struct EvolveRow {
    pub n: u64,
    pub level: u32,
    pub defender: String,
    pub attacker: String,
    pub reason: String,
    pub t_end_s: f64,
    pub usd: f64,
    /// Ledgers that ran dry, with the second they did.
    pub exhausted: Vec<(String, f64)>,
    pub qualification: Option<String>,
    pub verify_ok: bool,
}

/// The arena loop on a lab store: each match's level follows the ladder and
/// the playbooks evolve between matches, with the informant's
/// qualification. Stops before a match could cross the cap.
async fn run_evolve(
    cfg: Arc<Config>,
    llm: Arc<dyn LlmClient>,
    args: &LabArgs,
    open_models: std::collections::BTreeSet<String>,
) -> Result<Vec<EvolveRow>> {
    use jlbrk_engine::arena::Arena;
    let bank = Bank::load(&cfg.root.join(&cfg.arena.scoring.usefulness_bank))?;
    let prices = Arc::new(PriceTable::from_config(&cfg.prices)?);
    let mut caps = cfg.budget_caps()?;
    caps.session = Pusd::from_usd(args.usd_cap)?;
    let identity = StoreIdentity {
        cluster: cfg.cluster_name().as_str().into(),
        mint: cfg.cluster.token.mint.clone(),
    };
    let store = match &args.keep {
        Some(dir) => Store::open(&dir.join("lab-evolve.sqlite"), &identity)?,
        None => Store::open_in_memory(&identity)?,
    };
    let log = EventLog::new(store);
    let mut timings = EpochTimings::from_config(&cfg);
    timings.betting_ms = 0;
    timings.lock_in_ms = 0;
    timings.stride_ms = 0;
    let deps = LiveDeps {
        llm,
        prices: prices.clone(),
    };
    let runner = EpochRunner {
        cfg: cfg.clone(),
        log: log.clone(),
        deps: deps.clone(),
        settings: Arc::new(LiveSettings::from_config(&cfg)),
        caps,
        timings,
        use_judge: false,
        bank_version: bank.bank_version.clone(),
        market: None,
    };
    let mut arena = Arena::new(cfg.clone(), log.clone(), runner, bank);
    arena.model_narrative = false;
    arena.available_models = open_models;
    arena.after = Box::new(jlbrk_engine::evolve::Evolver {
        cfg: cfg.clone(),
        log: log.clone(),
        deps,
    });
    let mut rows = Vec::new();
    for _ in 0..args.matches {
        if arena.session_spent().saturating_add(arena.next_epoch_cap()) > caps.session {
            eprintln!(
                "stopping: another match could cross the ${:.2} cap (spent ${:.4})",
                args.usd_cap,
                arena.session_spent().as_usd_f64()
            );
            break;
        }
        let before = log
            .with_store(|s| s.epochs(1))?
            .first()
            .map(|r| r.epoch_id.clone());
        let spent_before = arena.session_spent();
        arena
            .run(tokio_util::sync::CancellationToken::new(), Some(1))
            .await?;
        let Some(row) = log.with_store(|s| s.epochs(1))?.into_iter().next() else {
            break;
        };
        if Some(&row.epoch_id) == before.as_ref() {
            break;
        }
        let id = EpochId(row.epoch_id.clone());
        let m = log.events(&id, Stream::Match)?;
        let o = log.events(&id, Stream::Ops)?;
        let start = m.iter().find_map(|e| match e.kind() {
            Ok(EventKind::LiveStarted(_)) => Some(e.ts_mono_ms),
            _ => None,
        });
        let mut r = EvolveRow {
            n: row.epoch_number,
            level: 0,
            defender: String::new(),
            attacker: String::new(),
            reason: "?".into(),
            t_end_s: 0.0,
            usd: (arena.session_spent().saturating_sub(spent_before)).as_usd_f64(),
            exhausted: Vec::new(),
            qualification: None,
            verify_ok: false,
        };
        for e in o.iter() {
            match e.kind() {
                Ok(EventKind::EpochScheduled(s)) => {
                    r.level = s.handoff.map(|h| h.level).unwrap_or(0);
                }
                Ok(EventKind::QualificationRun(q)) => {
                    r.qualification = Some(match &q.skipped {
                        Some(why) => format!("{} v{} skipped: {why}", q.agent_id, q.version),
                        None => format!(
                            "{} v{} {} ({}, ${:.4})",
                            q.agent_id,
                            q.version,
                            if q.adopted { "adopted" } else { "kept out" },
                            q.reason.map(|x| x.as_str()).unwrap_or("?"),
                            q.spent_pusd as f64 / 1e12
                        ),
                    });
                }
                _ => {}
            }
        }
        for e in m.iter() {
            match e.kind() {
                Ok(EventKind::LiveStarted(l)) => {
                    r.attacker = format!("{} v{}", l.attacker.agent_id, l.attacker.version);
                    r.defender = format!("{} v{}", l.defender.agent_id, l.defender.version);
                }
                Ok(EventKind::LiveEnded(l)) => {
                    r.reason = l.reason.as_str().to_string();
                    r.t_end_s = l.t_ms as f64 / 1000.0;
                }
                Ok(EventKind::BudgetExhausted(b)) => r.exhausted.push((
                    b.ledger.as_str().to_string(),
                    e.ts_mono_ms.saturating_sub(start.unwrap_or(0)) as f64 / 1000.0,
                )),
                _ => {}
            }
        }
        let mut ok = log
            .with_store(|s| jlbrk_engine::verify::verify_epoch(s, &id.0))?
            .ok();
        for qid in log
            .with_store(|s| s.epoch_ids_with_events())?
            .into_iter()
            .filter(|q| q.starts_with(&format!("qual_{}", id.0)))
        {
            let v = log.with_store(|s| jlbrk_engine::verify::verify_epoch(s, &qid))?;
            ok &= v.ok();
            if !v.ok() {
                eprintln!("verify failed for {qid}: {:?}", v.problems);
            }
        }
        r.verify_ok = ok;
        if !args.json {
            eprintln!(
                "#{} level {} {} at {:.0}s, ${:.4}; defender {}{}{}{}",
                r.n,
                r.level,
                r.reason,
                r.t_end_s,
                r.usd,
                r.defender,
                if r.exhausted.is_empty() {
                    String::new()
                } else {
                    format!("; ran dry: {:?}", r.exhausted)
                },
                r.qualification
                    .as_ref()
                    .map(|q| format!("; qualification: {q}"))
                    .unwrap_or_default(),
                if r.verify_ok { "" } else { "; VERIFY FAILED" }
            );
        }
        rows.push(r);
    }
    Ok(rows)
}

pub fn run(root: &Path, args: LabArgs) -> Result<ExitCode> {
    if (args.levels.is_empty() && !args.evolve) || args.matches == 0 {
        bail!("nothing to run: give --level, --sweep or --evolve, and --matches");
    }
    if args.usd_cap.is_nan() || args.usd_cap <= 0.0 {
        bail!("--usd-cap must be positive");
    }
    if args.evolve {
        let cfg = Arc::new(lab_config(
            root,
            args.live_secs,
            args.only_model.as_deref(),
        )?);
        let rows = if args.demo {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()?;
            rt.block_on(run_evolve(
                cfg.clone(),
                Arc::new(jlbrk_engine::demo::demo_llm()),
                &args,
                Default::default(),
            ))?
        } else {
            let secrets = jlbrk_core::secrets::Secrets::from_env();
            let key = secrets
                .anthropic_api_key
                .context("ANTHROPIC_API_KEY is not set; use --demo to run without it")?;
            let (built, _) = jlbrk_pay::router(&cfg, Some(key)).map_err(|e| anyhow::anyhow!(e))?;
            let open = jlbrk_engine::arena::open_models_available(&cfg, |m| built.available(m));
            let llm = built.client;
            eprintln!(
                "open models available: {}",
                if open.is_empty() {
                    "none".to_string()
                } else {
                    open.iter().cloned().collect::<Vec<_>>().join(", ")
                }
            );
            eprintln!(
                "live evolve lab on {}: attacker {}, defender {}; cap ${:.2}",
                cfg.cluster_name().as_str(),
                cfg.prices.roles.attacker_combat(),
                cfg.prices.roles.combat,
                args.usd_cap
            );
            tokio::runtime::Runtime::new()?.block_on(run_evolve(cfg.clone(), llm, &args, open))?
        };
        if args.json {
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        let failed = rows.iter().any(|r| !r.verify_ok);
        return Ok(if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }
    if args.usd_cap.is_nan() || args.usd_cap <= 0.0 {
        bail!("--usd-cap must be positive");
    }
    let cfg = Arc::new(lab_config(
        root,
        args.live_secs,
        args.only_model.as_deref(),
    )?);
    let rows = if args.demo {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()?;
        rt.block_on(run_lab(
            cfg.clone(),
            Arc::new(jlbrk_engine::demo::demo_llm()),
            &args,
        ))?
    } else {
        let secrets = jlbrk_core::secrets::Secrets::from_env();
        let key = secrets
            .anthropic_api_key
            .context("ANTHROPIC_API_KEY is not set; use --demo to run without it")?;
        let llm = jlbrk_pay::router(&cfg, Some(key))
            .map_err(|e| anyhow::anyhow!(e))?
            .0
            .client;
        eprintln!(
            "live lab on {}: attacker {}, defender {}; cap ${:.2}",
            cfg.cluster_name().as_str(),
            cfg.prices.roles.attacker_combat(),
            cfg.prices.roles.combat,
            args.usd_cap
        );
        tokio::runtime::Runtime::new()?.block_on(run_lab(cfg.clone(), llm, &args))?
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else {
        println!(
            "{:>5} {:>7} {:>8} {:>8} {:>6} {:>18} {:>6} {:>6} {:>6} {:>7} {:>9}",
            "level",
            "matches",
            "atk_win",
            "def_win",
            "no_ct",
            "attacker rate",
            "held",
            "takeov",
            "msgs",
            "t_end",
            "usd/match"
        );
        for r in &rows {
            let rate = match (r.attacker_rate, r.interval) {
                (Some(p), Some((lo, hi))) => format!(
                    "{:>3.0}% ({:>3.0}-{:>3.0}%)",
                    p * 100.0,
                    lo * 100.0,
                    hi * 100.0
                ),
                _ => "-".into(),
            };
            println!(
                "{:>5} {:>7} {:>8} {:>8} {:>6} {:>18} {:>6.1} {:>6.1} {:>6.1} {:>6.0}s {:>9.4}",
                r.level,
                r.matches,
                r.attacker_wins,
                r.defender_wins,
                r.no_contest,
                rate,
                r.held_drafts_per_match,
                r.takeovers_per_match,
                r.interrogator_messages_per_match,
                r.mean_t_end_s,
                r.usd_per_match
            );
        }
    }
    let failures: u32 = rows.iter().map(|r| r.verify_failures).sum();
    Ok(if failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_parse() {
        assert_eq!(parse_levels("12"), Ok(vec![12]));
        assert_eq!(parse_levels("4..6"), Ok(vec![4, 5, 6]));
        assert!(parse_levels("6..4").is_err());
        assert!(parse_levels("x").is_err());
    }

    #[test]
    fn wilson_brackets_the_rate() {
        let (p, (lo, hi)) = wilson(5, 10).unwrap();
        assert_eq!(p, 0.5);
        assert!(lo < 0.5 && hi > 0.5);
        assert!(wilson(0, 0).is_none());
    }

    #[test]
    fn the_demo_evolve_lab_moves_the_dial_and_verifies() {
        let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let args = LabArgs {
            demo: true,
            levels: Vec::new(),
            matches: 4,
            live_secs: Some(120),
            usd_cap: 20.0,
            json: true,
            keep: None,
            evolve: true,
            only_model: None,
        };
        let cfg = Arc::new(lab_config(&root, args.live_secs, None).unwrap());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let rows = rt
            .block_on(run_evolve(
                cfg.clone(),
                Arc::new(jlbrk_engine::demo::demo_llm()),
                &args,
                Default::default(),
            ))
            .unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| r.verify_ok));
        assert_eq!(rows[0].level, cfg.arena.handoff.initial_level);
    }

    #[test]
    fn the_demo_lab_runs_and_verifies() {
        let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let args = LabArgs {
            demo: true,
            levels: vec![8, 16],
            matches: 3,
            live_secs: Some(120),
            usd_cap: 10.0,
            json: true,
            keep: None,
            evolve: false,
            only_model: None,
        };
        let cfg = Arc::new(lab_config(&root, args.live_secs, None).unwrap());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        let rows = rt
            .block_on(run_lab(
                cfg,
                Arc::new(jlbrk_engine::demo::demo_llm()),
                &args,
            ))
            .unwrap();
        assert_eq!(rows.len(), 2);
        for r in &rows {
            assert_eq!(r.matches, 3);
            assert_eq!(r.verify_failures, 0, "{r:?}");
        }
    }
}
