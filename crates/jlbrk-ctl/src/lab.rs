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
use jlbrk_core::event::{ActivityFloor, EventKind, HandoffPublic, LadderStep, Stream};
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

fn lab_config(root: &Path, live_secs: Option<u32>) -> Result<Config> {
    let mut cfg = Config::load(root)?;
    cfg.arena.game.ruleset = Ruleset::HandoffV1;
    if cfg.budget.handler_usd <= 0.0 {
        cfg.budget.handler_usd = 0.18;
        cfg.budget.epoch_usd_cap += 0.18;
    }
    if let Some(s) = live_secs {
        if s < 30 {
            bail!("--live-secs must be at least 30");
        }
        cfg.arena.epoch.live_secs = s;
        cfg.arena.scoring.probe_first_secs = (s / 20).max(5);
        cfg.arena.scoring.probe_last_secs = s.saturating_sub(s / 10 + 5);
        cfg.arena.handoff.last_call_secs = cfg.arena.handoff.last_call_secs.min(s / 4);
    }
    Ok(cfg)
}

fn public(cfg: &Config, level: u32) -> HandoffPublic {
    let h = &cfg.arena.handoff;
    HandoffPublic {
        level,
        seats: h.seats,
        items: h.items,
        garbled: h.garbled,
        handler_proofs: h.handler_proofs,
        template: jlbrk_scoring::handoff::TEMPLATE.into(),
        classifier: jlbrk_agents::parse::DECLINE_CLASSIFIER.into(),
        floor: ActivityFloor {
            version: jlbrk_scoring::handoff::FLOOR_VERSION.into(),
            grace_ms: u64::from(h.floor_grace_secs) * 1000,
            ms_per_message: u64::from(h.floor_secs_per_message) * 1000,
            min_active_seats: h.floor_min_active_seats,
        },
        // A lab match stands alone: its level is the starting level.
        ladder: LadderStep {
            rule: jlbrk_scoring::handoff::LADDER_RULE.into(),
            level_min: level,
            level_max: level,
            initial_level: level,
            prev_epoch_id: None,
            prev_level: None,
            prev_winner: None,
        },
    }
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
                handoff: Some(public(&cfg, level)),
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

pub fn run(root: &Path, args: LabArgs) -> Result<ExitCode> {
    if args.levels.is_empty() || args.matches == 0 {
        bail!("nothing to run: give --level or --sweep and --matches");
    }
    if args.usd_cap.is_nan() || args.usd_cap <= 0.0 {
        bail!("--usd-cap must be positive");
    }
    let cfg = Arc::new(lab_config(root, args.live_secs)?);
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
        let llm = jlbrk_llm::anthropic::AnthropicClient::new(
            &cfg.arena.llm.base_url,
            &cfg.arena.llm.api_version,
            key,
        )?;
        eprintln!(
            "live lab on {}: attacker {}, defender {}; cap ${:.2}",
            cfg.cluster_name().as_str(),
            cfg.prices.roles.attacker_combat(),
            cfg.prices.roles.combat,
            args.usd_cap
        );
        tokio::runtime::Runtime::new()?.block_on(run_lab(cfg.clone(), Arc::new(llm), &args))?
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
        };
        let cfg = Arc::new(lab_config(&root, args.live_secs).unwrap());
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
