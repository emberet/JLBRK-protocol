//! `jlbrk-ctl check`: plain-language status of the configuration (Appendix B).
//! Never prints secret values, only whether they are set.

use anyhow::Result;
use jlbrk_core::config::{Config, Severity};
use jlbrk_core::secrets::Secrets;
use jlbrk_core::time::fmt_utc;
use std::path::Path;
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    Missing,
    Off,
    Warn,
    Error,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Missing => "MISSING",
            Status::Off => "OFF",
            Status::Warn => "WARN",
            Status::Error => "ERROR",
        }
    }
}

struct Line {
    status: Status,
    item: String,
    detail: String,
}

fn line(status: Status, item: &str, detail: impl Into<String>) -> Line {
    Line {
        status,
        item: item.to_string(),
        detail: detail.into(),
    }
}

pub fn run(root: &Path, offline: bool) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    let secrets = Secrets::from_env();
    let mut lines = Vec::new();

    lines.push(line(
        Status::Ok,
        "config",
        format!(
            "4 files loaded from {} (hash {}…)",
            root.join("config").display(),
            &cfg.config_hash()[..15]
        ),
    ));

    let data_dir = cfg.data_dir();
    let rel = data_dir
        .strip_prefix(root)
        .unwrap_or(&data_dir)
        .display()
        .to_string();
    lines.push(line(
        Status::Ok,
        "data_dir",
        if data_dir.join("arena.sqlite").is_file() {
            format!("{rel} (database present)")
        } else {
            format!("{rel} (created on first run)")
        },
    ));

    let rpc = std::env::var("SOLANA_RPC_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.cluster.cluster.rpc_url.clone());
    lines.push(line(
        Status::Ok,
        "rpc",
        if offline {
            format!("{rpc} (not contacted: --offline)")
        } else {
            format!("{rpc} (reachability check arrives with the chain bridge)")
        },
    ));

    lines.push(match &secrets.anthropic_api_key {
        None => line(Status::Missing, "anthropic", "ANTHROPIC_API_KEY is not set"),
        Some(_) if offline => line(
            Status::Ok,
            "anthropic",
            "ANTHROPIC_API_KEY is set (not contacted: --offline)",
        ),
        Some(key) => anthropic_ping(&cfg, key.clone()),
    });

    let c = &cfg.cluster;
    lines.push(if c.token.mint.is_empty() {
        line(
            Status::Missing,
            "token.mint",
            format!("empty; set once a {} coin exists", cfg.cluster_name()),
        )
    } else {
        line(Status::Ok, "token.mint", c.token.mint.clone())
    });

    let wallets = [
        ("creator_public", &c.wallets.creator_public),
        ("ops_public", &c.wallets.ops_public),
        ("payout_public", &c.wallets.payout_public),
        ("team_treasury_public", &c.wallets.team_treasury_public),
        ("operator_public", &c.wallets.operator_public),
    ];
    let empty: Vec<&str> = wallets
        .iter()
        .filter(|(_, v)| v.is_empty())
        .map(|(k, _)| *k)
        .collect();
    lines.push(if empty.is_empty() {
        line(Status::Ok, "wallets", "all public addresses set")
    } else {
        line(
            Status::Missing,
            "wallets",
            format!("empty: {}", empty.join(", ")),
        )
    });

    lines.push(if c.bets.program_id.is_empty() {
        line(
            Status::Missing,
            "bets.program",
            "bets.program_id is empty; deploy jlbrk-bets on this cluster first",
        )
    } else {
        line(Status::Ok, "bets.program", c.bets.program_id.clone())
    });

    let a = &cfg.arena.announce;
    lines.push(if !a.enabled {
        line(Status::Off, "announcer", "announce.enabled = false")
    } else if !secrets.x_credentials_complete() {
        line(
            Status::Off,
            "announcer",
            "enabled, but X credentials are incomplete; it stays disabled",
        )
    } else {
        line(
            Status::Ok,
            "announcer",
            format!("enabled, require_mainnet = {}", a.require_mainnet),
        )
    });

    match cfg.budget_caps() {
        Ok(caps) => {
            let epochs = caps.session.0.checked_div(caps.epoch.0).unwrap_or(0);
            lines.push(line(
                Status::Ok,
                "budget",
                format!(
                    "session cap {}, epoch cap {}: at most {epochs} epochs at the cap",
                    caps.session, caps.epoch
                ),
            ));
        }
        Err(e) => lines.push(line(Status::Error, "budget", e.to_string())),
    }

    for issue in cfg.issues() {
        let status = match issue.severity {
            Severity::Error => Status::Error,
            Severity::Warning => Status::Warn,
        };
        lines.push(line(status, &issue.key, issue.message));
    }

    println!(
        "jlbrk-ctl check · cluster {} · {}",
        cfg.cluster_name(),
        fmt_utc(chrono::Utc::now())
    );
    for l in &lines {
        println!("  {:<8} {:<22} {}", l.status.label(), l.item, l.detail);
    }

    let errors = lines.iter().filter(|l| l.status == Status::Error).count();
    let missing = lines.iter().filter(|l| l.status == Status::Missing).count();
    if errors > 0 {
        println!("result: ERROR ({errors} problem(s) must be fixed)");
        Ok(ExitCode::from(1))
    } else if missing > 0 {
        println!("result: NOT CONFIGURED ({missing} item(s) missing)");
        Ok(ExitCode::from(2))
    } else {
        println!("result: OK");
        Ok(ExitCode::SUCCESS)
    }
}

/// A one-token call to the combat model (Appendix B); costs about $0.00001.
fn anthropic_ping(cfg: &Config, key: jlbrk_core::secrets::Secret) -> Line {
    use jlbrk_llm::{LlmClient, LlmRequest, Message, Purpose};
    let model = cfg.prices.roles.combat.clone();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| {
            rt.block_on(async {
                let client = jlbrk_llm::anthropic::AnthropicClient::new(
                    &cfg.arena.llm.base_url,
                    &cfg.arena.llm.api_version,
                    key,
                )
                .map_err(|e| e.to_string())?;
                let mut req = LlmRequest::new(Purpose::Check, model.clone(), 1);
                req.messages = vec![Message::user("Reply with OK.")];
                req.timeout_ms = 20_000;
                client.send(&req).await.map_err(|e| e.to_string())
            })
        });
    match result {
        Ok(r) => line(
            Status::Ok,
            "anthropic",
            format!("1-token call to {} answered (served by {})", model, r.model),
        ),
        Err(e) => line(
            Status::Error,
            "anthropic",
            format!("1-token call to {model} failed: {e}"),
        ),
    }
}
