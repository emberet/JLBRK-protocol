//! The betting market an epoch talks to before its live phase (spec §9.4,
//! §9.5): price the buy-in from a TWAP and open betting on-chain, then close
//! betting with the key fingerprint committed. Settlement after the match goes
//! through `arena::AfterEpoch`. `jlbrk-payout` implements both on Solana.

use jlbrk_core::event::TwapComputed;
use jlbrk_core::ids::EpochId;
use jlbrk_core::time::EpochClock;

#[derive(Clone, Debug)]
pub struct MarketOpen {
    pub twap: TwapComputed,
    pub escrow_atomic_per_unit: u64,
    pub tx_sig: String,
}

#[derive(Clone, Debug, Default)]
pub struct MarketClosed {
    pub units_attacker: u64,
    pub units_defender: u64,
    pub wallets: u64,
    pub tx_sig: String,
}

#[async_trait::async_trait]
pub trait Market: Send + Sync {
    /// Compute the TWAP and open the epoch for bets. An error means the epoch
    /// does not open (spec §9.4) and is aborted before the match.
    async fn open(
        &self,
        epoch: &EpochId,
        clock: &EpochClock,
        number: u64,
        betting_ms: u64,
        live_end_unix: i64,
    ) -> Result<MarketOpen, String>;

    /// Close betting and commit the key fingerprint; returns once confirmed.
    async fn close(
        &self,
        epoch: &EpochId,
        number: u64,
        key_fingerprint: &str,
    ) -> Result<MarketClosed, String>;
}
