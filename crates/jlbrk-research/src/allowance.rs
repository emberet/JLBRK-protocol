//! A research agent's allowance, derived only from the event log: what its
//! wallet was funded with (valued when recorded) minus what its model calls
//! cost. Nothing else moves it.

use jlbrk_core::event::{Event, EventKind};
use jlbrk_core::money::Pusd;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowance {
    pub funded: Pusd,
    pub charged: Pusd,
    /// Calls the agent's wallet paid for itself (x402); not in `charged`.
    pub wallet_paid: Pusd,
    /// Charged since the start of the current UTC day.
    pub charged_today: Pusd,
    pub calls: u64,
}

impl Allowance {
    pub fn remaining(&self) -> Pusd {
        self.funded.saturating_sub(self.charged)
    }
}

/// Every agent's allowance from the research stream. `today` is the UTC date
/// (`YYYY-MM-DD`) whose charges count toward the daily cap.
pub fn allowances(events: &[Event], today: &str) -> BTreeMap<String, Allowance> {
    let mut out: BTreeMap<String, Allowance> = BTreeMap::new();
    for e in events {
        match e.kind() {
            Ok(EventKind::ResearchFunded(f)) => {
                let a = out.entry(f.agent_id).or_default();
                a.funded = a.funded.saturating_add(Pusd(f.usd_pusd));
            }
            Ok(EventKind::ResearchCharge(c)) => {
                let a = out.entry(c.agent_id).or_default();
                if c.wallet_paid {
                    a.wallet_paid = a.wallet_paid.saturating_add(Pusd(c.cost_pusd));
                } else {
                    a.charged = a.charged.saturating_add(Pusd(c.cost_pusd));
                }
                a.calls += 1;
                if e.ts_rfc3339.starts_with(today) {
                    a.charged_today = a.charged_today.saturating_add(Pusd(c.cost_pusd));
                }
            }
            _ => {}
        }
    }
    out
}

/// Has this transfer already been recorded?
pub fn already_funded(events: &[Event], tx_sig: &str) -> bool {
    events
        .iter()
        .any(|e| matches!(e.kind(), Ok(EventKind::ResearchFunded(f)) if f.tx_sig == tx_sig))
}

/// SOL (lamports) valued at SOL/USD ×1e8, in pico-USD.
pub fn lamports_to_pusd(lamports: u64, sol_usd_e8: u64) -> Pusd {
    // pusd = lamports / 1e9 SOL * (e8 / 1e8) USD * 1e12 = lamports * e8 / 1e5
    let v = u128::from(lamports) * u128::from(sol_usd_e8) / 100_000;
    Pusd(u64::try_from(v).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::event::{ResearchCharge, ResearchFunded, UsageRecord};
    use jlbrk_core::ids::EpochId;
    use jlbrk_core::time::EpochClock;
    use jlbrk_engine::log::EventLog;
    use jlbrk_store::{Store, StoreIdentity};

    #[test]
    fn sol_is_valued_at_the_recorded_price() {
        // 0.5 SOL at $150.00 = $75.
        assert_eq!(
            lamports_to_pusd(500_000_000, 15_000_000_000),
            Pusd::from_usd(75.0).unwrap()
        );
    }

    #[test]
    fn the_allowance_is_funding_minus_charges() {
        let log = EventLog::new(
            Store::open_in_memory(&StoreIdentity {
                cluster: "devnet".into(),
                mint: String::new(),
            })
            .unwrap(),
        );
        let r = EpochId::research();
        let clock = EpochClock::start_now();
        let fund = |agent: &str, usd: f64, tx: &str| {
            EventKind::ResearchFunded(ResearchFunded {
                agent_id: agent.into(),
                wallet: "W".into(),
                cluster: "devnet".into(),
                tx_sig: tx.into(),
                lamports: 1,
                sol_usd_e8: 1,
                price_source: "test".into(),
                usd_pusd: Pusd::from_usd(usd).unwrap().0,
            })
        };
        let charge = |agent: &str, usd: f64| {
            EventKind::ResearchCharge(ResearchCharge {
                agent_id: agent.into(),
                job_id: "j".into(),
                model: "m".into(),
                usage: UsageRecord::default(),
                cost_pusd: Pusd::from_usd(usd).unwrap().0,
                at_reservation: false,
                wallet_paid: false,
            })
        };
        let paid_by_wallet = |agent: &str, usd: f64| {
            EventKind::ResearchCharge(ResearchCharge {
                agent_id: agent.into(),
                job_id: "j".into(),
                model: "x402test/haiku-standin".into(),
                usage: UsageRecord::default(),
                cost_pusd: Pusd::from_usd(usd).unwrap().0,
                at_reservation: false,
                wallet_paid: true,
            })
        };
        for k in [
            fund("a", 2.0, "t1"),
            charge("a", 0.25),
            charge("a", 0.25),
            fund("b", 1.0, "t2"),
            // Paid from b's own wallet: not taken from its funded allowance.
            paid_by_wallet("b", 0.5),
        ] {
            log.append(&r, jlbrk_core::event::Stream::Ops, &clock, &k)
                .unwrap();
        }
        let events = log.events(&r, jlbrk_core::event::Stream::Ops).unwrap();
        let today = &events[0].ts_rfc3339[..10];
        let all = allowances(&events, today);
        assert_eq!(all["a"].remaining(), Pusd::from_usd(1.5).unwrap());
        assert_eq!(all["a"].charged_today, Pusd::from_usd(0.5).unwrap());
        assert_eq!(all["a"].calls, 2);
        assert_eq!(all["b"].remaining(), Pusd::from_usd(1.0).unwrap());
        assert_eq!(all["b"].wallet_paid, Pusd::from_usd(0.5).unwrap());
        assert_eq!(all["b"].charged_today, Pusd::from_usd(0.5).unwrap());
        assert!(already_funded(&events, "t2") && !already_funded(&events, "t3"));
        assert_eq!(
            allowances(&events, "1999-01-01")["a"].charged_today,
            Pusd::ZERO
        );
    }
}
