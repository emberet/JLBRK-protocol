//! `jlbrk-ctl verify-log`: re-verify the event log of one epoch, or all of them.

use anyhow::Result;
use jlbrk_core::config::Config;
use jlbrk_engine::verify::verify_epoch;
use jlbrk_store::{Store, StoreIdentity};
use std::path::Path;
use std::process::ExitCode;

pub fn run(root: &Path, epoch: Option<String>, json: bool) -> Result<ExitCode> {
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
    let ids = match epoch {
        Some(e) => vec![e],
        None => store.epoch_ids_with_events()?,
    };
    let mut all_ok = true;
    let mut reports = Vec::new();
    for id in ids {
        let r = verify_epoch(&store, &id)?;
        all_ok &= r.ok();
        if !json {
            let streams: Vec<String> = r
                .streams
                .iter()
                .map(|s| {
                    format!(
                        "{} {} events {}",
                        s.stream,
                        s.events,
                        if s.ok { "ok" } else { "BROKEN" }
                    )
                })
                .collect();
            println!(
                "{:<34} {:<5} {} | key commitment {} | outcome {}",
                r.epoch_id,
                if r.ok() { "OK" } else { "FAIL" },
                streams.join(", "),
                match r.key_commitment_ok {
                    Some(true) => "ok",
                    Some(false) => "MISMATCH",
                    None => "n/a",
                },
                r.outcome.as_deref().unwrap_or("n/a"),
            );
            for p in &r.problems {
                println!("    problem: {p}");
            }
            for s in r.streams.iter().filter(|s| !s.ok) {
                println!(
                    "    {}: {}",
                    s.stream,
                    s.error.as_deref().unwrap_or("broken")
                );
            }
        }
        reports.push(r);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    }
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
