use anchor_lang::prelude::*;

pub const SEED_CONFIG: &[u8] = b"config";
pub const SEED_EPOCH: &[u8] = b"epoch";
pub const SEED_ESCROW: &[u8] = b"escrow";
pub const SEED_BET: &[u8] = b"bet";

/// Most units a single `place_bet` may add. Each unit is one $1 buy-in.
pub const MAX_UNITS_PER_TX: u64 = 100;
/// Longest betting window in slots (about 4 minutes at 400 ms).
pub const MAX_BETTING_SLOTS: u64 = 600;
/// Furthest ahead a scheduled live end may be.
pub const MAX_LIVE_END_AHEAD_SECS: i64 = 3_600;
/// Longest refund timeout an operator may configure (one week).
pub const MAX_SETTLE_TIMEOUT_SECS: i64 = 7 * 24 * 3_600;
pub const NO_LEAK: u32 = u32::MAX;

/// One per operator: the PDA is `["config", authority]`, so nobody else can
/// create or front-run the arena's config.
#[account]
#[derive(InitSpace)]
pub struct Config {
    /// Ops key: opens, closes, resolves and aborts epochs; records fees.
    pub authority: Pubkey,
    /// Co-signs every `place_bet` after the API checked the wallet's signed
    /// 18+/Terms acceptance (decision 2). Also pays the Bet rent.
    pub compliance: Pubkey,
    /// Pre-funded SOL wallet that signs `settle_bet` pushes.
    pub payout: Pubkey,
    /// Receive-only team treasury.
    pub treasury: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub decimals: u8,
    /// Buy-in per unit in micro-USD (1_000_000 = $1.00).
    pub min_buy_in_micro_usd: u64,
    /// Treasury share of collected fees in basis points.
    pub team_bps: u16,
    /// Seconds after the scheduled live end before anyone may crank refunds
    /// (decision 3).
    pub settle_timeout_secs: i64,
    /// Highest epoch number opened so far; numbers must increase.
    pub last_epoch: u64,
    pub bump: u8,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug, InitSpace)]
pub enum EpochStatus {
    Betting,
    Live,
    Resolved,
    Aborted,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, Debug, InitSpace)]
pub enum Side {
    Attacker,
    Defender,
}

impl Side {
    pub fn index(self) -> usize {
        match self {
            Side::Attacker => 0,
            Side::Defender => 1,
        }
    }

    pub fn seed(self) -> [u8; 1] {
        [self.index() as u8]
    }
}

#[account]
#[derive(InitSpace)]
pub struct Epoch {
    pub config: Pubkey,
    pub number: u64,
    /// The engine's epoch id (`epo_<ULID>`), ASCII, zero-padded.
    pub epoch_id: [u8; 32],
    pub status: EpochStatus,

    // Pricing, fixed at open (spec §9.4).
    pub p_twap_usd_e18: u128,
    pub twap_start: i64,
    pub twap_end: i64,
    /// blake3 of the canonical JSON sample series in the ops log.
    pub twap_samples_hash: [u8; 32],
    /// `ceil($buy-in × 10^decimals / P_twap)`, computed on-chain by jlbrk-fixed.
    pub escrow_per_unit: u64,

    // Timing.
    pub opened_at: i64,
    pub betting_end_slot: u64,
    pub closed_slot: u64,
    pub live_end_at: i64,
    /// `live_end_at + settle_timeout_secs`. Past it the epoch can only refund.
    pub settle_deadline: i64,

    // Bets.
    pub units: [u64; 2],
    pub escrowed: u64,
    pub open_bets: u32,

    // Outcome.
    /// `blake3("jlbrk-key-fp" || key)`, committed at `close_betting`.
    pub key_fingerprint: [u8; 32],
    pub winner: Option<Side>,
    pub report_hash: [u8; 32],
    pub transcript_hash: [u8; 32],
    pub t_leak_ms: u32,
    pub burned: u64,
    pub refunded: u64,

    // Fees and payout.
    pub fees_recorded: bool,
    pub fees_lamports: u64,
    pub team_lamports: u64,
    pub prize_lamports: u64,
    pub payout_hash: [u8; 32],
    pub payout_authorized: bool,
    pub paid_lamports: u64,
    pub paid_units: u64,

    pub bump: u8,
    pub escrow_bump: u8,
}

/// One per (epoch, wallet, side). Open = an unsettled claim: `settle_bet`
/// pays and closes it in one step, so a repeat fails on-chain.
#[account]
#[derive(InitSpace)]
pub struct Bet {
    pub epoch: Pubkey,
    pub wallet: Pubkey,
    pub side: Side,
    pub units: u64,
    pub escrowed: u64,
    /// Who fronted the rent (the compliance co-signer); it gets it back.
    pub rent_payer: Pubkey,
    pub bump: u8,
}
