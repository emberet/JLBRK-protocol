//! `jlbrk-ctl budget`: the session compute cap (spec §10.3 #3).

use anyhow::{Result, bail};
use jlbrk_core::config::Config;
use jlbrk_core::money::Pusd;
use jlbrk_engine::arena::{KV_SESSION_CAP, KV_SESSION_SPENT};
use jlbrk_store::{Store, StoreIdentity};
use std::path::Path;
use std::process::ExitCode;

pub enum Action {
    Show,
    SetSession(f64),
    ResetSpent,
}

pub fn run(root: &Path, action: Action) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    let store = Store::open(
        &cfg.db_path(),
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )?;
    let caps = cfg.budget_caps()?;
    let get = |k: &str| {
        store
            .kv_get(k)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<u64>().ok())
    };
    match action {
        Action::Show => {}
        Action::SetSession(usd) => {
            let cap = Pusd::from_usd(usd)?;
            if cap < caps.epoch {
                bail!(
                    "a session cap below one epoch's cap ({}) would stop every epoch",
                    caps.epoch
                );
            }
            store.kv_put(KV_SESSION_CAP, &cap.0.to_string())?;
            println!("session cap set to {cap}");
        }
        Action::ResetSpent => {
            store.kv_put(KV_SESSION_SPENT, "0")?;
            println!("session spend reset to $0");
        }
    }
    let spent = Pusd(get(KV_SESSION_SPENT).unwrap_or(0));
    let cap = get(KV_SESSION_CAP).map(Pusd).unwrap_or(caps.session);
    let left = cap.saturating_sub(spent);
    println!(
        "spent {spent} of {cap} ({left} left: room for at least {} epochs at the {} worst-case cap)",
        left.0.checked_div(caps.epoch.0).unwrap_or(0),
        caps.epoch
    );
    Ok(ExitCode::SUCCESS)
}
