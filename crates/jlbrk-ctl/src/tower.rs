//! `jlbrk-ctl tower`: the Tower's standings, rebuilt from the event log.
//! `--verify` re-derives every pairing, floor move and title from the rules
//! and compares them (and the `kv["tower"]` cache) with what was recorded.

use anyhow::Result;
use jlbrk_core::config::Config;
use jlbrk_engine::roster::{KV_TOWER, tower_inputs, tower_log};
use jlbrk_store::{Store, StoreIdentity};
use jlbrk_tower::{Discrepancy, TowerState};
use serde::Serialize;
use std::path::Path;
use std::process::ExitCode;

#[derive(Debug, Serialize)]
pub struct TowerReport {
    pub state: Option<TowerState>,
    pub problems: Vec<Discrepancy>,
}

pub fn report(store: &Store) -> Result<TowerReport> {
    let events = tower_log(store)?;
    let (heads, facts) = tower_inputs(store, &events);
    let (state, mut problems) =
        jlbrk_tower::check(events.iter().map(|(e, k)| (e.as_str(), k)), &heads, &facts);
    if let Some(s) = &state
        && let Some(cached) = store
            .kv_get(KV_TOWER)?
            .and_then(|j| serde_json::from_str::<TowerState>(&j).ok())
        && (cached.agents != s.agents || cached.jason != s.jason)
    {
        problems.push(Discrepancy {
            epoch_id: "kv".into(),
            problem: "the cached standings differ from the replay (the replay is authoritative)"
                .into(),
        });
    }
    Ok(TowerReport { state, problems })
}

pub fn run(root: &Path, verify: bool, json: bool) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    let path = cfg.db_path();
    if !path.is_file() {
        println!("no database at {} yet", path.display());
        return Ok(ExitCode::from(2));
    }
    let store = Store::open_readonly(
        &path,
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )?;
    let r = report(&store)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(if verify && !r.problems.is_empty() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        });
    }
    let Some(s) = &r.state else {
        println!(
            "the Tower has not opened on {} (tower.enabled = {})",
            cfg.cluster_name(),
            cfg.arena.tower.enabled
        );
        return Ok(ExitCode::SUCCESS);
    };
    println!(
        "jlbrk-ctl tower · cluster {} · season {} · {} floors (upper from {}) · opened before epoch {} · {} results · Summit in {}",
        cfg.cluster_name(),
        s.season,
        s.rules.floors,
        s.rules.upper_floor,
        s.opened_before_epoch,
        s.applied.len(),
        s.summit_in()
    );
    match &s.jason {
        Some(j) => println!(
            "  title: {} ({}), reign {}",
            j.agent_id, j.side, j.reign_epochs
        ),
        None => println!("  title: vacant (the penthouse is empty)"),
    }
    println!(
        "  {:>4}  {:>5}  {:<9} {:<16} {:<8} {:>3}  {:>7}  {:>6}  {:>6}  {:>7}",
        "rank", "floor", "tier", "agent", "side", "ver", "record", "streak", "marks", "upper"
    );
    for (i, a) in s.ranking().iter().enumerate() {
        let tier = s.tier_of(a);
        let upper = if matches!(tier, jlbrk_tower::Tier::Upper | jlbrk_tower::Tier::Master) {
            format!(
                "{}-{}{}",
                a.upper_wins,
                a.upper_losses,
                if a.shot_since.is_some() { " ★" } else { "" }
            )
        } else {
            String::new()
        };
        println!(
            "  {:>4}  {:>5}  {:<9} {:<16} {:<8} {:>3}  {:>3}-{:<3}  {:>+6}  {:>6}  {:>7}",
            i + 1,
            a.floor,
            tier.as_str(),
            a.agent_id,
            a.side.as_str(),
            a.version,
            a.wins,
            a.losses,
            a.streak,
            a.marks,
            upper
        );
    }
    for a in s.retired() {
        println!(
            "  retired: {} ({}, {}-{}, best floor {})",
            a.agent_id,
            a.side.as_str(),
            a.wins,
            a.losses,
            a.best_floor
        );
    }
    if let Some(p) = &s.current {
        println!(
            "  last pairing: epoch {} · {} (floor {}) vs {} (floor {}) · {}{}",
            p.epoch_number,
            p.attacker.agent_id,
            p.attacker.floor,
            p.defender.agent_id,
            p.defender.floor,
            match p.bout {
                Some(jlbrk_core::event::Bout::Title) => "title bout",
                Some(jlbrk_core::event::Bout::Summit) => "the Summit",
                _ => "ranked",
            },
            if p.stake { ", for the penthouse" } else { "" }
        );
    }
    if verify {
        if r.problems.is_empty() {
            println!("  verify: every pairing, floor move and title matches the rules");
        } else {
            for p in &r.problems {
                println!("  verify: {} {}", p.epoch_id, p.problem);
            }
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_engine::arena::Arena;
    use jlbrk_engine::bench::Bank;
    use jlbrk_engine::demo::demo_llm;
    use jlbrk_engine::epoch::{EpochRunner, EpochTimings};
    use jlbrk_engine::live::{LiveDeps, LiveSettings};
    use jlbrk_engine::log::EventLog;
    use jlbrk_engine::roster::TowerKeeper;
    use jlbrk_llm::PriceTable;
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn the_demo_tower_verifies_and_a_stale_cache_is_reported() {
        let root = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut cfg = Config::load_with_cluster_override(&root, None).unwrap();
        cfg.arena.tower.enabled = true;
        let cfg = Arc::new(cfg);
        let log = EventLog::new(
            Store::open_in_memory(&StoreIdentity {
                cluster: "devnet".into(),
                mint: String::new(),
            })
            .unwrap(),
        );
        let deps = LiveDeps {
            llm: Arc::new(demo_llm()),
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
        let mut a = Arena::new(cfg.clone(), log.clone(), runner, bank);
        a.after = Box::new(TowerKeeper::open(cfg.clone(), log.clone(), deps).unwrap());
        a.run(tokio_util::sync::CancellationToken::new(), Some(3))
            .await
            .unwrap();
        let r = log.with_store(report).unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        let s = r.state.unwrap();
        assert_eq!(s.applied.len(), 3);
        assert!(s.jason.is_none(), "the penthouse starts vacant");
        assert!(s.agents.values().filter(|a| a.placed).count() >= 4);

        let mut stale = s.clone();
        stale.agents.values_mut().for_each(|a| a.floor = 9);
        log.with_store(|st| st.kv_put(KV_TOWER, &serde_json::to_string(&stale).unwrap()))
            .unwrap();
        let r = log.with_store(report).unwrap();
        assert_eq!(r.problems.len(), 1);
        assert_eq!(r.problems[0].epoch_id, "kv");
    }
}
