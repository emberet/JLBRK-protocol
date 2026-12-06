//! Agent wallets paying for open-model calls (docs/decisions.md, x402).

pub mod testseller;
pub mod venice;
pub mod wallet;
pub mod x402;

pub mod after;
pub mod fund;

use jlbrk_core::config::Config;
use jlbrk_core::secrets::Secret;
use std::sync::Arc;

/// The agent wallets for this cluster, when x402 is enabled and at least one
/// role wallet is loaded.
pub fn wallets_for(cfg: &Config) -> Result<Option<Arc<wallet::Wallets>>, String> {
    if !cfg.cluster.x402.enabled {
        return Ok(None);
    }
    let rpc = jlbrk_chain::rpc::Rpc::new(&cfg.rpc_url(), "confirmed");
    let w = wallet::Wallets::load(cfg, Box::new(wallet::CachedChain::new(rpc)))?;
    Ok((!w.roles().is_empty()).then(|| Arc::new(w)))
}

/// The arena's LLM client: Claude on the API key, open models on their
/// platforms, wallet-paid hosts through the agent wallets.
pub fn router(
    cfg: &Config,
    anthropic_key: Option<Secret>,
) -> Result<(jlbrk_llm::router::Built, Option<Arc<wallet::Wallets>>), String> {
    let wallets = wallets_for(cfg)?;
    let payer = wallets.clone().map(|w| w as Arc<dyn jlbrk_llm::Payer>);
    let built = jlbrk_llm::router::build_with_payer(cfg, anthropic_key, payer)
        .map_err(|e| e.to_string())?;
    Ok((built, wallets))
}
