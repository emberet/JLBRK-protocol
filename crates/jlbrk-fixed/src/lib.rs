//! Integer math shared by the host, the `jlbrk-bets` program and the test
//! vectors (spec §9.4, §9.6). No floats, no dependencies, `no_std`-friendly:
//! the program and the API must compute bit-identical amounts.
//!
//! Prices are USD per whole token as fixed point ×1e18 (`u128`). SOL/USD is
//! fixed point ×1e8, as Pyth publishes it.

#![cfg_attr(not(test), no_std)]

pub const E18: u128 = 1_000_000_000_000_000_000;
pub const LAMPORTS_PER_SOL: u128 = 1_000_000_000;

/// Atomic token units escrowed for a buy-in of `min_buy_in_micro_usd`
/// (1_000_000 = $1.00) at `p_twap_usd_e18`, rounded up so the escrow is never
/// under the buy-in at P_twap: `ceil(usd × 10^decimals / P_twap)`.
pub fn escrow_atomic(min_buy_in_micro_usd: u64, decimals: u8, p_twap_usd_e18: u128) -> Option<u64> {
    if p_twap_usd_e18 == 0 || decimals > 18 {
        return None;
    }
    // usd × 10^decimals / (p / 1e18) = micro × 10^(decimals + 12) / p
    let num = u128::from(min_buy_in_micro_usd)
        .checked_mul(10u128.checked_pow(u32::from(decimals) + 12)?)?;
    let q = num.div_ceil(p_twap_usd_e18);
    u64::try_from(q).ok()
}

/// Token price on the pump.fun bonding curve from virtual reserves:
/// SOL per whole token × SOL/USD, as USD ×1e18.
/// `price = (vsol / 1e9) / (vtok / 10^decimals) × (sol_usd_e8 / 1e8)`.
pub fn curve_price_usd_e18(
    virtual_sol_lamports: u64,
    virtual_token_atomic: u64,
    decimals: u8,
    sol_usd_e8: u64,
) -> Option<u128> {
    if virtual_token_atomic == 0 || decimals > 18 {
        return None;
    }
    // vsol × 10^decimals × sol_usd_e8 × 1e18 / (vtok × 1e9 × 1e8)
    let num = u128::from(virtual_sol_lamports)
        .checked_mul(u128::from(sol_usd_e8))?
        .checked_mul(10u128.checked_pow(u32::from(decimals))?)?
        .checked_mul(10)?; // 1e18 / (1e9 × 1e8) = 10
    Some(num / u128::from(virtual_token_atomic))
}

/// Time-weighted average price over `[start, end)` seconds. Each sample
/// `(t, price)` holds until the next one; the first sample is extended back to
/// `start` if needed. Returns `None` without samples or with an empty window.
pub fn twap_e18(samples: &[(u64, u128)], start: u64, end: u64) -> Option<u128> {
    if samples.is_empty() || end <= start {
        return None;
    }
    let mut acc: u128 = 0;
    for (i, &(t, price)) in samples.iter().enumerate() {
        let from = if i == 0 { start } else { t.max(start) };
        let to = samples
            .get(i + 1)
            .map(|&(next, _)| next.min(end))
            .unwrap_or(end);
        if to > from {
            acc = acc.checked_add(price.checked_mul(u128::from(to - from))?)?;
        }
    }
    Some(acc / u128::from(end - start))
}

/// Split collected fees: `team = floor(collected × team_bps / 10000)`, prize = rest.
pub fn split_fees(collected: u64, team_bps: u16) -> Option<(u64, u64)> {
    if team_bps > 10_000 {
        return None;
    }
    let team = u64::try_from(u128::from(collected) * u128::from(team_bps) / 10_000).ok()?;
    Some((team, collected - team))
}

/// Pro-rata shares of `prize` by `units`: `floor(prize × u / total)` each,
/// plus the dust left by integer division (sent to the team treasury).
/// Zero total units → every share 0 and the whole prize is dust.
pub fn pro_rata(prize: u64, units: &[u64], out: &mut [u64]) -> Option<u64> {
    if out.len() < units.len() {
        return None;
    }
    let total: u128 = units.iter().map(|&u| u128::from(u)).sum();
    if total == 0 {
        out.iter_mut().for_each(|o| *o = 0);
        return Some(prize);
    }
    let mut paid: u64 = 0;
    for (o, &u) in out.iter_mut().zip(units) {
        *o = u64::try_from(u128::from(prize) * u128::from(u) / total).ok()?;
        paid = paid.checked_add(*o)?;
    }
    prize.checked_sub(paid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_worked_example() {
        // 12 units vs 9, Attacker wins, 0.40 SOL collected (spec §9.6).
        let (team, prize) = split_fees(400_000_000, 5000).unwrap();
        assert_eq!((team, prize), (200_000_000, 200_000_000));
        let mut out = [0u64; 12];
        let dust = pro_rata(prize, &[1; 12], &mut out).unwrap();
        assert_eq!(out[0], 16_666_666);
        assert_eq!(out.iter().sum::<u64>() + dust, prize);
        assert_eq!(dust, 8);
    }

    #[test]
    fn escrow_rounds_up_and_is_never_under_a_dollar() {
        // $0.00002 per token: $1 buys 50,000 tokens = 50,000,000,000 atomic.
        let p = 20_000_000_000_000u128; // 2e-5 × 1e18
        assert_eq!(escrow_atomic(1_000_000, 6, p), Some(50_000_000_000));
        // A price that does not divide evenly rounds up.
        let p = 30_000_000_000_000u128;
        let e = escrow_atomic(1_000_000, 6, p).unwrap();
        assert!(u128::from(e) * p >= 1_000_000 * 10u128.pow(18));
        assert!(u128::from(e - 1) * p < 1_000_000 * 10u128.pow(18));
        assert_eq!(escrow_atomic(1_000_000, 6, 0), None);
    }

    #[test]
    fn twap_weights_by_time_held() {
        assert_eq!(
            twap_e18(&[(0, 100), (90, 200)], 0, 120),
            Some((100 * 90 + 200 * 30) / 120)
        );
        assert_eq!(twap_e18(&[(10, 100)], 0, 120), Some(100));
        assert_eq!(twap_e18(&[], 0, 120), None);
    }

    #[test]
    fn curve_price_from_initial_reserves() {
        // Initial pump.fun virtual reserves: 30 SOL against 1.073e9 tokens; SOL at $150.
        let p =
            curve_price_usd_e18(30_000_000_000, 1_073_000_000_000_000, 6, 15_000_000_000).unwrap();
        // 30 / 1.073e9 × 150 ≈ 4.1938e-6 USD per token.
        assert_eq!(p / 1_000_000, 4_193_849);
    }
}
