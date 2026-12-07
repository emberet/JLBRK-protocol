//! The per-epoch chain market and SOL payout layer (spec §9.4–§9.7).
//!
//! - `twap`: the pre-open price sampler and TWAP.
//! - `ledger`: pro-rata shares, the payout CSV and its hash.
//! - `market`: `ChainMarket`, the engine's `Market` on Solana, plus wallet
//!   bets, settlement (burn, fees, split, pushes, dust) and refunds.
//! - `after`: chain settlement in front of evolution (`AfterEpoch`).
//!
//! Exactly-once payout is enforced on-chain: `settle_bet` pays and closes the
//! Bet in one instruction. The fee split and the dust transfer are written
//! ahead (their signatures are stored before they are sent).

pub mod after;
pub mod ledger;
pub mod market;
pub mod twap;

pub use after::Settled;
pub use market::{BetError, ChainKeys, ChainMarket, Quote};
