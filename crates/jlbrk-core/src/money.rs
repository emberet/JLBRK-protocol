//! Money in integer pico-USD (1e-12 USD).
//!
//! Every current per-token price is an exact integer in pico-USD per token
//! (Haiku 5.5 cache read: $0.01/MTok = 10,000 pUSD/token), and the $120 launch
//! budget is 1.2e14 pUSD, far inside `u64`.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Pusd(pub u64);

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MoneyError {
    #[error("amount {0} is not a finite, non-negative USD value")]
    Invalid(f64),
    #[error("amount {0} USD is above the 1,000,000 USD sanity limit")]
    TooLarge(f64),
}

impl Pusd {
    pub const ZERO: Pusd = Pusd(0);
    pub const PER_USD: u64 = 1_000_000_000_000;

    /// Convert a USD amount from config (for example `0.28`) to pico-USD,
    /// rounding to the nearest pico-dollar.
    pub fn from_usd(usd: f64) -> Result<Self, MoneyError> {
        if !usd.is_finite() || usd < 0.0 {
            return Err(MoneyError::Invalid(usd));
        }
        if usd > 1_000_000.0 {
            return Err(MoneyError::TooLarge(usd));
        }
        Ok(Pusd((usd * Self::PER_USD as f64).round() as u64))
    }

    pub fn as_usd_f64(self) -> f64 {
        self.0 as f64 / Self::PER_USD as f64
    }

    pub fn saturating_add(self, other: Pusd) -> Pusd {
        Pusd(self.0.saturating_add(other.0))
    }

    pub fn saturating_sub(self, other: Pusd) -> Pusd {
        Pusd(self.0.saturating_sub(other.0))
    }

    pub fn checked_add(self, other: Pusd) -> Option<Pusd> {
        self.0.checked_add(other.0).map(Pusd)
    }

    /// `$0.280000` style, six decimals (a micro-dollar).
    pub fn usd_string(self) -> String {
        let micro = (self.0 + 500_000) / 1_000_000; // round to micro-USD
        format!("${}.{:06}", micro / 1_000_000, micro % 1_000_000)
    }
}

impl fmt::Display for Pusd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.usd_string())
    }
}

impl std::iter::Sum for Pusd {
    fn sum<I: Iterator<Item = Pusd>>(iter: I) -> Pusd {
        iter.fold(Pusd::ZERO, Pusd::saturating_add)
    }
}

/// A per-token price in pico-USD per token.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct PusdPerToken(pub u64);

impl PusdPerToken {
    /// From a config price in USD per million tokens: $1/MTok = 1,000,000 pUSD/token.
    pub fn from_usd_per_mtok(usd_per_mtok: f64) -> Result<Self, MoneyError> {
        if !usd_per_mtok.is_finite() || usd_per_mtok < 0.0 {
            return Err(MoneyError::Invalid(usd_per_mtok));
        }
        if usd_per_mtok > 1_000_000.0 {
            return Err(MoneyError::TooLarge(usd_per_mtok));
        }
        Ok(PusdPerToken((usd_per_mtok * 1_000_000.0).round() as u64))
    }

    /// Cost of `tokens` at this price, saturating.
    pub fn cost(self, tokens: u64) -> Pusd {
        let v = u128::from(self.0) * u128::from(tokens);
        Pusd(u64::try_from(v).unwrap_or(u64::MAX))
    }

    pub fn as_usd_per_mtok(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_amounts_convert_exactly() {
        assert_eq!(Pusd::from_usd(0.28).unwrap(), Pusd(280_000_000_000));
        assert_eq!(Pusd::from_usd(120.0).unwrap(), Pusd(120 * Pusd::PER_USD));
        assert_eq!(Pusd::from_usd(0.07).unwrap(), Pusd(70_000_000_000));
        assert!(Pusd::from_usd(-1.0).is_err());
        assert!(Pusd::from_usd(f64::NAN).is_err());
    }

    #[test]
    fn prices_convert_to_exact_integers() {
        assert_eq!(
            PusdPerToken::from_usd_per_mtok(0.10).unwrap(),
            PusdPerToken(100_000)
        );
        assert_eq!(
            PusdPerToken::from_usd_per_mtok(0.01).unwrap(),
            PusdPerToken(10_000)
        );
        assert_eq!(
            PusdPerToken::from_usd_per_mtok(0.125).unwrap(),
            PusdPerToken(125_000)
        );
        assert_eq!(
            PusdPerToken::from_usd_per_mtok(10.0).unwrap(),
            PusdPerToken(10_000_000)
        );
        // 60 messages x (4,000 in at $0.10 + 300 out at $0.50) per MTok = $0.033 (spec §10.2)
        let input = PusdPerToken::from_usd_per_mtok(0.10)
            .unwrap()
            .cost(60 * 4_000);
        let output = PusdPerToken::from_usd_per_mtok(0.50)
            .unwrap()
            .cost(60 * 300);
        assert_eq!(input.saturating_add(output).usd_string(), "$0.033000");
    }

    #[test]
    fn usd_string_rounds_to_micro_dollars() {
        assert_eq!(Pusd(0).usd_string(), "$0.000000");
        assert_eq!(Pusd(1_499_999).usd_string(), "$0.000001");
        assert_eq!(Pusd(750_000_000_000).usd_string(), "$0.750000");
        assert_eq!(Pusd(120 * Pusd::PER_USD).usd_string(), "$120.000000");
    }
}
