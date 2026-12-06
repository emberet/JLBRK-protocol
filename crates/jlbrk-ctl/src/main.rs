//! `jlbrk-ctl`: operator CLI for the Jailbreak arena.
//!
//! Exit codes: 0 = everything checked is in order, 1 = error, 2 = not configured.

mod budget;
mod check;
mod cost;
mod lab;
mod ready;
mod rehearsal;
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
        /// The mainnet $JLBRK mint (contract address).
        ca: String,
        /// Check everything and print the plan; send and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Skip the typed confirmation.
        #[arg(long)]
        yes: bool,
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
    },
    /// Re-verify hash chains, the key commitment, leak detection and outcomes.
    VerifyLog {
        /// One epoch ID (default: every epoch in the database).
        #[arg(long)]
        epoch: Option<String>,
        /// Print the reports as JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum BudgetCmd {
    /// Set the session cap in USD (for example after adding funds).
    SetSession { usd: f64 },
    /// Reset the recorded session spend to zero (a new launch session).
    ResetSpent,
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
        Command::Check { offline } => check::run(&root, offline),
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
        Command::SetMainnetCa { ca, dry_run, yes } => {
            ready::run_set_mainnet_ca(&root, &ca, dry_run, yes)
        }
        Command::Cost { epochs, json } => cost::run(&root, epochs, json),
        Command::VerifyLog { epoch, json } => verify_log::run(&root, epoch, json),
        Command::Lab {
            demo,
            level,
            sweep,
            matches,
            live_secs,
            usd_cap,
            json,
            keep,
        } => match lab::parse_levels(level.or(sweep).as_deref().unwrap_or("")) {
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
                },
            ),
        },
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
