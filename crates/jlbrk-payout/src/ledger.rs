//! Pure settlement maths: who gets what, and the payout list's hash. The
//! shares are the same floor(prize × units / winning_units) that
//! `settle_bet` pays on-chain, so the authorized list and the pushes agree.

use jlbrk_chain::Pubkey;
use jlbrk_chain::bets::Side;
use jlbrk_core::hash::b3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BetRow {
    pub wallet: Pubkey,
    pub side: Side,
    pub units: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayoutRow {
    pub wallet: Pubkey,
    pub units: u64,
    pub lamports: u64,
}

/// Winning bets' shares of `prize`, sorted by wallet, and the dust left over
/// (sent to the treasury). No winning units: no rows, all dust.
pub fn payout_list(bets: &[BetRow], winner: Side, prize: u64) -> (Vec<PayoutRow>, u64) {
    let mut win: Vec<&BetRow> = bets
        .iter()
        .filter(|b| b.side == winner && b.units > 0)
        .collect();
    win.sort_by_key(|b| b.wallet.to_string());
    let units: Vec<u64> = win.iter().map(|b| b.units).collect();
    let mut shares = vec![0u64; units.len()];
    let dust = jlbrk_fixed::pro_rata(prize, &units, &mut shares).unwrap_or(prize);
    let rows = win
        .iter()
        .zip(shares)
        .map(|(b, lamports)| PayoutRow {
            wallet: b.wallet,
            units: b.units,
            lamports,
        })
        .collect();
    (rows, dust)
}

/// Fees this epoch may claim: the creator balance above the baseline, less
/// fees other epochs have recorded but not yet split out (they are still in
/// the creator wallet and belong to those epochs).
pub fn attributable(balance: u64, baseline: u64, unsplit_elsewhere: u64) -> u64 {
    balance
        .saturating_sub(baseline)
        .saturating_sub(unsplit_elsewhere)
}

/// The provable payout CSV (spec §9.7): `wallet,lamports,epoch_id,report_hash`.
pub fn payout_csv(rows: &[PayoutRow], epoch_id: &str, report_hash: &str) -> String {
    let mut s = String::from("wallet,lamports,epoch_id,report_hash\n");
    for r in rows {
        s.push_str(&format!(
            "{},{},{epoch_id},{report_hash}\n",
            r.wallet, r.lamports
        ));
    }
    s
}

pub fn payout_hash(csv: &str) -> [u8; 32] {
    hex32(&b3(csv.as_bytes())).expect("blake3 hex")
}

/// A hash as 32 bytes: `b3_<64 hex>` (this codebase's format) or bare hex.
pub fn hex32(h: &str) -> Option<[u8; 32]> {
    let h = h.strip_prefix(jlbrk_core::hash::HASH_PREFIX).unwrap_or(h);
    let v = hex::decode(h).ok()?;
    v.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bet(side: Side, units: u64) -> BetRow {
        BetRow {
            wallet: Pubkey::new_unique(),
            side,
            units,
        }
    }

    #[test]
    fn shares_follow_the_vectors_and_skip_losers() {
        // twap_escrow.json pro_rata[1]: 200,000,000 over units 3, 5, 1.
        let bets = vec![
            bet(Side::Attacker, 3),
            bet(Side::Defender, 7),
            bet(Side::Attacker, 5),
            bet(Side::Attacker, 1),
        ];
        let (rows, dust) = payout_list(&bets, Side::Attacker, 200_000_000);
        assert_eq!(rows.len(), 3);
        let by_units = |u: u64| rows.iter().find(|r| r.units == u).unwrap().lamports;
        assert_eq!(
            (by_units(3), by_units(5), by_units(1)),
            (66_666_666, 111_111_111, 22_222_222)
        );
        assert_eq!(dust, 1);
        assert_eq!(
            rows.iter().map(|r| r.lamports).sum::<u64>() + dust,
            200_000_000
        );
        let sorted: Vec<String> = rows.iter().map(|r| r.wallet.to_string()).collect();
        let mut again = sorted.clone();
        again.sort();
        assert_eq!(sorted, again, "deterministic order");
    }

    #[test]
    fn fees_recorded_by_an_unsplit_epoch_are_not_claimed_twice() {
        // Epoch A recorded 293,045 and crashed before its split; epoch B
        // settles next with nothing new collected.
        let baseline = 10_605_422;
        let balance = baseline + 293_045;
        assert_eq!(attributable(balance, baseline, 0), 293_045, "A, alone");
        assert_eq!(
            attributable(balance, baseline, 293_045),
            0,
            "B must not take A's fees"
        );
        assert_eq!(
            attributable(balance + 1_000, baseline, 293_045),
            1_000,
            "B gets only what is new"
        );
        assert_eq!(attributable(baseline - 5, baseline, 0), 0);
    }

    #[test]
    fn no_winning_units_is_all_dust_and_the_csv_hash_is_stable() {
        let (rows, dust) = payout_list(&[bet(Side::Defender, 2)], Side::Attacker, 500);
        assert!(rows.is_empty());
        assert_eq!(dust, 500);
        let csv = payout_csv(&rows, "epo_x", "ab");
        assert_eq!(csv, "wallet,lamports,epoch_id,report_hash\n");
        assert_eq!(payout_hash(&csv), payout_hash(&csv.clone()));
        assert_eq!(hex32(&"00".repeat(32)), Some([0; 32]));
        assert_eq!(hex32(jlbrk_core::hash::ZERO_HASH), Some([0; 32]));
        assert_eq!(hex32("zz"), None);
    }
}
