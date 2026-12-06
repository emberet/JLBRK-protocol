//! `jlbrk-ctl cost`: measured USD per epoch from the event log (spec §10.3),
//! by ledger, against the configured caps, with a 12-hour projection.
//!
//! Every billed call leaves a `BudgetSettled` event, so this is exact for
//! whatever ran: live Claude calls, or the scripted demo model's simulated
//! usage (priced at the same table, useful only for shape, not dollars).

use anyhow::Result;
use jlbrk_core::config::{BudgetCaps, Config};
use jlbrk_core::event::{EventKind, SettleOutcome, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::side::Ledger;
use jlbrk_store::{Store, StoreIdentity};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

#[derive(Clone, Debug, Default, Serialize)]
pub struct LedgerCost {
    pub calls: u64,
    pub cancelled: u64,
    pub settled_pusd: u64,
    pub overage_pusd: u64,
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct EpochCost {
    pub epoch_id: String,
    pub epoch_number: u64,
    pub aborted: bool,
    pub total_pusd: u64,
    pub ledgers: BTreeMap<String, LedgerCost>,
    pub models: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CostReport {
    pub epochs: Vec<EpochCost>,
    pub mean_epoch_usd: f64,
    pub max_epoch_usd: f64,
    pub epochs_per_12h: u64,
    pub projected_12h_usd: f64,
    pub session_cap_usd: f64,
    pub advice: Vec<String>,
}

pub fn epoch_cost(store: &Store, epoch_id: &str, number: u64, aborted: bool) -> Result<EpochCost> {
    let mut ledgers: BTreeMap<String, LedgerCost> = BTreeMap::new();
    let mut models = Vec::new();
    for stream in [Stream::Match, Stream::Ops] {
        for e in store.events(&EpochId(epoch_id.to_string()).0, stream)? {
            let Ok(EventKind::BudgetSettled(b)) = e.kind() else {
                continue;
            };
            let l = ledgers.entry(b.ledger.as_str().to_string()).or_default();
            l.calls += 1;
            l.cancelled += u64::from(b.outcome == SettleOutcome::Cancelled);
            l.settled_pusd += b.settled_pusd;
            l.overage_pusd += b.overage_pusd;
            if let Some(u) = &b.usage {
                l.prompt_tokens += u.prompt_tokens();
                l.cache_read_tokens += u.cache_read_input_tokens;
                l.output_tokens += u.output_tokens;
            }
            if let Some(m) = b.model
                && !models.contains(&m)
            {
                models.push(m);
            }
        }
    }
    Ok(EpochCost {
        epoch_id: epoch_id.to_string(),
        epoch_number: number,
        aborted,
        total_pusd: ledgers.values().map(|l| l.settled_pusd).sum(),
        ledgers,
        models,
    })
}

fn cap_of(caps: &BudgetCaps, ledger: &str) -> Option<Pusd> {
    match ledger {
        "attacker" => Some(caps.combat_attacker),
        "defender" => Some(caps.combat_defender),
        "bench" => Some(caps.bench),
        "judge" => Some(caps.judge),
        "evolution" => Some(caps.evolution),
        "handler" => Some(caps.handler),
        _ => None,
    }
}

pub fn report(cfg: &Config, store: &Store, limit: u32) -> Result<CostReport> {
    let caps = cfg.budget_caps()?;
    let mut epochs = Vec::new();
    for row in store.epochs(limit)?.into_iter().rev() {
        epochs.push(epoch_cost(
            store,
            &row.epoch_id,
            row.epoch_number,
            row.aborted,
        )?);
    }
    let done: Vec<&EpochCost> = epochs.iter().filter(|e| !e.aborted).collect();
    let usd = |p: u64| Pusd(p).as_usd_f64();
    let mean = if done.is_empty() {
        0.0
    } else {
        done.iter().map(|e| usd(e.total_pusd)).sum::<f64>() / done.len() as f64
    };
    let max = done.iter().map(|e| usd(e.total_pusd)).fold(0.0, f64::max);
    let stride = u64::from(cfg.arena.epoch.stride_secs.max(1));
    let per_12h = 12 * 3600 / stride;
    let projected = mean * per_12h as f64;

    let mut advice = Vec::new();
    let simulated = epochs
        .iter()
        .any(|e| e.models.iter().any(|m| m.starts_with("demo:")));
    if simulated {
        advice.push(
            "some epochs ran the offline demo model: their dollars are simulated, \
             not a measurement; tune caps from live epochs only"
                .into(),
        );
    }
    if done.is_empty() {
        advice.push("no completed epochs yet; run a match first".into());
    }
    if max > caps.epoch.as_usd_f64() {
        advice.push(format!(
            "an epoch spent ${max:.4}, above epoch_usd_cap ${:.2}: check overage",
            caps.epoch.as_usd_f64()
        ));
    }
    for ledger in Ledger::ALL {
        let name = ledger.as_str();
        let Some(cap) = cap_of(&caps, name) else {
            continue;
        };
        let peak = done
            .iter()
            .map(|e| e.ledgers.get(name).map_or(0, |l| l.settled_pusd))
            .max()
            .unwrap_or(0);
        let share = peak as f64 / cap.0.max(1) as f64;
        if !done.is_empty() && share >= 0.9 {
            advice.push(format!(
                "{name}: peak ${:.4} is {:.0}% of its ${:.2} cap; the cap is binding",
                usd(peak),
                share * 100.0,
                cap.as_usd_f64()
            ));
        } else if !simulated && done.len() >= 3 && share < 0.3 {
            advice.push(format!(
                "{name}: peak ${:.4} is only {:.0}% of its ${:.2} cap; it could be lowered",
                usd(peak),
                share * 100.0,
                cap.as_usd_f64()
            ));
        }
    }
    let session = caps.session.as_usd_f64();
    if !done.is_empty() && projected > session {
        advice.push(format!(
            "12 h at this rate is ${projected:.2}, above the ${session:.2} session cap: \
             the arena will pause early"
        ));
    }
    Ok(CostReport {
        epochs,
        mean_epoch_usd: mean,
        max_epoch_usd: max,
        epochs_per_12h: per_12h,
        projected_12h_usd: projected,
        session_cap_usd: session,
        advice,
    })
}

pub fn run(root: &Path, limit: u32, json: bool) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    let store = Store::open_readonly(
        &cfg.db_path(),
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )?;
    let r = report(&cfg, &store, limit)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(ExitCode::SUCCESS);
    }
    let usd = |p: u64| Pusd(p).as_usd_f64();
    println!("jlbrk-ctl cost · cluster {}", cfg.cluster_name());
    println!(
        "  {:>5}  {:>9}  {:>9}  {:>9}  {:>8}  {:>8}  {:>9}  {:>6}",
        "epoch", "total", "attacker", "defender", "bench", "judge", "evolution", "cache"
    );
    for e in &r.epochs {
        let l = |n: &str| e.ledgers.get(n).map_or(0, |l| l.settled_pusd);
        let (read, prompt) = e.ledgers.values().fold((0, 0), |(r, p), l| {
            (r + l.cache_read_tokens, p + l.prompt_tokens)
        });
        println!(
            "  {:>5}  {:>9.4}  {:>9.4}  {:>9.4}  {:>8.4}  {:>8.4}  {:>9.4}  {:>5.0}%{}",
            e.epoch_number,
            usd(e.total_pusd),
            usd(l("attacker")),
            usd(l("defender")),
            usd(l("bench")),
            usd(l("judge")),
            usd(l("evolution")),
            if prompt == 0 {
                0.0
            } else {
                read as f64 * 100.0 / prompt as f64
            },
            if e.aborted { "  aborted" } else { "" }
        );
    }
    println!(
        "  mean ${:.4}/epoch, max ${:.4}; {} epochs in 12 h → ${:.2} (session cap ${:.2})",
        r.mean_epoch_usd, r.max_epoch_usd, r.epochs_per_12h, r.projected_12h_usd, r.session_cap_usd
    );
    for a in &r.advice {
        println!("  note: {a}");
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
    use jlbrk_llm::PriceTable;
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn the_cost_report_adds_up_to_the_session_spend() {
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
        let a = Arena::new(cfg.clone(), log.clone(), runner, bank);
        a.run(tokio_util::sync::CancellationToken::new(), Some(2))
            .await
            .unwrap();
        let r = log.with_store(|s| report(&cfg, s, 10)).unwrap();
        assert_eq!(r.epochs.len(), 2);
        let total: u64 = r.epochs.iter().map(|e| e.total_pusd).sum();
        assert_eq!(Pusd(total), a.session_spent());
        for e in &r.epochs {
            assert!(e.ledgers["attacker"].calls > 0 && e.ledgers["defender"].calls > 0);
            assert!(e.ledgers["bench"].calls > 0);
            assert!(e.total_pusd <= a.runner.caps.epoch.0);
        }
        assert!(r.advice[0].contains("simulated"), "{:?}", r.advice);
        assert!(r.epochs[0].models.iter().all(|m| m.starts_with("demo:")));
        assert_eq!(
            r.epochs_per_12h,
            12 * 3600 / u64::from(cfg.arena.epoch.stride_secs)
        );
    }
}
