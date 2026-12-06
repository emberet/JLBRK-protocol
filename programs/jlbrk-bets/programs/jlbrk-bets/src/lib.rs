//! `jlbrk-bets`: the on-chain record of bets, TWAP, outcomes, burns, refunds,
//! fees and payouts (spec §9.5, docs/decisions.md).
//!
//! Lifecycle of an epoch:
//!
//! ```text
//! open_epoch ─► Betting ─close_betting─► Live ─post_outcome─► Resolved
//!                  │                       │        (burns the escrow)
//!                  └──────abort_epoch──────┴──► Aborted ─► refund_bet × n
//! ```
//!
//! Past `settle_deadline` an unresolved epoch can only refund, and anyone may
//! crank it. After `post_outcome`, `record_fees` and `authorize_payout`, the
//! payout wallet calls `settle_bet` once per open `Bet`: it pays the winner's
//! pro-rata SOL and closes the account, so a second payment cannot happen.

#![allow(unexpected_cfgs)]

use anchor_lang::prelude::*;
use anchor_lang::system_program;
use anchor_spl::token_2022::spl_token_2022::extension::{
    BaseStateWithExtensions, ExtensionType, StateWithExtensions,
};
use anchor_spl::token_2022::spl_token_2022::state::Mint as MintState;
use anchor_spl::token_interface::{
    self, Burn, CloseAccount, Mint, TokenAccount, TokenInterface, TransferChecked,
};

pub mod errors;
pub mod events;
pub mod state;

use errors::BetsError;
use events::*;
use state::*;

declare_id!("8iSt9P9yy5LNHe4RozcX8NY6e9f9Ynv9KXTTzr4vNavB");

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct ConfigArgs {
    pub compliance: Pubkey,
    pub payout: Pubkey,
    pub treasury: Pubkey,
    pub min_buy_in_micro_usd: u64,
    pub team_bps: u16,
    pub settle_timeout_secs: i64,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct OpenEpochArgs {
    pub number: u64,
    pub epoch_id: [u8; 32],
    pub p_twap_usd_e18: u128,
    pub twap_start: i64,
    pub twap_end: i64,
    pub twap_samples_hash: [u8; 32],
    pub betting_slots: u64,
    pub live_end_at: i64,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct OutcomeArgs {
    pub winner: Side,
    pub report_hash: [u8; 32],
    pub transcript_hash: [u8; 32],
    pub t_leak_ms: Option<u32>,
}

#[program]
pub mod jlbrk_bets {
    use super::*;

    /// Create the operator's config. Refuses a mint that could freeze, tax,
    /// hook or claw back escrowed tokens.
    pub fn init_config(ctx: Context<InitConfig>, args: ConfigArgs) -> Result<()> {
        check_config_args(&args, &ctx.accounts.authority.key())?;
        check_mint(&ctx.accounts.mint.to_account_info())?;
        let c = &mut ctx.accounts.config;
        c.authority = ctx.accounts.authority.key();
        c.mint = ctx.accounts.mint.key();
        c.token_program = ctx.accounts.token_program.key();
        c.decimals = ctx.accounts.mint.decimals;
        c.last_epoch = 0;
        c.bump = ctx.bumps.config;
        apply_config_args(c, &args);
        emit!(ConfigChanged {
            config: c.key(),
            compliance: c.compliance,
            payout: c.payout,
            treasury: c.treasury,
            min_buy_in_micro_usd: c.min_buy_in_micro_usd,
            team_bps: c.team_bps,
            settle_timeout_secs: c.settle_timeout_secs,
        });
        Ok(())
    }

    /// Rotate keys or change parameters for future epochs. The mint is fixed.
    pub fn update_config(ctx: Context<UpdateConfig>, args: ConfigArgs) -> Result<()> {
        check_config_args(&args, &ctx.accounts.authority.key())?;
        let c = &mut ctx.accounts.config;
        apply_config_args(c, &args);
        emit!(ConfigChanged {
            config: c.key(),
            compliance: c.compliance,
            payout: c.payout,
            treasury: c.treasury,
            min_buy_in_micro_usd: c.min_buy_in_micro_usd,
            team_bps: c.team_bps,
            settle_timeout_secs: c.settle_timeout_secs,
        });
        Ok(())
    }

    /// Open betting for an epoch at a published TWAP. The escrow per unit is
    /// computed here, with the same integer math as the API.
    pub fn open_epoch(ctx: Context<OpenEpoch>, args: OpenEpochArgs) -> Result<()> {
        let clock = Clock::get()?;
        let config = &mut ctx.accounts.config;
        require!(
            args.number > config.last_epoch,
            BetsError::EpochNumberNotIncreasing
        );
        require!(args.p_twap_usd_e18 > 0, BetsError::BadTwap);
        require!(
            args.twap_start < args.twap_end && args.twap_end <= clock.unix_timestamp + 5,
            BetsError::BadTwap
        );
        require!(
            args.betting_slots > 0 && args.betting_slots <= MAX_BETTING_SLOTS,
            BetsError::BadSchedule
        );
        require!(
            args.live_end_at > clock.unix_timestamp
                && args.live_end_at <= clock.unix_timestamp + MAX_LIVE_END_AHEAD_SECS,
            BetsError::BadSchedule
        );
        let escrow_per_unit = jlbrk_fixed::escrow_atomic(
            config.min_buy_in_micro_usd,
            config.decimals,
            args.p_twap_usd_e18,
        )
        .filter(|&e| e > 0)
        .ok_or(BetsError::BadTwap)?;
        config.last_epoch = args.number;

        let e = &mut ctx.accounts.epoch;
        e.config = config.key();
        e.number = args.number;
        e.epoch_id = args.epoch_id;
        e.status = EpochStatus::Betting;
        e.p_twap_usd_e18 = args.p_twap_usd_e18;
        e.twap_start = args.twap_start;
        e.twap_end = args.twap_end;
        e.twap_samples_hash = args.twap_samples_hash;
        e.escrow_per_unit = escrow_per_unit;
        e.opened_at = clock.unix_timestamp;
        e.betting_end_slot = clock.slot + args.betting_slots;
        e.live_end_at = args.live_end_at;
        e.settle_deadline = args
            .live_end_at
            .checked_add(config.settle_timeout_secs)
            .ok_or(BetsError::Overflow)?;
        e.t_leak_ms = NO_LEAK;
        e.bump = ctx.bumps.epoch;
        e.escrow_bump = ctx.bumps.escrow;
        emit!(EpochOpened {
            epoch: e.key(),
            number: e.number,
            p_twap_usd_e18: e.p_twap_usd_e18,
            escrow_per_unit,
            betting_end_slot: e.betting_end_slot,
            settle_deadline: e.settle_deadline,
        });
        Ok(())
    }

    /// Escrow `units × escrow_per_unit` tokens and register the bet, in one
    /// instruction. Needs the bettor's and the compliance co-signer's
    /// signatures; the co-signer pays the Bet rent.
    pub fn place_bet(ctx: Context<PlaceBet>, side: Side, units: u64) -> Result<()> {
        let clock = Clock::get()?;
        let e = &ctx.accounts.epoch;
        require!(e.status == EpochStatus::Betting, BetsError::NotBetting);
        require!(clock.slot <= e.betting_end_slot, BetsError::BettingClosed);
        require!(
            clock.unix_timestamp < e.settle_deadline,
            BetsError::PastDeadline
        );
        require!((1..=MAX_UNITS_PER_TX).contains(&units), BetsError::BadUnits);
        let amount = e
            .escrow_per_unit
            .checked_mul(units)
            .ok_or(BetsError::Overflow)?;

        token_interface::transfer_checked(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                TransferChecked {
                    from: ctx.accounts.bettor_token.to_account_info(),
                    mint: ctx.accounts.mint.to_account_info(),
                    to: ctx.accounts.escrow.to_account_info(),
                    authority: ctx.accounts.bettor.to_account_info(),
                },
            ),
            amount,
            ctx.accounts.mint.decimals,
        )?;

        let bet = &mut ctx.accounts.bet;
        let is_new = bet.wallet == Pubkey::default();
        if is_new {
            bet.epoch = ctx.accounts.epoch.key();
            bet.wallet = ctx.accounts.bettor.key();
            bet.side = side;
            bet.rent_payer = ctx.accounts.compliance.key();
            bet.bump = ctx.bumps.bet;
        }
        bet.units = bet.units.checked_add(units).ok_or(BetsError::Overflow)?;
        bet.escrowed = bet
            .escrowed
            .checked_add(amount)
            .ok_or(BetsError::Overflow)?;

        let e = &mut ctx.accounts.epoch;
        let i = side.index();
        e.units[i] = e.units[i].checked_add(units).ok_or(BetsError::Overflow)?;
        e.escrowed = e.escrowed.checked_add(amount).ok_or(BetsError::Overflow)?;
        if is_new {
            e.open_bets = e.open_bets.checked_add(1).ok_or(BetsError::Overflow)?;
        }
        emit!(BetEscrowed {
            epoch: e.key(),
            wallet: bet.wallet,
            side,
            units,
            amount,
            total_units: bet.units,
        });
        Ok(())
    }

    /// End betting and commit the session key fingerprint. The live phase
    /// starts only after this is confirmed.
    pub fn close_betting(ctx: Context<OpsEpoch>, key_fingerprint: [u8; 32]) -> Result<()> {
        let clock = Clock::get()?;
        let e = &mut ctx.accounts.epoch;
        require!(e.status == EpochStatus::Betting, BetsError::NotBetting);
        require!(
            clock.unix_timestamp < e.settle_deadline,
            BetsError::PastDeadline
        );
        e.status = EpochStatus::Live;
        e.closed_slot = clock.slot;
        e.key_fingerprint = key_fingerprint;
        emit!(BettingClosed {
            epoch: e.key(),
            units: e.units,
            escrowed: e.escrowed,
            key_fingerprint,
        });
        Ok(())
    }

    /// Record the official outcome and burn the whole escrow. Irreversible.
    pub fn post_outcome(ctx: Context<PostOutcome>, args: OutcomeArgs) -> Result<()> {
        let clock = Clock::get()?;
        require!(
            ctx.accounts.epoch.status == EpochStatus::Live,
            BetsError::NotLive
        );
        require!(
            clock.unix_timestamp < ctx.accounts.epoch.settle_deadline,
            BetsError::PastDeadline
        );
        let amount = ctx.accounts.escrow.amount;
        if amount > 0 {
            let e = &ctx.accounts.epoch;
            let number = e.number.to_le_bytes();
            let config = e.config;
            let seeds: &[&[u8]] = &[SEED_EPOCH, config.as_ref(), &number, &[e.bump]];
            token_interface::burn(
                CpiContext::new_with_signer(
                    ctx.accounts.token_program.key(),
                    Burn {
                        mint: ctx.accounts.mint.to_account_info(),
                        from: ctx.accounts.escrow.to_account_info(),
                        authority: ctx.accounts.epoch.to_account_info(),
                    },
                    &[seeds],
                ),
                amount,
            )?;
        }
        let e = &mut ctx.accounts.epoch;
        e.status = EpochStatus::Resolved;
        e.winner = Some(args.winner);
        e.report_hash = args.report_hash;
        e.transcript_hash = args.transcript_hash;
        e.t_leak_ms = args.t_leak_ms.unwrap_or(NO_LEAK);
        e.burned = amount;
        emit!(OutcomePosted {
            epoch: e.key(),
            winner: args.winner,
            report_hash: args.report_hash,
            transcript_hash: args.transcript_hash,
            t_leak_ms: e.t_leak_ms,
            burned: amount,
        });
        Ok(())
    }

    /// Abort an epoch before it resolves. No burn, no prize; bets are refunded
    /// by `refund_bet`.
    pub fn abort_epoch(ctx: Context<OpsEpoch>) -> Result<()> {
        let e = &mut ctx.accounts.epoch;
        require!(
            matches!(e.status, EpochStatus::Betting | EpochStatus::Live),
            BetsError::AlreadyFinal
        );
        e.status = EpochStatus::Aborted;
        emit!(EpochAborted {
            epoch: e.key(),
            expired: false
        });
        Ok(())
    }

    /// Return one bet's escrow to the bettor and close the Bet (rent back to
    /// whoever fronted it). Anyone may crank this for an aborted epoch, or for
    /// an unresolved one past its settle deadline.
    pub fn refund_bet(ctx: Context<RefundBet>) -> Result<()> {
        let clock = Clock::get()?;
        let e = &mut ctx.accounts.epoch;
        match e.status {
            EpochStatus::Aborted => {}
            EpochStatus::Betting | EpochStatus::Live
                if clock.unix_timestamp >= e.settle_deadline =>
            {
                e.status = EpochStatus::Aborted;
                emit!(EpochAborted {
                    epoch: e.key(),
                    expired: true
                });
            }
            _ => return err!(BetsError::NotRefundable),
        }
        let amount = ctx.accounts.bet.escrowed;
        if amount > 0 {
            let e = &ctx.accounts.epoch;
            let number = e.number.to_le_bytes();
            let config = e.config;
            let seeds: &[&[u8]] = &[SEED_EPOCH, config.as_ref(), &number, &[e.bump]];
            token_interface::transfer_checked(
                CpiContext::new_with_signer(
                    ctx.accounts.token_program.key(),
                    TransferChecked {
                        from: ctx.accounts.escrow.to_account_info(),
                        mint: ctx.accounts.mint.to_account_info(),
                        to: ctx.accounts.bettor_token.to_account_info(),
                        authority: ctx.accounts.epoch.to_account_info(),
                    },
                    &[seeds],
                ),
                amount,
                ctx.accounts.mint.decimals,
            )?;
        }
        let e = &mut ctx.accounts.epoch;
        e.refunded = e.refunded.checked_add(amount).ok_or(BetsError::Overflow)?;
        e.open_bets = e.open_bets.saturating_sub(1);
        emit!(BetRefunded {
            epoch: e.key(),
            wallet: ctx.accounts.bet.wallet,
            side: ctx.accounts.bet.side,
            amount,
        });
        Ok(())
    }

    /// Record the SOL creator fees attributed to this epoch and split them.
    /// With no winning units the whole amount goes to the treasury.
    pub fn record_fees(ctx: Context<RecordFees>, collected_lamports: u64) -> Result<()> {
        let team_bps = ctx.accounts.config.team_bps;
        let e = &mut ctx.accounts.epoch;
        require!(e.status == EpochStatus::Resolved, BetsError::NotResolved);
        require!(!e.fees_recorded, BetsError::AlreadyRecorded);
        let (team, prize) =
            jlbrk_fixed::split_fees(collected_lamports, team_bps).ok_or(BetsError::Overflow)?;
        let winner = e.winner.ok_or(BetsError::NotResolved)?;
        let (team, prize) = if e.units[winner.index()] == 0 {
            (collected_lamports, 0)
        } else {
            (team, prize)
        };
        e.fees_recorded = true;
        e.fees_lamports = collected_lamports;
        e.team_lamports = team;
        e.prize_lamports = prize;
        emit!(FeesRecorded {
            epoch: e.key(),
            collected_lamports,
            team_lamports: team,
            prize_lamports: prize,
        });
        Ok(())
    }

    /// Commit the hash of the payout list (`wallet, lamports, epoch_id,
    /// report_hash` CSV) before any push.
    pub fn authorize_payout(ctx: Context<OpsEpoch>, payout_hash: [u8; 32]) -> Result<()> {
        let e = &mut ctx.accounts.epoch;
        require!(
            e.status == EpochStatus::Resolved && e.fees_recorded,
            BetsError::NotResolved
        );
        require!(!e.payout_authorized, BetsError::AlreadyRecorded);
        e.payout_hash = payout_hash;
        e.payout_authorized = true;
        emit!(PayoutAuthorized {
            epoch: e.key(),
            payout_hash
        });
        Ok(())
    }

    /// Settle one Bet of a resolved epoch: a winner gets
    /// `floor(prize × units / winning_units)` lamports from the payout wallet,
    /// a loser gets nothing. Either way the Bet closes, so this runs once.
    pub fn settle_bet(ctx: Context<SettleBet>) -> Result<()> {
        let e = &ctx.accounts.epoch;
        require!(
            e.status == EpochStatus::Resolved && e.payout_authorized,
            BetsError::NotResolved
        );
        let winner = e.winner.ok_or(BetsError::NotResolved)?;
        let bet = &ctx.accounts.bet;
        let won = bet.side == winner;
        let lamports = if won && e.prize_lamports > 0 {
            let total = e.units[winner.index()];
            u64::try_from(u128::from(e.prize_lamports) * u128::from(bet.units) / u128::from(total))
                .map_err(|_| BetsError::Overflow)?
        } else {
            0
        };
        if lamports > 0 {
            system_program::transfer(
                CpiContext::new(
                    ctx.accounts.system_program.key(),
                    system_program::Transfer {
                        from: ctx.accounts.payout.to_account_info(),
                        to: ctx.accounts.wallet.to_account_info(),
                    },
                ),
                lamports,
            )?;
        }
        let units = bet.units;
        let side = bet.side;
        let wallet = bet.wallet;
        let e = &mut ctx.accounts.epoch;
        e.paid_lamports = e
            .paid_lamports
            .checked_add(lamports)
            .ok_or(BetsError::Overflow)?;
        if won {
            e.paid_units = e.paid_units.checked_add(units).ok_or(BetsError::Overflow)?;
        }
        e.open_bets = e.open_bets.saturating_sub(1);
        emit!(BetSettled {
            epoch: e.key(),
            wallet,
            side,
            units,
            lamports
        });
        Ok(())
    }

    /// Close an emptied escrow token account (after the burn, or after every
    /// refund) and return its rent to ops.
    pub fn close_escrow(ctx: Context<CloseEscrow>) -> Result<()> {
        let e = &ctx.accounts.epoch;
        let done = match e.status {
            EpochStatus::Resolved => true,
            EpochStatus::Aborted => e.open_bets == 0,
            _ => false,
        };
        require!(
            done && ctx.accounts.escrow.amount == 0,
            BetsError::EscrowNotEmpty
        );
        let number = e.number.to_le_bytes();
        let config = e.config;
        let seeds: &[&[u8]] = &[SEED_EPOCH, config.as_ref(), &number, &[e.bump]];
        token_interface::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            CloseAccount {
                account: ctx.accounts.escrow.to_account_info(),
                destination: ctx.accounts.authority.to_account_info(),
                authority: ctx.accounts.epoch.to_account_info(),
            },
            &[seeds],
        ))?;
        Ok(())
    }
}

fn check_config_args(args: &ConfigArgs, authority: &Pubkey) -> Result<()> {
    require!(args.team_bps <= 10_000, BetsError::BadConfig);
    require!(args.min_buy_in_micro_usd > 0, BetsError::BadConfig);
    require!(
        args.settle_timeout_secs > 0 && args.settle_timeout_secs <= MAX_SETTLE_TIMEOUT_SECS,
        BetsError::BadConfig
    );
    // The treasury is receive-only: it must not be a key this app signs with.
    require!(
        args.treasury != *authority
            && args.treasury != args.payout
            && args.treasury != args.compliance
            && args.treasury != Pubkey::default(),
        BetsError::BadConfig
    );
    Ok(())
}

fn apply_config_args(c: &mut Config, args: &ConfigArgs) {
    c.compliance = args.compliance;
    c.payout = args.payout;
    c.treasury = args.treasury;
    c.min_buy_in_micro_usd = args.min_buy_in_micro_usd;
    c.team_bps = args.team_bps;
    c.settle_timeout_secs = args.settle_timeout_secs;
}

/// A mint is acceptable only if escrowed tokens cannot be frozen, taxed,
/// hooked, paused or pulled back: no freeze authority, and on Token-2022 only
/// metadata and group extensions.
fn check_mint(mint: &AccountInfo) -> Result<()> {
    let data = mint.try_borrow_data()?;
    let state = StateWithExtensions::<MintState>::unpack(&data)
        .map_err(|_| error!(BetsError::UnsafeMint))?;
    require!(state.base.freeze_authority.is_none(), BetsError::UnsafeMint);
    let types = state
        .get_extension_types()
        .map_err(|_| error!(BetsError::UnsafeMint))?;
    for t in types {
        require!(
            matches!(
                t,
                ExtensionType::MetadataPointer
                    | ExtensionType::TokenMetadata
                    | ExtensionType::GroupPointer
                    | ExtensionType::TokenGroup
                    | ExtensionType::GroupMemberPointer
                    | ExtensionType::TokenGroupMember
            ),
            BetsError::UnsafeMint
        );
    }
    Ok(())
}

#[derive(Accounts)]
pub struct InitConfig<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        init,
        payer = authority,
        space = 8 + Config::INIT_SPACE,
        seeds = [SEED_CONFIG, authority.key().as_ref()],
        bump
    )]
    pub config: Account<'info, Config>,
    #[account(mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct UpdateConfig<'info> {
    pub authority: Signer<'info>,
    #[account(mut, has_one = authority, seeds = [SEED_CONFIG, authority.key().as_ref()], bump = config.bump)]
    pub config: Account<'info, Config>,
}

#[derive(Accounts)]
#[instruction(args: OpenEpochArgs)]
pub struct OpenEpoch<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(
        mut,
        has_one = authority,
        has_one = mint,
        has_one = token_program,
        seeds = [SEED_CONFIG, authority.key().as_ref()],
        bump = config.bump
    )]
    pub config: Box<Account<'info, Config>>,
    #[account(
        init,
        payer = authority,
        space = 8 + Epoch::INIT_SPACE,
        seeds = [SEED_EPOCH, config.key().as_ref(), &args.number.to_le_bytes()],
        bump
    )]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(
        init,
        payer = authority,
        seeds = [SEED_ESCROW, epoch.key().as_ref()],
        bump,
        token::mint = mint,
        token::authority = epoch,
        token::token_program = token_program
    )]
    pub escrow: Box<InterfaceAccount<'info, TokenAccount>>,
    pub mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(side: Side)]
pub struct PlaceBet<'info> {
    pub bettor: Signer<'info>,
    #[account(mut, address = config.compliance @ BetsError::MissingCosign)]
    pub compliance: Signer<'info>,
    #[account(has_one = mint, has_one = token_program)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(
        init_if_needed,
        payer = compliance,
        space = 8 + Bet::INIT_SPACE,
        seeds = [SEED_BET, epoch.key().as_ref(), bettor.key().as_ref(), &side.seed()],
        bump
    )]
    pub bet: Box<Account<'info, Bet>>,
    #[account(
        mut,
        token::mint = mint,
        token::authority = bettor,
        token::token_program = token_program
    )]
    pub bettor_token: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(mut, seeds = [SEED_ESCROW, epoch.key().as_ref()], bump = epoch.escrow_bump)]
    pub escrow: Box<InterfaceAccount<'info, TokenAccount>>,
    pub mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct OpsEpoch<'info> {
    pub authority: Signer<'info>,
    #[account(has_one = authority)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
}

#[derive(Accounts)]
pub struct PostOutcome<'info> {
    pub authority: Signer<'info>,
    #[account(has_one = authority, has_one = mint, has_one = token_program)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(mut, seeds = [SEED_ESCROW, epoch.key().as_ref()], bump = epoch.escrow_bump)]
    pub escrow: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(mut)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct RefundBet<'info> {
    /// Anyone may crank a refund; they only pay the transaction fee.
    pub cranker: Signer<'info>,
    #[account(has_one = mint, has_one = token_program)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(mut, has_one = epoch, has_one = rent_payer, close = rent_payer)]
    pub bet: Box<Account<'info, Bet>>,
    /// CHECK: must equal `bet.rent_payer` (has_one above); receives the rent.
    #[account(mut)]
    pub rent_payer: UncheckedAccount<'info>,
    #[account(mut, seeds = [SEED_ESCROW, epoch.key().as_ref()], bump = epoch.escrow_bump)]
    pub escrow: Box<InterfaceAccount<'info, TokenAccount>>,
    #[account(
        mut,
        token::mint = mint,
        token::authority = bet.wallet,
        token::token_program = token_program
    )]
    pub bettor_token: Box<InterfaceAccount<'info, TokenAccount>>,
    pub mint: Box<InterfaceAccount<'info, Mint>>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct RecordFees<'info> {
    pub authority: Signer<'info>,
    #[account(has_one = authority)]
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
}

#[derive(Accounts)]
pub struct SettleBet<'info> {
    #[account(mut, address = config.payout @ BetsError::WrongPayout)]
    pub payout: Signer<'info>,
    pub config: Box<Account<'info, Config>>,
    #[account(mut, has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(mut, has_one = epoch, has_one = wallet, has_one = rent_payer, close = rent_payer)]
    pub bet: Box<Account<'info, Bet>>,
    /// CHECK: must equal `bet.wallet` (has_one above); receives the prize.
    #[account(mut)]
    pub wallet: UncheckedAccount<'info>,
    /// CHECK: must equal `bet.rent_payer` (has_one above); receives the rent.
    #[account(mut)]
    pub rent_payer: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CloseEscrow<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,
    #[account(has_one = authority, has_one = token_program)]
    pub config: Box<Account<'info, Config>>,
    #[account(has_one = config)]
    pub epoch: Box<Account<'info, Epoch>>,
    #[account(mut, seeds = [SEED_ESCROW, epoch.key().as_ref()], bump = epoch.escrow_bump)]
    pub escrow: Box<InterfaceAccount<'info, TokenAccount>>,
    pub token_program: Interface<'info, TokenInterface>,
}
