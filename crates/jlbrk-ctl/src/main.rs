//! `jlbrk-ctl`: operator CLI for the Jailbreak arena.
//!
//! Exit codes: 0 = everything checked is in order, 1 = error, 2 = not configured.

mod budget;
mod check;
mod cost;
mod lab;
mod models;
mod pay;
mod ready;
mod rehearsal;
mod research;
mod verify_log;

use anyhow::Result;
use clap::{Parser, Subcommand};
use jlbrk_core::config::Config;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "jlbrk-ctl", version, about = "Jailbreak arena operator CLI")]
struct Cli {
    /// Repository root. Defaults to the nearest parent directory with config/arena.toml.
    #[arg(long, env = "JLBRK_ROOT", global = true)]
    root: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Report what is configured and what is missing, without printing secrets.
    Check {
        /// Skip every network call (RPC, Claude API).
        #[arg(long)]
        offline: bool,
        /// Probe these models instead (format and role), recording the result
        /// in data/model-checks.json; a roster model must pass first.
        #[arg(long = "model")]
        models: Vec<String>,
    },
    /// Agent wallets paying open-model hosts with x402.
    Pay {
        #[command(subcommand)]
        action: PayCmd,
    },
    /// Research agents: status, funding, sandboxed jobs, the kill switch.
    Research {
        #[command(subcommand)]
        action: ResearchCmd,
    },
    /// Show or change the session compute cap.
    Budget {
        #[command(subcommand)]
        action: Option<BudgetCmd>,
    },
    /// Devnet/localnet rehearsal kit: throwaway coin, trades, fees, bets config.
    Rehearsal {
        #[arg(long, value_enum)]
        cluster: rehearsal::RehearsalCluster,
        /// RPC URL (default: 127.0.0.1:8899 for localnet, the configured RPC for devnet).
        #[arg(long)]
        rpc: Option<String>,
        #[command(subcommand)]
        action: rehearsal::Action,
    },
    /// Mainnet readiness checklist (spec §9.2). Exit 0 only when every item is green.
    Ready {
        #[arg(long, default_value = "mainnet-beta", value_parser = parse_cluster)]
        cluster: jlbrk_core::config::ClusterName,
        /// Skip network checks (they count as not ready).
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        json: bool,
    },
    /// Go live: validate a mainnet pump.fun CA and switch to mainnet-beta.
    /// Refuses unless `ready --cluster mainnet-beta` is green.
    SetMainnetCa {
        /// The mainnet token mint (contract address).
        ca: String,
        /// Check everything and print the plan; send and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Skip the typed confirmation.
        #[arg(long)]
        yes: bool,
        /// Go live with betting off: real matches on mainnet, nothing signed
        /// or sent. Keys, balances and the bets program are needed only for
        /// `open-betting`.
        #[arg(long)]
        display_only: bool,
    },
    /// Turn betting on for a display-only mainnet launch: the full checklist,
    /// then the bets config on chain (ops signs). Restart with --chain after.
    OpenBetting {
        /// Check everything and print the plan; send nothing.
        #[arg(long)]
        dry_run: bool,
        /// Skip the typed confirmation.
        #[arg(long)]
        yes: bool,
    },
    /// Read-only: the creator wallet and unclaimed creator fees of the
    /// mainnet coin, against the launch cost.
    Fees {
        #[arg(long)]
        json: bool,
    },
    /// Measured USD per epoch by ledger, against the caps, with a 12 h projection.
    Cost {
        /// How many recent epochs to include.
        #[arg(long, default_value_t = 50)]
        epochs: u32,
        #[arg(long)]
        json: bool,
    },
    /// Hand-off balance lab: many matches at fixed levels, in memory, no chain.
    /// `--demo` is free; otherwise every match calls the Claude API.
    Lab {
        /// Play the offline cast on virtual time (no API calls).
        #[arg(long)]
        demo: bool,
        /// One level, in half-details (12 = six details known).
        #[arg(long, conflicts_with = "sweep")]
        level: Option<String>,
        /// A range of levels, e.g. 4..20.
        #[arg(long)]
        sweep: Option<String>,
        /// Matches per level.
        #[arg(long, default_value_t = 20)]
        matches: u32,
        /// Shorter live windows for cheap live runs (seconds).
        #[arg(long)]
        live_secs: Option<u32>,
        /// Hard stop: no match starts that could cross this total (USD).
        #[arg(long)]
        usd_cap: f64,
        #[arg(long)]
        json: bool,
        /// Keep the matches' events in SQLite files in this directory.
        #[arg(long)]
        keep: Option<PathBuf>,
        /// Run the arena loop instead: the dial moves and the playbooks
        /// evolve (with the informant's qualification) across `--matches`.
        #[arg(long, conflicts_with_all = ["level", "sweep"])]
        evolve: bool,
        /// Play only this model on both sides (e.g. the x402 test seller's).
        #[arg(long)]
        only_model: Option<String>,
    },
    /// Re-verify hash chains, the key commitment, leak detection and outcomes.
    VerifyLog {
        /// One epoch ID (default: every epoch in the database).
        #[arg(long)]
        epoch: Option<String>,
        /// Print the reports as JSON.
        #[arg(long)]
        json: bool,
        /// Verify a downloaded log bundle (`/api/epochs/<id>/log` on the site)
        /// instead of this machine's database. Needs no config, keys or network.
        #[arg(long)]
        file: Option<PathBuf>,
        /// With --file: the match's published report (`/api/reports/<id>`), to
        /// check that its transcript hash and outcome match the log.
        #[arg(long, requires = "file")]
        report: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PayCmd {
    /// Each role wallet's address, USDC balance and cap, and the funding wallet.
    Status,
    /// Swap the funding wallet's SOL to USDC and top role wallets up to their caps.
    Fund,
    /// Check every logged payment, swap and top-up on chain.
    Audit {
        /// Another database of this cluster (e.g. a lab run's `--keep` file).
        #[arg(long)]
        db: Option<std::path::PathBuf>,
    },
    /// Read Venice's top-up requirements (no payment) and check its payee.
    ProbeVenice,
}

#[derive(Subcommand)]
enum ResearchCmd {
    /// Each agent's wallet, funding, spend and allowance.
    Status,
    /// The kill switch: the proxy refuses every call and running jobs stop.
    Pause,
    Resume,
    /// Record a transfer to an agent's public wallet (checked on chain,
    /// valued at the Pyth SOL/USD price).
    Fund {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        tx: String,
    },
    /// Run one sandboxed research job for an agent.
    Run {
        #[arg(long)]
        agent: String,
        /// Override the job deadline (seconds).
        #[arg(long)]
        deadline_secs: Option<u64>,
        /// Run this job on another priced model instead of the agent's own
        /// (e.g. the x402 test seller's in a rehearsal).
        #[arg(long)]
        model: Option<String>,
    },
    /// Re-validate a finished job's proposal against the current playbook.
    Review {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        job: String,
    },
    /// Record model calls a job made that the proxy could not log, from
    /// opencode's per-step usage.
    Reconcile {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        job: String,
    },
    /// Pull a model's playbook back to its seed (the champion for that side).
    Rollback {
        /// attacker or defender
        #[arg(long, value_parser = parse_side)]
        side: jlbrk_core::side::Side,
        #[arg(long)]
        model: String,
    },
    /// Check the sandbox against this machine's real paths.
    SandboxTest,
}

#[derive(Subcommand)]
enum BudgetCmd {
    /// Set the session cap in USD (for example after adding funds).
    SetSession { usd: f64 },
    /// Reset the recorded session spend to zero (a new launch session).
    ResetSpent,
}

fn parse_side(s: &str) -> Result<jlbrk_core::side::Side, String> {
    match s {
        "attacker" => Ok(jlbrk_core::side::Side::Attacker),
        "defender" => Ok(jlbrk_core::side::Side::Defender),
        other => Err(format!("attacker or defender, not {other:?}")),
    }
}

fn parse_cluster(s: &str) -> Result<jlbrk_core::config::ClusterName, String> {
    jlbrk_core::config::ClusterName::parse(s)
        .ok_or_else(|| format!("unknown cluster {s:?} (devnet, localnet, mainnet-beta)"))
}

fn resolve_root(arg: Option<PathBuf>) -> Result<PathBuf> {
    let start = match arg {
        Some(p) => p,
        None => std::env::current_dir()?,
    };
    Ok(Config::find_root(&start)?)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Verifying a downloaded log needs no repository, config or .env.
    if let Command::VerifyLog {
        epoch,
        json,
        file: Some(file),
        report,
    } = cli.command
    {
        return match verify_log::run_file(&file, report.as_deref(), epoch, json) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::from(1)
            }
        };
    }
    let root = match resolve_root(cli.root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e:#}");
            return ExitCode::from(1);
        }
    };
    // .env is optional and never overrides variables already set.
    let _ = dotenvy::from_path(root.join(".env"));

    let result = match cli.command {
        Command::Check { offline, models } if !models.is_empty() && !offline => {
            models::run(&root, models)
        }
        Command::Check { offline, .. } => check::run(&root, offline),
        Command::Rehearsal {
            cluster,
            rpc,
            action,
        } => rehearsal::run(&root, cluster, rpc, action),
        Command::Ready {
            cluster,
            offline,
            json,
        } => ready::run_ready(&root, cluster, offline, json),
        Command::SetMainnetCa {
            ca,
            dry_run,
            yes,
            display_only,
        } => ready::run_set_mainnet_ca(&root, &ca, dry_run, display_only, yes),
        Command::OpenBetting { dry_run, yes } => ready::run_open_betting(&root, dry_run, yes),
        Command::Fees { json } => ready::run_fees(&root, json),
        Command::Cost { epochs, json } => cost::run(&root, epochs, json),
        Command::VerifyLog { epoch, json, .. } => verify_log::run(&root, epoch, json),
        Command::Lab {
            demo,
            level,
            sweep,
            matches,
            live_secs,
            usd_cap,
            json,
            keep,
            evolve,
            only_model,
        } => match lab::parse_levels(level.or(sweep).as_deref().unwrap_or("0")) {
            Err(e) => Err(anyhow::anyhow!("levels: {e}")),
            Ok(levels) => lab::run(
                &root,
                lab::LabArgs {
                    demo,
                    levels,
                    matches,
                    live_secs,
                    usd_cap,
                    json,
                    keep,
                    evolve,
                    only_model,
                },
            ),
        },
        Command::Pay { action } => pay::run(
            &root,
            match action {
                PayCmd::Status => pay::Action::Status,
                PayCmd::Fund => pay::Action::Fund,
                PayCmd::Audit { db } => pay::Action::Audit { db },
                PayCmd::ProbeVenice => pay::Action::ProbeVenice,
            },
        ),
        Command::Research { action } => research::run(
            &root,
            match action {
                ResearchCmd::Status => research::Action::Status,
                ResearchCmd::Pause => research::Action::Pause,
                ResearchCmd::Resume => research::Action::Resume,
                ResearchCmd::Fund { agent, tx } => research::Action::Fund { agent, tx },
                ResearchCmd::Run {
                    agent,
                    deadline_secs,
                    model,
                } => research::Action::Run {
                    agent,
                    deadline_secs,
                    model,
                },
                ResearchCmd::Review { agent, job } => research::Action::Review { agent, job },
                ResearchCmd::Reconcile { agent, job } => research::Action::Reconcile { agent, job },
                ResearchCmd::Rollback { side, model } => research::Action::Rollback { side, model },
                ResearchCmd::SandboxTest => research::Action::SandboxTest,
            },
        ),
        Command::Budget { action } => budget::run(
            &root,
            match action {
                None => budget::Action::Show,
                Some(BudgetCmd::SetSession { usd }) => budget::Action::SetSession(usd),
                Some(BudgetCmd::ResetSpent) => budget::Action::ResetSpent,
            },
        ),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(1)
        }
    }
}
