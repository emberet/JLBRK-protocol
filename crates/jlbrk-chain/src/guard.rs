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
}

#[derive(Clone, Debug)]
pub struct Guard {
    pub bets_program: Pubkey,
    pub destinations: Destinations,
    /// Rehearsal keys are refused outright on mainnet.
    pub allow_rehearsal: bool,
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
        let p = ix.program_id;
        let ok = match role {
            Role::Ops => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    || p == self.bets_program
                    || (p == programs::ATA && matches!(ix.data.as_slice(), [] | [0] | [1]))
                    || (p == programs::PUMP && anchor_is(ix, &["create_v2", "sweep_creator_fee"]))
                    || (p == programs::PUMP_AMM && anchor_is(ix, &["sweep_creator_fee"]))
            }
            Role::Creator => p == programs::COMPUTE_BUDGET || p == programs::MEMO,
            Role::Payout => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
                    || (p == self.bets_program && anchor_is(ix, &["settle_bet"]))
            }
            Role::Rehearsal(_) => {
                p == programs::COMPUTE_BUDGET
                    || p == programs::MEMO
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
            },
            payout,
            treasury,
        )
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
}
