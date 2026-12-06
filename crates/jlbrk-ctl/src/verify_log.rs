//! `jlbrk-ctl verify-log`: re-verify the event log of one epoch, or all of them.

use anyhow::{Context, Result};
use jlbrk_core::config::Config;
use jlbrk_engine::verify::{VerifyReport, verify_epoch};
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
    let (all_ok, reports) = verify_all(&store, ids, json)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    }
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn verify_all(
    store: &jlbrk_store::Store,
    ids: Vec<String>,
    json: bool,
) -> Result<(bool, Vec<VerifyReport>)> {
    let mut all_ok = true;
    let mut reports = Vec::new();
    for id in ids {
        let r = verify_epoch(store, &id)?;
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
    Ok((all_ok, reports))
}

/// `verify-log --file`: verify a downloaded bundle offline, and optionally
/// check the published report against it.
pub fn run_file(
    file: &Path,
    report: Option<&Path>,
    epoch: Option<String>,
    json: bool,
) -> Result<ExitCode> {
    let text =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let (header, store) = jlbrk_engine::export::load(&text)?;
    if !json {
        println!(
            "bundle for {} ({} cluster, exported {}): {} epoch(s){}",
            header.epoch_id,
            header.cluster,
            header.exported_at,
            header.epochs.len(),
            if header.omitted.is_empty() {
                String::new()
            } else {
                format!(
                    "; not yet published, so not checked: {}",
                    header.omitted.join(", ")
                )
            }
        );
    }
    let ids = match epoch {
        Some(e) => vec![e],
        None => header.epochs.clone(),
    };
    let (mut all_ok, reports) = verify_all(&store, ids, json)?;
    if let Some(path) = report {
        let r: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?,
        )
        .with_context(|| format!("{} is not JSON", path.display()))?;
        let mine = reports.iter().find(|v| v.epoch_id == header.epoch_id);
        let checks = [
            (
                "epoch",
                r["epoch_id"].as_str().map(str::to_string),
                Some(header.epoch_id.clone()),
            ),
            (
                "transcript hash",
                r["integrity"]["transcript_hash"]
                    .as_str()
                    .map(str::to_string),
                mine.and_then(|v| v.transcript_hash.clone()),
            ),
            (
                "outcome",
                r["outcome"]["winner"]
                    .as_str()
                    .or(r["outcome"]["reason"].as_str())
                    .map(str::to_string),
                mine.and_then(|v| v.outcome.clone()),
            ),
        ];
        // The report's own hash: it must match its contents.
        let self_ok = serde_json::from_value::<jlbrk_report::Report>(r.clone())
            .map(|rep| rep.verify())
            .unwrap_or(false);
        all_ok &= self_ok;
        if !json {
            println!(
                "report {:<16} {}",
                "own hash",
                if self_ok {
                    "MATCH  report_hash agrees with the report's contents"
                } else {
                    "DIFFERS  the report was changed after it was hashed, or is unreadable"
                }
            );
        }
        for (what, published, recomputed) in checks {
            let same = match (&published, &recomputed) {
                (Some(p), Some(c)) if what == "outcome" => c.contains(p.as_str()),
                (Some(p), Some(c)) => p == c,
                _ => false,
            };
            all_ok &= same;
            if !json {
                println!(
                    "report {what:<16} {}  published {}  from the log {}",
                    if same { "MATCH" } else { "DIFFERS" },
                    published.as_deref().unwrap_or("-"),
                    recomputed.as_deref().unwrap_or("-")
                );
            }
        }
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
