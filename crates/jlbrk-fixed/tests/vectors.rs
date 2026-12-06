//! jlbrk-fixed against tests/vectors/twap_escrow.json (independently generated).

use serde_json::Value;

fn n(v: &Value) -> u128 {
    v.as_str()
        .map(|s| s.parse().unwrap())
        .unwrap_or_else(|| v.as_u64().unwrap() as u128)
}

#[test]
fn every_vector_matches() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/vectors/twap_escrow.json"
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    for c in v["escrow"].as_array().unwrap() {
        let got = jlbrk_fixed::escrow_atomic(
            n(&c["min_buy_in_micro_usd"]) as u64,
            n(&c["decimals"]) as u8,
            n(&c["p_twap_usd_e18"]),
        );
        assert_eq!(got.map(u128::from), Some(n(&c["escrow_atomic"])), "{c}");
    }
    for c in v["curve_price"].as_array().unwrap() {
        let got = jlbrk_fixed::curve_price_usd_e18(
            n(&c["virtual_sol_lamports"]) as u64,
            n(&c["virtual_token_atomic"]) as u64,
            n(&c["decimals"]) as u8,
            n(&c["sol_usd_e8"]) as u64,
        );
        assert_eq!(got, Some(n(&c["price_usd_e18"])), "{c}");
    }
    for c in v["twap"].as_array().unwrap() {
        let samples: Vec<(u64, u128)> = c["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (n(&s[0]) as u64, n(&s[1])))
            .collect();
        assert_eq!(
            jlbrk_fixed::twap_e18(&samples, n(&c["start"]) as u64, n(&c["end"]) as u64),
            Some(n(&c["twap_e18"])),
            "{c}"
        );
    }
    for c in v["split"].as_array().unwrap() {
        let (team, prize) =
            jlbrk_fixed::split_fees(n(&c["collected"]) as u64, n(&c["team_bps"]) as u16).unwrap();
        assert_eq!(
            (u128::from(team), u128::from(prize)),
            (n(&c["team"]), n(&c["prize"])),
            "{c}"
        );
    }
    for c in v["pro_rata"].as_array().unwrap() {
        let units: Vec<u64> = c["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u.as_u64().unwrap())
            .collect();
        let mut out = vec![0u64; units.len()];
        let dust = jlbrk_fixed::pro_rata(n(&c["prize"]) as u64, &units, &mut out).unwrap();
        let want: Vec<u128> = c["shares"].as_array().unwrap().iter().map(n).collect();
        assert_eq!(
            out.iter().map(|&x| u128::from(x)).collect::<Vec<_>>(),
            want,
            "{c}"
        );
        assert_eq!(u128::from(dust), n(&c["dust"]), "{c}");
    }
}
