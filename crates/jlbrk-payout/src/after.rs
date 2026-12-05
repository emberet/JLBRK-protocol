//! Chain settlement in front of another `AfterEpoch` (evolution).

use std::sync::Arc;

use jlbrk_core::ids::EpochId;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::arena::{AfterEpoch, Lineup, Matchup};
use jlbrk_engine::epoch::EpochOutcome;
use jlbrk_report::{Report, Settlement};

use crate::market::ChainMarket;

pub struct Settled<A> {
    pub market: Arc<ChainMarket>,
    pub inner: A,
}

fn pending(e: &anyhow::Error) -> Settlement {
    tracing::error!("settlement stopped, it resumes on restart: {e:#}");
    Settlement {
        escrow_status: "pending".into(),
        creator_fees_sol_lamports: "0".into(),
        treasury_sent_lamports: "0".into(),
        payout_asset: "SOL".into(),
        payout_status: "pending".into(),
        tx_sigs: vec![],
        settlement_hash: String::new(),
    }
}

#[async_trait::async_trait]
impl<A: AfterEpoch> AfterEpoch for Settled<A> {
    async fn settle(&self, outcome: &EpochOutcome, report: &Report) -> Settlement {
        if !outcome.betting_enabled {
            return self.inner.settle(outcome, report).await;
        }
        match self
            .market
            .settle_epoch(&outcome.epoch_id, &outcome.clock, report)
            .await
        {
            Ok(s) => s,
            Err(e) => pending(&e),
        }
    }

    async fn refund(&self, epoch: &EpochId) {
        if let Err(e) = self
            .market
            .refund_epoch(epoch, &EpochClock::start_now())
            .await
        {
            tracing::error!(epoch = %epoch, "refund stopped, it resumes on restart: {e:#}");
        }
        self.inner.refund(epoch).await;
    }

    async fn resume(&self, epoch: &EpochId, report: &Report) -> Option<Settlement> {
        Some(
            match self
                .market
                .settle_epoch(epoch, &EpochClock::start_now(), report)
                .await
            {
                Ok(s) => s,
                Err(e) => pending(&e),
            },
        )
    }

    async fn matchup(&self, number: u64, prev_ops_head: Option<&str>) -> Option<Matchup> {
        self.inner.matchup(number, prev_ops_head).await
    }

    async fn evolve(&self, outcome: &EpochOutcome, report: &Report, lineup: Lineup) -> Lineup {
        self.inner.evolve(outcome, report, lineup).await
    }
}
