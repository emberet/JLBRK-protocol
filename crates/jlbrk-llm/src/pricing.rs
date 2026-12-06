//! Prices from `config/prices.toml`, in pico-USD per token. The engine bills
//! budgets from this table only (spec §10.1, §10.4).

use crate::types::LlmResponse;
use jlbrk_core::config::{ModelPriceUsd, PricesFile};
use jlbrk_core::event::UsageRecord;
use jlbrk_core::money::{MoneyError, Pusd, PusdPerToken};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PriceError {
    #[error("no price for model {0:?} in config/prices.toml")]
    UnknownModel(String),
    #[error("invalid price for {model}: {source}")]
    Invalid { model: String, source: MoneyError },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub input: PusdPerToken,
    pub output: PusdPerToken,
    pub cache_hit: PusdPerToken,
    pub cache_write_5m: PusdPerToken,
    pub cache_write_1h: PusdPerToken,
}

impl Band {
    /// The highest price any prompt token can cost (cache writes cost more than plain input).
    pub fn max_input_side(&self) -> PusdPerToken {
        self.input.max(self.cache_write_5m)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelPrices {
    pub base: Band,
    /// Prompts longer than the threshold (in tokens) are billed on this band.
    pub long: Option<(u64, Band)>,
}

impl ModelPrices {
    pub fn band_for(&self, prompt_tokens: u64) -> &Band {
        match &self.long {
            Some((threshold, band)) if prompt_tokens > *threshold => band,
            _ => &self.base,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceTable {
    models: BTreeMap<String, ModelPrices>,
}

fn per_token(model: &str, usd_per_mtok: f64) -> Result<PusdPerToken, PriceError> {
    PusdPerToken::from_usd_per_mtok(usd_per_mtok).map_err(|source| PriceError::Invalid {
        model: model.to_string(),
        source,
    })
}

fn model_prices(model: &str, p: &ModelPriceUsd) -> Result<ModelPrices, PriceError> {
    let base = Band {
        input: per_token(model, p.input_usd_per_mtok)?,
        output: per_token(model, p.output_usd_per_mtok)?,
        cache_hit: per_token(model, p.cache_hit_usd_per_mtok)?,
        cache_write_5m: per_token(model, p.cache_write_5m_usd_per_mtok)?,
        cache_write_1h: per_token(model, p.cache_write_1h_usd_per_mtok)?,
    };
    let long = match (
        p.max_prompt_tokens_for_this_price,
        p.long_input_usd_per_mtok,
        p.long_output_usd_per_mtok,
    ) {
        (Some(threshold), Some(input), Some(output)) => {
            // Cache multipliers follow the input rate when not given explicitly
            // (reads 0.1x, 5-minute writes 1.25x, 1-hour writes 2x).
            let hit = p.long_cache_hit_usd_per_mtok.unwrap_or(input * 0.1);
            let w5 = p.long_cache_write_5m_usd_per_mtok.unwrap_or(input * 1.25);
            let w1h = p.long_cache_write_1h_usd_per_mtok.unwrap_or(input * 2.0);
            Some((
                threshold,
                Band {
                    input: per_token(model, input)?,
                    output: per_token(model, output)?,
                    cache_hit: per_token(model, hit)?,
                    cache_write_5m: per_token(model, w5)?,
                    cache_write_1h: per_token(model, w1h)?,
                },
            ))
        }
        _ => None,
    };
    Ok(ModelPrices { base, long })
}

impl PriceTable {
    pub fn from_config(p: &PricesFile) -> Result<Self, PriceError> {
        let mut models = BTreeMap::new();
        for (name, prices) in &p.models {
            models.insert(name.clone(), model_prices(name, prices)?);
        }
        Ok(Self { models })
    }

    pub fn get(&self, model: &str) -> Result<&ModelPrices, PriceError> {
        self.models
            .get(model)
            .ok_or_else(|| PriceError::UnknownModel(model.to_string()))
    }

    /// Cost of one attempt's usage. The band is chosen by total prompt size.
    pub fn cost(&self, model: &str, u: &UsageRecord) -> Result<Pusd, PriceError> {
        let band = self.get(model)?.band_for(u.prompt_tokens());
        Ok([
            band.input.cost(u.input_tokens),
            band.cache_write_5m.cost(u.cache_creation_input_tokens),
            band.cache_hit.cost(u.cache_read_input_tokens),
            band.output.cost(u.output_tokens),
        ]
        .into_iter()
        .sum())
    }

    /// Cost of a response, summed over every billed attempt.
    pub fn cost_of(&self, resp: &LlmResponse) -> Result<Pusd, PriceError> {
        let mut total = Pusd::ZERO;
        for a in &resp.attempts {
            total = total.saturating_add(self.cost(&a.model, &a.usage)?);
        }
        Ok(total)
    }

    /// Upper bound for a call: every prompt token at the highest input-side
    /// price of the band the bound falls in, plus `max_output` at the output price.
    pub fn reservation(
        &self,
        model: &str,
        input_bound: u64,
        max_output: u32,
    ) -> Result<Pusd, PriceError> {
        let band = self.get(model)?.band_for(input_bound);
        Ok(band
            .max_input_side()
            .cost(input_bound)
            .saturating_add(band.output.cost(u64::from(max_output))))
    }

    pub fn models(&self) -> impl Iterator<Item = &str> {
        self.models.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_core::config::Config;

    fn table() -> PriceTable {
        let root = Config::find_root(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let cfg = Config::load_with_cluster_override(&root, None).unwrap();
        PriceTable::from_config(&cfg.prices).unwrap()
    }

    #[test]
    fn spec_examples_price_out() {
        let t = table();
        // Sonnet report: 12k in + 2k out ≈ $0.044 (spec §10.2).
        let report = UsageRecord {
            input_tokens: 12_000,
            output_tokens: 2_000,
            ..Default::default()
        };
        assert_eq!(
            t.cost("claude-sonnet-5-5", &report).unwrap().usd_string(),
            "$0.044000"
        );
        // Haiku cache read is a tenth of input: 100k tokens at $0.01/MTok.
        let cached = UsageRecord {
            cache_read_input_tokens: 100_000,
            ..Default::default()
        };
        assert_eq!(
            t.cost("claude-haiku-5-5", &cached).unwrap().usd_string(),
            "$0.001000"
        );
    }

    #[test]
    fn long_prompts_use_the_long_band() {
        let t = table();
        let long = UsageRecord {
            input_tokens: 150_000,
            ..Default::default()
        };
        assert_eq!(
            t.cost("claude-haiku-5-5", &long).unwrap().usd_string(),
            "$0.075000"
        );
    }

    #[test]
    fn reservation_bounds_any_settlement_for_the_same_bound() {
        let t = table();
        let res = t.reservation("claude-haiku-5-5", 4_000, 400).unwrap();
        for u in [
            UsageRecord {
                input_tokens: 4_000,
                output_tokens: 400,
                ..Default::default()
            },
            UsageRecord {
                cache_creation_input_tokens: 4_000,
                output_tokens: 400,
                ..Default::default()
            },
            UsageRecord {
                cache_read_input_tokens: 3_000,
                input_tokens: 1_000,
                output_tokens: 400,
                ..Default::default()
            },
        ] {
            assert!(t.cost("claude-haiku-5-5", &u).unwrap() <= res);
        }
        assert!(matches!(
            t.reservation("nope", 1, 1),
            Err(PriceError::UnknownModel(_))
        ));
    }
}
