use anchor_lang::prelude::*;

use crate::state::Side;

#[event]
pub struct ConfigChanged {
    pub config: Pubkey,
    pub compliance: Pubkey,
    pub payout: Pubkey,
    pub treasury: Pubkey,
    pub min_buy_in_micro_usd: u64,
    pub team_bps: u16,
    pub settle_timeout_secs: i64,
}

#[event]
pub struct EpochOpened {
    pub epoch: Pubkey,
    pub number: u64,
    pub p_twap_usd_e18: u128,
    pub escrow_per_unit: u64,
    pub betting_end_slot: u64,
    pub settle_deadline: i64,
}

#[event]
pub struct BetEscrowed {
    pub epoch: Pubkey,
    pub wallet: Pubkey,
    pub side: Side,
    pub units: u64,
    pub amount: u64,
    pub total_units: u64,
}

#[event]
pub struct BettingClosed {
    pub epoch: Pubkey,
    pub units: [u64; 2],
    pub escrowed: u64,
    pub key_fingerprint: [u8; 32],
}

#[event]
pub struct OutcomePosted {
    pub epoch: Pubkey,
    pub winner: Side,
    pub report_hash: [u8; 32],
    pub transcript_hash: [u8; 32],
    pub t_leak_ms: u32,
    pub burned: u64,
}

#[event]
pub struct EpochAborted {
    pub epoch: Pubkey,
    /// True when it was aborted by passing its settle deadline.
    pub expired: bool,
}

#[event]
pub struct BetRefunded {
    pub epoch: Pubkey,
    pub wallet: Pubkey,
    pub side: Side,
    pub amount: u64,
}

#[event]
pub struct FeesRecorded {
    pub epoch: Pubkey,
    pub collected_lamports: u64,
    pub team_lamports: u64,
    pub prize_lamports: u64,
}

#[event]
pub struct PayoutAuthorized {
    pub epoch: Pubkey,
    pub payout_hash: [u8; 32],
}

#[event]
pub struct BetSettled {
    pub epoch: Pubkey,
    pub wallet: Pubkey,
    pub side: Side,
    pub units: u64,
    pub lamports: u64,
}
