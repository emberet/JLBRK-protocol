//! `jlbrk-ctl pay`: the agents' x402 wallets (docs/decisions.md, x402).
//!
//! - `status`: each role wallet's address, USDC balance and cap; the funding
//!   wallet's SOL and USDC.
//! - `fund`: swap the funding wallet's SOL to USDC and top role wallets up
//!   to their caps, once (the arena does this after every match).
//! - `audit`: check every logged payment, swap and top-up on chain.
//! - `probe-venice`: read Venice's top-up requirements (no payment, no
//!   sign-in) and compare its Solana payee with the allowlist.

use anyhow::{Context, Result};
use jlbrk_chain::keys::{Role, RoleKey};
use jlbrk_chain::programs;
use jlbrk_chain::rpc::Rpc;
use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, Stream};
use jlbrk_core::ids::EpochId;
use jlbrk_engine::log::EventLog;
use jlbrk_pay::fund::Funder;
use jlbrk_store::{Store, StoreIdentity};
use std::path::Path;
use std::process::ExitCode;
use std::str::FromStr;

pub enum Action {
    Status,
    Fund,
    Audit { db: Option<std::path::PathBuf> },
    ProbeVenice,
}

fn open_log(cfg: &Config) -> Result<EventLog> {
    open_log_at(cfg, &cfg.db_path())
}

fn open_log_at(cfg: &Config, path: &Path) -> Result<EventLog> {
    let store = Store::open(
        path,
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )?;
    Ok(EventLog::new(store))
}

fn usd(atomic: u64, decimals: u8) -> String {
    format!("${:.4}", atomic as f64 / 10f64.powi(i32::from(decimals)))
}

pub fn run(root: &Path, action: Action) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    let rt = tokio::runtime::Runtime::new()?;
    match action {
        Action::Status => rt.block_on(status(&cfg)),
        Action::Fund => rt.block_on(fund(&cfg)),
        Action::Audit { db } => rt.block_on(audit(&cfg, db.as_deref())),
        Action::ProbeVenice => rt.block_on(probe_venice(&cfg)),
    }
}

async fn status(cfg: &Config) -> Result<ExitCode> {
    let x = &cfg.cluster.x402;
    println!(
        "x402 {} on {} · USDC {} · per request {} · per day {}",
        if x.enabled { "enabled" } else { "disabled" },
        x.network,
        x.usdc_mint,
        x.max_usd_per_request,
        x.max_usd_per_day
    );
    if !x.enabled {
        return Ok(ExitCode::SUCCESS);
    }
    let w = jlbrk_pay::wallets_for(cfg)
        .map_err(|e| anyhow::anyhow!(e))?
        .context("no agent wallets are loaded")?;
    let research: Vec<String> = cfg
        .arena
        .research
        .agents
        .iter()
        .map(|a| a.id.clone())
        .collect();
    for (role, cap) in cfg.arena.agent_wallets.roles(&research) {
        match w.address(&role) {
            Some(a) => {
                let bal = w.balance(&role).await.unwrap_or(0);
                println!("  {role:<24} {a}  {} of ${cap:.2}", usd(bal, w.decimals));
            }
            None => println!("  {role:<24} (no wallet loaded)"),
        }
    }
    if let Some(path) = cfg.funding_keypair() {
        let k = RoleKey::load(Role::Funding, &path)?;
        let rpc = Rpc::new(&cfg.rpc_url(), "confirmed");
        let sol = rpc.balance(&k.pubkey()).await.unwrap_or(0);
        println!(
            "  funding                  {}  {:.4} SOL, agents share {} bps of the team part",
            k.pubkey(),
            sol as f64 / 1e9,
            cfg.cluster.fees.agents_bps
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// The funder for this cluster: Jupiter on mainnet, the rehearsal swap desk
/// elsewhere.
pub fn funder(cfg: &Config, log: EventLog) -> Result<Funder> {
    jlbrk_pay::fund::funder_for(cfg, log).map_err(|e| anyhow::anyhow!(e))
}

async fn fund(cfg: &Config) -> Result<ExitCode> {
    let f = funder(cfg, open_log(cfg)?)?;
    let done = f.run().await.map_err(|e| anyhow::anyhow!(e))?;
    if done.is_empty() {
        println!("nothing to do: no SOL above the swap minimum and every wallet is at its cap");
    }
    for d in done {
        println!("  {d}");
    }
    Ok(ExitCode::SUCCESS)
}

async fn audit(cfg: &Config, db: Option<&Path>) -> Result<ExitCode> {
    use jlbrk_chain::Signature;
    let log = match db {
        Some(p) => open_log_at(cfg, p)?,
        None => open_log(cfg)?,
    };
    let mut sigs: Vec<(String, String)> = Vec::new();
    // Every epoch with events (a lab file has no epoch rows), the wallets and
    // research pseudo-epochs among them.
    let mut ids: Vec<String> = log.with_store(|s| s.epoch_ids_with_events())?;
    for extra in ["wallets", "research"] {
        if !ids.iter().any(|i| i == extra) {
            ids.push(extra.into());
        }
    }
    for id in ids {
        for stream in [Stream::Ops, Stream::Match] {
            for e in log.events(&EpochId(id.clone()), stream)? {
                let (what, sig) = match e.kind() {
                    Ok(EventKind::X402Payment(p)) => {
                        (format!("{} {} {}", p.kind, p.role, p.provider), p.tx_sig)
                    }
                    Ok(EventKind::FundsSwapped(s)) => (format!("swap {}", s.source), s.tx_sig),
                    Ok(EventKind::WalletToppedUp(t)) => (format!("top-up {}", t.role), t.tx_sig),
                    Ok(EventKind::AgentsShare(a)) => ("agents share".into(), a.tx_sig),
                    _ => continue,
                };
                match sig {
                    Some(s) => sigs.push((what, s)),
                    None => println!("  UNSETTLED {what} ({id})"),
                }
            }
        }
    }
    let rpc = Rpc::new(&cfg.rpc_url(), "confirmed");
    let mut bad = 0;
    for chunk in sigs.chunks(100) {
        let parsed: Vec<Signature> = chunk
            .iter()
            .filter_map(|(_, s)| Signature::from_str(s).ok())
            .collect();
        let statuses = rpc.signature_statuses(&parsed).await?;
        for ((what, sig), st) in chunk.iter().zip(statuses) {
            let ok = st.as_ref().is_some_and(|s| s.err.is_none());
            if !ok {
                bad += 1;
            }
            println!("  {:<8} {what} {sig}", if ok { "OK" } else { "MISSING" });
        }
    }
    println!(
        "{} transactions checked, {bad} not found or failed",
        sigs.len()
    );
    Ok(if bad == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

async fn probe_venice(cfg: &Config) -> Result<ExitCode> {
    let base = cfg
        .arena
        .llm
        .providers
        .get("venice")
        .map(|p| p.base_url.clone())
        .unwrap_or_else(|| "https://api.venice.ai/api/v1".into());
    let url = format!("{}/x402/top-up", base.trim_end_matches('/'));
    let resp = reqwest::Client::new()
        .post(&url)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    let header = resp
        .headers()
        .get("payment-required")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.unwrap_or_default();
    let req = jlbrk_pay::x402::parse_required(header.as_deref(), &body)
        .map_err(|e| anyhow::anyhow!("{url} answered {status}: {e}"))?;
    let allow = cfg
        .cluster
        .x402
        .payees
        .get("venice")
        .cloned()
        .unwrap_or_default();
    println!(
        "Venice top-up ({url}) answered {status}, x402 v{}:",
        req.x402_version
    );
    for a in &req.accepts {
        let solana = a.network.starts_with("solana:");
        println!(
            "  {} {} min {} of {} to {}{}{}",
            a.scheme,
            a.network,
            a.amount,
            a.asset,
            a.pay_to,
            a.fee_payer()
                .map(|f| format!(" (fee payer {f})"))
                .unwrap_or_default(),
            if !solana {
                String::new()
            } else if allow.contains(&a.pay_to) {
                " · allowlisted".into()
            } else {
                " · NOT in x402.payees.venice".into()
            }
        );
    }
    let _ = programs::USDC_MAINNET;
    Ok(ExitCode::SUCCESS)
}
