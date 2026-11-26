//! `jlbrk-ctl`: operator CLI for the Jailbreak arena.
//!
//! Exit codes: 0 = everything checked is in order, 1 = error, 2 = not configured.

mod budget;
mod check;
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
        Command::VerifyLog { epoch, json } => verify_log::run(&root, epoch, json),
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
