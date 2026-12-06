use anchor_lang::prelude::*;

#[error_code]
pub enum BetsError {
    #[msg("Config values are out of range, or the treasury is a signing key")]
    BadConfig,
    #[msg("Mint has a freeze authority or an extension that could move or lock escrow")]
    UnsafeMint,
    #[msg("Epoch numbers must increase")]
    EpochNumberNotIncreasing,
    #[msg("TWAP is zero, out of order, in the future, or gives a zero escrow")]
    BadTwap,
    #[msg("Betting window or live end is out of range")]
    BadSchedule,
    #[msg("Epoch is not taking bets")]
    NotBetting,
    #[msg("The betting window has ended")]
    BettingClosed,
    #[msg("Units per bet must be between 1 and 100")]
    BadUnits,
    #[msg("place_bet needs the compliance co-signature")]
    MissingCosign,
    #[msg("Epoch is not live")]
    NotLive,
    #[msg("Epoch is past its settle deadline; it can only refund")]
    PastDeadline,
    #[msg("Epoch is already resolved or aborted")]
    AlreadyFinal,
    #[msg("Epoch is not aborted and not past its settle deadline")]
    NotRefundable,
    #[msg("Epoch is not resolved, or fees or payout are not recorded yet")]
    NotResolved,
    #[msg("Already recorded")]
    AlreadyRecorded,
    #[msg("Signer is not the configured payout wallet")]
    WrongPayout,
    #[msg("Escrow still holds tokens or bets are still open")]
    EscrowNotEmpty,
    #[msg("Arithmetic overflow")]
    Overflow,
}
