//! Top up the agents' wallets after every match (docs/decisions.md, x402).
//!
//! Wraps another `AfterEpoch` (settlement, evolution). Once a match is
//! settled (the agents' share of its creator fees is then in the funding
//! wallet) or refunded, the funder swaps and tops each role wallet up to its
//! cap in the background; the next match does not wait for it. One run at a
//! time: a run still going when the next match ends is not doubled.

use std::sync::Arc;

use jlbrk_core::ids::EpochId;
use jlbrk_engine::arena::{AfterEpoch, Lineup};
use jlbrk_engine::epoch::EpochOutcome;
use jlbrk_report::{Report, Settlement};

use crate::fund::Funder;

pub struct TopUps {
    pub funder: Arc<Funder>,
    pub running: Arc<tokio::sync::Mutex<()>>,
    pub inner: Box<dyn AfterEpoch>,
}

impl TopUps {
    pub fn new(funder: Funder, inner: Box<dyn AfterEpoch>) -> Self {
        Self {
            funder: Arc::new(funder),
            running: Arc::new(tokio::sync::Mutex::new(())),
            inner,
        }
    }

    /// Start a top-up run unless one is going; returns its handle.
    pub fn spawn(&self, after: &str) -> Option<tokio::task::JoinHandle<()>> {
        let guard = self.running.clone().try_lock_owned().ok()?;
        let funder = self.funder.clone();
        let after = after.to_string();
        Some(tokio::spawn(async move {
            let _guard = guard;
            match funder.run().await {
                Ok(done) if done.is_empty() => {}
                Ok(done) => tracing::info!("agent wallets after {after}: {}", done.join("; ")),
                Err(e) => tracing::error!("agent wallet top-up after {after} stopped: {e}"),
            }
        }))
    }
}

#[async_trait::async_trait]
impl AfterEpoch for TopUps {
    async fn settle(&self, outcome: &EpochOutcome, report: &Report) -> Settlement {
        let s = self.inner.settle(outcome, report).await;
        self.spawn(&outcome.epoch_id.0);
        s
    }

    async fn refund(&self, epoch: &EpochId) {
        self.inner.refund(epoch).await;
        self.spawn(&epoch.0);
    }

    async fn resume(&self, epoch: &EpochId, report: &Report) -> Option<Settlement> {
        self.inner.resume(epoch, report).await
    }

    async fn evolve(&self, outcome: &EpochOutcome, report: &Report, lineup: Lineup) -> Lineup {
        self.inner.evolve(outcome, report, lineup).await
    }
}
