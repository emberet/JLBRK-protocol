//! What each role may sign. An instruction that lists one of our keys as a
//! signer must be allowed for that key's role; instructions that do not ask
//! for our signature cannot move our SOL or tokens. Simulation-based spend
//! caps (`tx.rs`) back this up.
//!
//! The chain bridge is the main reason this exists: it is a Node process with
//! a large dependency tree, so nothing it returns is signed unchecked.

use std::collections::HashSet;

use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

use crate::keys::Role;
use crate::programs::{self, anchor_discriminator};

#[derive(Clone, Debug, Default)]
pub struct Destinations {
    /// Where ops may send SOL (the payout wallet; rehearsal wallets on devnet).
    pub ops: HashSet<Pubkey>,
    /// Where the creator may send SOL: the treasury and the payout wallet.
    pub creator: HashSet<Pubkey>,
    /// Where the payout wallet may send SOL directly: the treasury (dust).
    pub payout: HashSet<Pubkey>,
    /// USDC token accounts an agent wallet may pay (allowlisted x402 payees).
    pub agent_payees: HashSet<Pubkey>,
    /// USDC token accounts the funding wallet may top up (the role wallets).
    pub funding_targets: HashSet<Pubkey>,
}

#[derive(Clone, Debug)]
pub struct Guard {
    pub bets_program: Pubkey,
    pub destinations: Destinations,
    /// Rehearsal keys are refused outright on mainnet.
    pub allow_rehearsal: bool,
    /// The only token agent and funding wallets may move (the cluster's USDC).
    pub usdc_mint: Option<Pubkey>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GuardError {
    #[error("{role} may not sign instruction {index} (program {program}{what})")]
    NotAllowed {
        role: String,
        index: usize,
        program: Pubkey,
        what: String,
    },
    #[error("{role} may not send SOL to {to}")]
    Destination { role: String, to: Pubkey },
    #[error("rehearsal keys cannot sign on this cluster")]
    RehearsalRefused,
}

fn anchor_is(ix: &Instruction, names: &[&str]) -> bool {
    ix.data.len() >= 8
        && names
            .iter()
            .any(|n| ix.data[..8] == anchor_discriminator(n))
}

impl Guard {
    /// Check every instruction against the roles of the keys that will sign.
    pub fn check(&self, ixs: &[Instruction], signers: &[(Pubkey, Role)]) -> Result<(), GuardError> {
        if !self.allow_rehearsal && signers.iter().any(|(_, r)| matches!(r, Role::Rehearsal(_))) {
            return Err(GuardError::RehearsalRefused);
        }
        for (index, ix) in ixs.iter().enumerate() {
            for (key, role) in signers {
                let asked = ix.accounts.iter().any(|m| m.is_signer && m.pubkey == *key);
                if asked {
                    self.allowed(index, ix, key, role)?;
                }
            }
        }
        Ok(())
    }

    fn allowed(
        &self,
        index: usize,
        ix: &Instruction,
        key: &Pubkey,
        role: &Role,
    ) -> Result<(), GuardError> {
        if let Some((from, to, _)) = programs::as_transfer(ix) {
            if from != *key {
                return Err(self.refuse(index, ix, role, " as a non-sender"));
            }
            let ok = match role {
                Role::Ops => self.destinations.ops.contains(&to),
                Role::Creator => self.destinations.creator.contains(&to),
                Role::Payout => self.destinations.payout.contains(&to),
                Role::Rehearsal(_) => true,
                // Agents never send SOL.
                Role::Agent(_) => false,
                // Funding only wraps its own SOL for a swap.
                Role::Funding => {
                    to == programs::associated_token_address(key, &programs::WSOL, &programs::TOKEN)
                }
            };
            return if ok {
                Ok(())
            } else {
                Err(GuardError::Destination {
                    role: role.to_string(),
                    to,
                })
            };
        }
        // Token transfers by agent and funding wallets: the cluster's USDC
        // only, to allowlisted token accounts only.
        if let Some(t) = programs::as_transfer_checked(ix)
            && matches!(role, Role::Agent(_) | Role::Funding)
        {
            let mint_ok = self.usdc_mint == Some(t.mint);
            let dest_ok = match role {
                Role::Agent(_) => self.destinations.agent_payees.contains(&t.dest),
                _ => self.destinations.funding_targets.contains(&t.dest),
            };
            return if t.owner == *key && mint_ok && dest_ok {
                Ok(())
            } else {
                Err(self.refuse(index, ix, role, " (token transfer not allowed)"))
            };
        }
        // The creator may unwrap its own wrapped-SOL account into itself:
        // pump.fun pays AMM creator fees as WSOL, and only SOL in the creator
        // wallet counts toward an epoch's fees.
        if let Some((account, dest, owner)) = programs::as_close_account(ix)
            && matches!(role, Role::Creator)
        {
            let own_wsol =
                programs::associated_token_address(key, &programs::WSOL, &programs::TOKEN);
            return if owner == *key && dest == *key && account == own_wsol {
                Ok(())
            } else {
                Err(self.refuse(index, ix, role, " (close account not allowed)"))
            };
        }
        let p = ix.program_id;
        let ok = match role {
            Role::Ops => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    || p == self.bets_program
                    // A wallet's read-only Lighthouse assert in a bet it signed
                    // (crate::wallet_bet decides when one may name ops).
                    || (p == programs::LIGHTHOUSE
                        && ix.data.first().is_some_and(|t| {
                            crate::wallet_bet::LIGHTHOUSE_ASSERT_TAGS.contains(t)
                        }))
                    || (p == programs::ATA && matches!(ix.data.as_slice(), [] | [0] | [1]))
                    || (p == programs::PUMP && anchor_is(ix, &["create_v2", "sweep_creator_fee"]))
                    || (p == programs::PUMP_AMM && anchor_is(ix, &["sweep_creator_fee"]))
            }
            Role::Creator => p == programs::COMPUTE_BUDGET || p == programs::MEMO,
            Role::Agent(_) => p == programs::COMPUTE_BUDGET || p == programs::MEMO,
            Role::Funding => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    || p == programs::JUPITER
                    || (p == programs::ATA && matches!(ix.data.as_slice(), [] | [0] | [1]))
                    // SyncNative and CloseAccount (wrapping SOL for a swap).
                    || (p == programs::TOKEN && matches!(ix.data.as_slice(), [17] | [9]))
            }
            Role::Payout => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    || (p == self.bets_program && anchor_is(ix, &["settle_bet"]))
            }
            Role::Rehearsal(_) => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    // Creating accounts (the rehearsal test-USDC mint).
                    || p == programs::SYSTEM
                    || p == programs::ATA
                    || p == programs::TOKEN
                    || p == programs::TOKEN_2022
                    || (p == self.bets_program && anchor_is(ix, &["place_bet", "refund_bet"]))
                    || (p == programs::PUMP
                        && anchor_is(
                            ix,
                            &[
                                "create_v2",
                                "buy",
                                "sell",
                                "buy_v2",
                                "sell_v2",
                                "buy_v3",
                                "sell_v3",
                                "buy_exact_sol_in",
                                "buy_exact_quote_in_v2",
                                "buy_exact_quote_in_v3",
                            ],
                        ))
            }
        };
        if ok {
            Ok(())
        } else {
            Err(self.refuse(index, ix, role, ""))
        }
    }

    fn refuse(&self, index: usize, ix: &Instruction, role: &Role, what: &str) -> GuardError {
        let what = if ix.data.len() >= 8 && what.is_empty() {
            format!(", data {:02x?}", &ix.data[..8])
        } else {
            what.to_string()
        };
        GuardError::NotAllowed {
            role: role.to_string(),
            index,
            program: ix.program_id,
            what,
        }
    }
}

#[cfg(test)]
mod tests {
    use solana_instruction::AccountMeta;

    use super::*;

    fn guard() -> (Guard, Pubkey, Pubkey) {
        let (payout, treasury) = (Pubkey::new_unique(), Pubkey::new_unique());
        let mut d = Destinations::default();
        d.ops.insert(payout);
        d.creator.extend([payout, treasury]);
        d.payout.insert(treasury);
        (
            Guard {
                bets_program: Pubkey::new_unique(),
                destinations: d,
                allow_rehearsal: false,
                usdc_mint: None,
            },
            payout,
            treasury,
        )
    }

    #[test]
    fn the_creator_may_only_unwrap_its_own_wsol_into_itself() {
        let (g, _, treasury) = guard();
        let creator = Pubkey::new_unique();
        let own = programs::associated_token_address(&creator, &programs::WSOL, &programs::TOKEN);
        let close = |acct: Pubkey, dest: Pubkey| {
            programs::close_account(&programs::TOKEN, &acct, &dest, &creator)
        };
        let signers = [(creator, Role::Creator)];
        assert!(g.check(&[close(own, creator)], &signers).is_ok());
        // Not to anyone else, and not some other token account.
        assert!(g.check(&[close(own, treasury)], &signers).is_err());
        let other = Pubkey::new_unique();
        assert!(g.check(&[close(other, creator)], &signers).is_err());
        // No other role gets this rule.
        let ops = Pubkey::new_unique();
        let own_ops = programs::associated_token_address(&ops, &programs::WSOL, &programs::TOKEN);
        let ix = programs::close_account(&programs::TOKEN, &own_ops, &ops, &ops);
        assert!(g.check(&[ix], &[(ops, Role::Ops)]).is_err());
    }

    fn anchor_ix(program: Pubkey, name: &str, signer: Pubkey) -> Instruction {
        let mut data = anchor_discriminator(name).to_vec();
        data.extend_from_slice(&[0; 8]);
        Instruction {
            program_id: program,
            accounts: vec![AccountMeta::new(signer, true)],
            data,
        }
    }

    #[test]
    fn ops_cannot_be_made_to_buy_on_pump() {
        let (g, _, _) = guard();
        let ops = Pubkey::new_unique();
        let s = [(ops, Role::Ops)];
        assert!(
            g.check(&[anchor_ix(programs::PUMP, "create_v2", ops)], &s)
                .is_ok()
        );
        assert!(
            g.check(&[anchor_ix(programs::PUMP, "sweep_creator_fee", ops)], &s)
                .is_ok()
        );
        let e = g
            .check(&[anchor_ix(programs::PUMP, "buy", ops)], &s)
            .unwrap_err();
        assert!(matches!(e, GuardError::NotAllowed { index: 0, .. }), "{e}");
        assert!(
            g.check(&[anchor_ix(Pubkey::new_unique(), "create_v2", ops)], &s)
                .is_err()
        );
    }

    #[test]
    fn only_ops_may_co_sign_lighthouse_asserts() {
        let (g, _, _) = guard();
        let key = Pubkey::new_unique();
        let lh = |tag: u8| Instruction {
            program_id: programs::LIGHTHOUSE,
            accounts: vec![AccountMeta::new_readonly(key, true)],
            data: vec![tag, 0, 0],
        };
        assert!(g.check(&[lh(5)], &[(key, Role::Ops)]).is_ok());
        assert!(g.check(&[lh(0)], &[(key, Role::Ops)]).is_err());
        assert!(g.check(&[lh(16)], &[(key, Role::Ops)]).is_err());
        for role in [Role::Creator, Role::Payout, Role::Funding] {
            assert!(g.check(&[lh(5)], &[(key, role)]).is_err());
        }
    }

    #[test]
    fn sol_only_goes_where_each_role_may_send_it() {
        let (g, payout, treasury) = guard();
        let (ops, creator, pay) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let stranger = Pubkey::new_unique();
        assert!(
            g.check(
                &[programs::transfer(&creator, &treasury, 5)],
                &[(creator, Role::Creator)]
            )
            .is_ok()
        );
        assert!(
            g.check(
                &[programs::transfer(&creator, &payout, 5)],
                &[(creator, Role::Creator)]
            )
            .is_ok()
        );
        assert_eq!(
            g.check(
                &[programs::transfer(&creator, &stranger, 5)],
                &[(creator, Role::Creator)]
            ),
            Err(GuardError::Destination {
                role: "creator".into(),
                to: stranger
            })
        );
        assert!(
            g.check(&[programs::transfer(&ops, &payout, 5)], &[(ops, Role::Ops)])
                .is_ok()
        );
        assert!(
            g.check(
                &[programs::transfer(&ops, &treasury, 5)],
                &[(ops, Role::Ops)]
            )
            .is_err()
        );
        assert!(
            g.check(
                &[programs::transfer(&pay, &treasury, 5)],
                &[(pay, Role::Payout)]
            )
            .is_ok()
        );
        assert!(
            g.check(
                &[programs::transfer(&pay, &stranger, 5)],
                &[(pay, Role::Payout)]
            )
            .is_err()
        );
    }

    #[test]
    fn instructions_that_do_not_ask_for_our_signature_pass() {
        let (g, _, _) = guard();
        let ops = Pubkey::new_unique();
        // collect_creator_fee is permissionless: no signer at all.
        let ix = Instruction {
            program_id: programs::PUMP,
            accounts: vec![AccountMeta::new(Pubkey::new_unique(), false)],
            data: anchor_discriminator("collect_creator_fee").to_vec(),
        };
        assert!(g.check(&[ix], &[(ops, Role::Ops)]).is_ok());
    }

    #[test]
    fn payout_signs_settle_bet_only_and_rehearsal_keys_stay_off_mainnet() {
        let (g, _, _) = guard();
        let pay = Pubkey::new_unique();
        assert!(
            g.check(
                &[anchor_ix(g.bets_program, "settle_bet", pay)],
                &[(pay, Role::Payout)]
            )
            .is_ok()
        );
        assert!(
            g.check(
                &[anchor_ix(g.bets_program, "post_outcome", pay)],
                &[(pay, Role::Payout)]
            )
            .is_err()
        );
        let t = Pubkey::new_unique();
        assert_eq!(
            g.check(
                &[anchor_ix(programs::PUMP, "buy", t)],
                &[(t, Role::Rehearsal("t1".into()))]
            ),
            Err(GuardError::RehearsalRefused)
        );
        let g2 = Guard {
            allow_rehearsal: true,
            ..g
        };
        assert!(
            g2.check(
                &[anchor_ix(programs::PUMP, "buy", t)],
                &[(t, Role::Rehearsal("t1".into()))]
            )
            .is_ok()
        );
    }

    #[test]
    fn agent_wallets_pay_usdc_only_to_allowlisted_payees() {
        let (mut g, _, _) = guard();
        let usdc = Pubkey::new_unique();
        let other_mint = Pubkey::new_unique();
        g.usdc_mint = Some(usdc);
        let agent = Pubkey::new_unique();
        let from = programs::associated_token_address(&agent, &usdc, &programs::TOKEN);
        let seller = Pubkey::new_unique();
        let pay_to = programs::associated_token_address(&seller, &usdc, &programs::TOKEN);
        let stranger =
            programs::associated_token_address(&Pubkey::new_unique(), &usdc, &programs::TOKEN);
        g.destinations.agent_payees.insert(pay_to);
        let role = Role::Agent("attacker".into());
        let pay = |mint: &Pubkey, dest: &Pubkey| {
            programs::transfer_checked(&programs::TOKEN, &from, mint, dest, &agent, 2_000, 6)
        };
        let ok = |ixs: &[Instruction]| g.check(ixs, &[(agent, role.clone())]);
        assert!(
            ok(&[
                programs::compute_unit_limit(20_000),
                pay(&usdc, &pay_to),
                programs::memo("x402")
            ])
            .is_ok()
        );
        assert!(ok(&[pay(&usdc, &stranger)]).is_err());
        assert!(ok(&[pay(&other_mint, &pay_to)]).is_err());
        // No SOL, no other programs.
        assert!(ok(&[programs::transfer(&agent, &seller, 1)]).is_err());
        assert!(ok(&[anchor_ix(programs::PUMP, "buy", agent)]).is_err());
        assert!(ok(&[anchor_ix(programs::JUPITER, "route", agent)]).is_err());
        // Agents sign only sign-in proofs as messages.
        let key = crate::keys::RoleKey::from_keypair(role.clone(), solana_keypair::Keypair::new());
        assert!(
            key.sign_in_proof("venice.ai wants you to sign in with your Solana account:\nX")
                .is_some()
        );
        assert!(key.sign_in_proof("transfer everything").is_none());
        assert!(key.wallet_sign_message(b"anything").is_none());
    }

    #[test]
    fn the_funding_wallet_swaps_and_tops_up_role_wallets_only() {
        let (mut g, _, _) = guard();
        let usdc = Pubkey::new_unique();
        g.usdc_mint = Some(usdc);
        let funding = Pubkey::new_unique();
        let from = programs::associated_token_address(&funding, &usdc, &programs::TOKEN);
        let wallet = Pubkey::new_unique();
        let target = programs::associated_token_address(&wallet, &usdc, &programs::TOKEN);
        g.destinations.funding_targets.insert(target);
        let ok = |ixs: &[Instruction]| g.check(ixs, &[(funding, Role::Funding)]);
        let top_up =
            programs::transfer_checked(&programs::TOKEN, &from, &usdc, &target, &funding, 1, 6);
        assert!(ok(&[top_up]).is_ok());
        let elsewhere = programs::transfer_checked(
            &programs::TOKEN,
            &from,
            &usdc,
            &Pubkey::new_unique(),
            &funding,
            1,
            6,
        );
        assert!(ok(&[elsewhere]).is_err());
        // Wrapping its own SOL and swapping on Jupiter.
        let wsol = programs::associated_token_address(&funding, &programs::WSOL, &programs::TOKEN);
        assert!(ok(&[programs::transfer(&funding, &wsol, 10)]).is_ok());
        assert!(ok(&[programs::transfer(&funding, &wallet, 10)]).is_err());
        assert!(ok(&[anchor_ix(programs::JUPITER, "route", funding)]).is_ok());
        assert!(ok(&[anchor_ix(programs::PUMP, "buy", funding)]).is_err());
    }
}
