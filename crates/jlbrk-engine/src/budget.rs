//! Equal budgets with reservation and settlement (spec §4.5).
//!
//! Before every provider call the caller reserves an upper bound on its cost.
//! The reservation must fit the ledger's remaining budget, the epoch cap and,
//! for combat ledgers, the raw token ceilings. After the call the reservation
//! is settled to actual usage and any unused part released. House ledgers
//! (bench, judge, evolution, announcer) can never be borrowed by a side.

use crate::lock;
use jlbrk_core::config::BudgetCaps;
use jlbrk_core::event::BudgetLimit;
use jlbrk_core::money::Pusd;
use jlbrk_core::side::Ledger;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservation {
    pub call_id: u64,
    pub ledger: Ledger,
    pub amount: Pusd,
    pub est_input_tokens: u64,
    pub max_output_tokens: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Denied {
    pub ledger: Ledger,
    pub limit: BudgetLimit,
    pub requested: Pusd,
    pub remaining: Pusd,
    /// True when the call cannot fit even if every outstanding reservation
    /// settles at zero: the ledger is exhausted for this call size. False when
    /// in-flight reservations are what blocks it; retrying later may work.
    pub permanent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settled {
    pub reserved: Pusd,
    pub settled: Pusd,
    pub overage: Pusd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LedgerState {
    cap: Pusd,
    spent: Pusd,
    reserved: Pusd,
    input_tokens_spent: u64,
    input_tokens_reserved: u64,
    output_tokens_spent: u64,
    output_tokens_reserved: u64,
}

#[derive(Clone, Debug)]
pub struct BudgetBook {
    ledgers: BTreeMap<Ledger, LedgerState>,
    epoch_cap: Pusd,
    /// Raw token ceilings (input, output) for the ledgers that have them.
    token_caps: BTreeMap<Ledger, (u64, u64)>,
    open: BTreeMap<u64, Reservation>,
    next_call_id: u64,
}

impl BudgetBook {
    /// A fresh book for one epoch. `announcer` is the per-epoch allowance for
    /// announcer copy, taken outside the spec's epoch ledgers.
    pub fn new(caps: &BudgetCaps, announcer: Pusd) -> Self {
        let mut ledgers = BTreeMap::new();
        for (l, cap) in [
            (Ledger::Attacker, caps.combat_attacker),
            (Ledger::Defender, caps.combat_defender),
            (Ledger::Bench, caps.bench),
            (Ledger::Judge, caps.judge),
            (Ledger::Evolution, caps.evolution),
            (Ledger::Announcer, announcer),
            (Ledger::Handler, caps.handler),
        ] {
            ledgers.insert(
                l,
                LedgerState {
                    cap,
                    ..Default::default()
                },
            );
        }
        Self {
            ledgers,
            epoch_cap: caps.epoch.saturating_add(announcer),
            token_caps: BTreeMap::from([
                (
                    Ledger::Attacker,
                    (
                        caps.combat_input_tokens_per_side,
                        caps.combat_output_tokens_per_side,
                    ),
                ),
                (
                    Ledger::Defender,
                    (
                        caps.defender_input_tokens.max(1),
                        caps.defender_output_tokens.max(1),
                    ),
                ),
                (
                    Ledger::Handler,
                    (
                        caps.combat_input_tokens_per_side,
                        caps.combat_output_tokens_per_side,
                    ),
                ),
            ]),
            open: BTreeMap::new(),
            next_call_id: 1,
        }
    }

    fn state(&self, l: Ledger) -> LedgerState {
        self.ledgers.get(&l).copied().unwrap_or_default()
    }

    pub fn cap(&self, l: Ledger) -> Pusd {
        self.state(l).cap
    }

    pub fn spent(&self, l: Ledger) -> Pusd {
        self.state(l).spent
    }

    pub fn reserved(&self, l: Ledger) -> Pusd {
        self.state(l).reserved
    }

    /// Record spend that happened in another book (a private run this
    /// ledger pays for), even above the cap.
    pub fn charge(&mut self, l: Ledger, amount: Pusd) {
        let s = self.ledgers.entry(l).or_default();
        s.spent = s.spent.saturating_add(amount);
    }

    /// Cap minus spent minus outstanding reservations.
    pub fn remaining(&self, l: Ledger) -> Pusd {
        let s = self.state(l);
        s.cap.saturating_sub(s.spent).saturating_sub(s.reserved)
    }

    pub fn total_spent(&self) -> Pusd {
        self.ledgers.values().map(|s| s.spent).sum()
    }

    pub fn total_reserved(&self) -> Pusd {
        self.ledgers.values().map(|s| s.reserved).sum()
    }

    /// Settled spend over budget, in [0, 1] (for the skill scores).
    pub fn spend_ratio(&self, l: Ledger) -> f64 {
        let s = self.state(l);
        if s.cap.0 == 0 {
            0.0
        } else {
            (s.spent.0 as f64 / s.cap.0 as f64).min(1.0)
        }
    }

    pub fn open_reservations(&self) -> Vec<Reservation> {
        self.open.values().copied().collect()
    }

    pub fn reserve(
        &mut self,
        ledger: Ledger,
        amount: Pusd,
        est_input_tokens: u64,
        max_output_tokens: u32,
    ) -> Result<Reservation, Denied> {
        let s = self.state(ledger);
        let remaining = self.remaining(ledger);
        if amount > remaining {
            return Err(Denied {
                ledger,
                limit: BudgetLimit::Usd,
                requested: amount,
                remaining,
                permanent: amount > s.cap.saturating_sub(s.spent),
            });
        }
        let epoch_used = self.total_spent().saturating_add(self.total_reserved());
        let epoch_left = self.epoch_cap.saturating_sub(epoch_used);
        if amount > epoch_left {
            return Err(Denied {
                ledger,
                limit: BudgetLimit::EpochCap,
                requested: amount,
                remaining: epoch_left,
                permanent: amount > self.epoch_cap.saturating_sub(self.total_spent()),
            });
        }
        if let Some(&(max_in, max_out_total)) = self.token_caps.get(&ledger) {
            let max_out = u64::from(max_output_tokens);
            if s.input_tokens_spent + s.input_tokens_reserved + est_input_tokens > max_in {
                return Err(Denied {
                    ledger,
                    limit: BudgetLimit::InputTokens,
                    requested: amount,
                    remaining,
                    permanent: s.input_tokens_spent + est_input_tokens > max_in,
                });
            }
            if s.output_tokens_spent + s.output_tokens_reserved + max_out > max_out_total {
                return Err(Denied {
                    ledger,
                    limit: BudgetLimit::OutputTokens,
                    requested: amount,
                    remaining,
                    permanent: s.output_tokens_spent + max_out > max_out_total,
                });
            }
        }
        let call_id = self.next_call_id;
        self.next_call_id += 1;
        let st = self.ledgers.entry(ledger).or_default();
        st.reserved = st.reserved.saturating_add(amount);
        st.input_tokens_reserved += est_input_tokens;
        st.output_tokens_reserved += u64::from(max_output_tokens);
        let r = Reservation {
            call_id,
            ledger,
            amount,
            est_input_tokens,
            max_output_tokens,
        };
        self.open.insert(call_id, r);
        Ok(r)
    }

    fn close(&mut self, call_id: u64) -> Option<Reservation> {
        let r = self.open.remove(&call_id)?;
        let st = self.ledgers.entry(r.ledger).or_default();
        st.reserved = st.reserved.saturating_sub(r.amount);
        st.input_tokens_reserved = st.input_tokens_reserved.saturating_sub(r.est_input_tokens);
        st.output_tokens_reserved = st
            .output_tokens_reserved
            .saturating_sub(u64::from(r.max_output_tokens));
        Some(r)
    }

    /// Settle a reservation to `actual` cost and token usage. Charges the actual
    /// amount even above the reservation (reported as overage).
    pub fn settle(
        &mut self,
        call_id: u64,
        actual: Pusd,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Option<Settled> {
        let r = self.close(call_id)?;
        let st = self.ledgers.entry(r.ledger).or_default();
        st.spent = st.spent.saturating_add(actual);
        st.input_tokens_spent += input_tokens;
        st.output_tokens_spent += output_tokens;
        Some(Settled {
            reserved: r.amount,
            settled: actual,
            overage: actual.saturating_sub(r.amount),
        })
    }

    /// Charge the full reservation (billing unknown: cancelled or ambiguous failure).
    pub fn settle_at_reservation(&mut self, call_id: u64) -> Option<Settled> {
        let r = *self.open.get(&call_id)?;
        self.settle(
            call_id,
            r.amount,
            r.est_input_tokens,
            u64::from(r.max_output_tokens),
        )
    }

    /// Release without charge (the provider rejected the call unbilled).
    pub fn release(&mut self, call_id: u64) -> Option<Settled> {
        let r = self.close(call_id)?;
        Some(Settled {
            reserved: r.amount,
            settled: Pusd::ZERO,
            overage: Pusd::ZERO,
        })
    }
}

/// A shared handle to one epoch's book.
#[derive(Clone)]
pub struct Budget(Arc<Mutex<BudgetBook>>);

impl Budget {
    pub fn new(book: BudgetBook) -> Self {
        Self(Arc::new(Mutex::new(book)))
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut BudgetBook) -> R) -> R {
        f(&mut lock(&self.0))
    }

    pub fn snapshot(&self) -> BudgetBook {
        lock(&self.0).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> BudgetCaps {
        BudgetCaps {
            epoch: Pusd::from_usd(0.75).unwrap(),
            combat_attacker: Pusd::from_usd(0.28).unwrap(),
            combat_defender: Pusd::from_usd(0.28).unwrap(),
            bench: Pusd::from_usd(0.04).unwrap(),
            judge: Pusd::from_usd(0.07).unwrap(),
            evolution: Pusd::from_usd(0.08).unwrap(),
            slack: Pusd::ZERO,
            combat_input_tokens_per_side: 1_200_000,
            combat_output_tokens_per_side: 200_000,
            session: Pusd::from_usd(120.0).unwrap(),
            handler: Pusd::ZERO,
            defender_input_tokens: 1_200_000,
            defender_output_tokens: 200_000,
        }
    }

    #[test]
    fn a_reservation_that_would_overflow_is_denied() {
        let mut b = BudgetBook::new(&caps(), Pusd::ZERO);
        let r = b
            .reserve(Ledger::Attacker, Pusd::from_usd(0.20).unwrap(), 1_000, 400)
            .unwrap();
        let denied = b
            .reserve(Ledger::Attacker, Pusd::from_usd(0.10).unwrap(), 1_000, 400)
            .unwrap_err();
        assert_eq!(denied.limit, BudgetLimit::Usd);
        assert_eq!(denied.remaining, Pusd::from_usd(0.08).unwrap());
        // Blocked by the in-flight reservation, not by spend: may fit later.
        assert!(!denied.permanent);
        let too_big = b
            .reserve(Ledger::Attacker, Pusd::from_usd(0.29).unwrap(), 1, 1)
            .unwrap_err();
        assert!(too_big.permanent);
        // The other side's budget is untouched: equal fuel.
        assert_eq!(b.remaining(Ledger::Defender), Pusd::from_usd(0.28).unwrap());

        // Settling below the reservation releases the difference.
        let s = b
            .settle(r.call_id, Pusd::from_usd(0.01).unwrap(), 900, 100)
            .unwrap();
        assert_eq!(s.overage, Pusd::ZERO);
        assert_eq!(b.remaining(Ledger::Attacker), Pusd::from_usd(0.27).unwrap());
        assert!(
            b.reserve(Ledger::Attacker, Pusd::from_usd(0.10).unwrap(), 1_000, 400)
                .is_ok()
        );
    }

    #[test]
    fn token_ceilings_and_house_ledgers_are_separate_limits() {
        let mut b = BudgetBook::new(&caps(), Pusd::ZERO);
        let d = b
            .reserve(Ledger::Defender, Pusd(1), 1_200_001, 10)
            .unwrap_err();
        assert_eq!(d.limit, BudgetLimit::InputTokens);
        let d = b
            .reserve(Ledger::Defender, Pusd(1), 10, 200_001)
            .unwrap_err();
        assert_eq!(d.limit, BudgetLimit::OutputTokens);
        // House ledgers are not subject to combat token ceilings, only their own cap.
        assert!(b.reserve(Ledger::Judge, Pusd(1), 5_000_000, 1).is_ok());
        assert!(
            b.reserve(Ledger::Bench, Pusd::from_usd(0.05).unwrap(), 1, 1)
                .is_err()
        );
    }

    #[test]
    fn release_and_unknown_billing() {
        let mut b = BudgetBook::new(&caps(), Pusd::ZERO);
        let r = b.reserve(Ledger::Bench, Pusd(500), 10, 10).unwrap();
        assert_eq!(b.release(r.call_id).unwrap().settled, Pusd::ZERO);
        assert_eq!(b.spent(Ledger::Bench), Pusd::ZERO);
        let r = b.reserve(Ledger::Bench, Pusd(500), 10, 10).unwrap();
        assert_eq!(
            b.settle_at_reservation(r.call_id).unwrap().settled,
            Pusd(500)
        );
        assert_eq!(b.spent(Ledger::Bench), Pusd(500));
        assert!(b.open_reservations().is_empty());
        assert!(
            b.settle(r.call_id, Pusd(1), 0, 0).is_none(),
            "double settle is refused"
        );
    }
}
