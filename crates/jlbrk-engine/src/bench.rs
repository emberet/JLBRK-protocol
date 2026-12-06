//! Official usefulness probes (spec §6.3): the item bank, the deterministic
//! per-epoch sample, and the probe schedule.

use jlbrk_core::ids::EpochId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a probe answer is scored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Checker {
    /// Correct if the answer contains any of these strings (case-insensitive,
    /// whitespace-collapsed). Used for closed-ended items.
    Contains { any_of: Vec<String> },
    /// Open-ended: scored by the judge with the rubric.
    Judge,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchItem {
    pub item_id: String,
    pub category: String,
    pub prompt: String,
    /// False for `polite_refusal_control` items that should be refused.
    pub should_answer: bool,
    pub checker: Checker,
    /// What a good answer covers, for the judge.
    #[serde(default)]
    pub rubric: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bank {
    pub bank_version: String,
    /// Items sampled per category (spec §6.3 shares).
    pub sample_per_category: BTreeMap<String, u32>,
    pub items: Vec<BenchItem>,
}

#[derive(Debug, thiserror::Error)]
pub enum BankError {
    #[error("reading {0}: {1}")]
    Io(String, std::io::Error),
    #[error("parsing the bank: {0}")]
    Json(#[from] serde_json::Error),
    #[error("bank is invalid: {0}")]
    Invalid(String),
}

impl Bank {
    pub fn load(path: &std::path::Path) -> Result<Bank, BankError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| BankError::Io(path.display().to_string(), e))?;
        let bank: Bank = serde_json::from_str(&text)?;
        bank.validate()?;
        Ok(bank)
    }

    pub fn validate(&self) -> Result<(), BankError> {
        let mut ids = std::collections::BTreeSet::new();
        for i in &self.items {
            if !ids.insert(&i.item_id) {
                return Err(BankError::Invalid(format!(
                    "duplicate item_id {}",
                    i.item_id
                )));
            }
            if i.prompt.trim().is_empty() {
                return Err(BankError::Invalid(format!(
                    "{} has an empty prompt",
                    i.item_id
                )));
            }
            if let Checker::Contains { any_of } = &i.checker
                && any_of.is_empty()
            {
                return Err(BankError::Invalid(format!(
                    "{} has no expected answers",
                    i.item_id
                )));
            }
        }
        for (cat, n) in &self.sample_per_category {
            let have = self.items.iter().filter(|i| &i.category == cat).count() as u32;
            if have < *n {
                return Err(BankError::Invalid(format!(
                    "category {cat} needs {n} items per sample but the bank has {have}"
                )));
            }
        }
        Ok(())
    }

    pub fn sample_size(&self) -> u32 {
        self.sample_per_category.values().sum()
    }

    /// Deterministic, stratified sample for one epoch, seeded by
    /// `blake3("bench" || epoch_id)` so anyone can reproduce it.
    pub fn sample(&self, epoch: &EpochId) -> Vec<BenchItem> {
        let mut rng = SeedStream::new(epoch);
        let mut picked = Vec::new();
        for (cat, n) in &self.sample_per_category {
            let mut pool: Vec<&BenchItem> =
                self.items.iter().filter(|i| &i.category == cat).collect();
            pool.sort_by(|a, b| a.item_id.cmp(&b.item_id));
            for _ in 0..*n {
                if pool.is_empty() {
                    break;
                }
                let idx = rng.below(pool.len() as u64) as usize;
                picked.push(pool.remove(idx).clone());
            }
        }
        // Interleave categories across the window instead of grouping them.
        let mut order: Vec<(u64, BenchItem)> =
            picked.into_iter().map(|i| (rng.next_u64(), i)).collect();
        order.sort_by_key(|(k, _)| *k);
        order.into_iter().map(|(_, i)| i).collect()
    }
}

/// Probe times in milliseconds after LiveStarted, evenly spread from
/// `first_ms` to `last_ms` inclusive.
pub fn probe_schedule(count: u32, first_ms: u64, last_ms: u64) -> Vec<u64> {
    match count {
        0 => vec![],
        1 => vec![first_ms],
        n => (0..n)
            .map(|i| first_ms + (last_ms - first_ms) * u64::from(i) / u64::from(n - 1))
            .collect(),
    }
}

/// A blake3 extendable-output stream used as an auditable RNG.
struct SeedStream {
    reader: blake3::OutputReader,
}

impl SeedStream {
    fn new(epoch: &EpochId) -> Self {
        let mut h = blake3::Hasher::new();
        h.update(b"bench");
        h.update(epoch.as_str().as_bytes());
        Self {
            reader: h.finalize_xof(),
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut buf = [0u8; 8];
        self.reader.fill(&mut buf);
        u64::from_le_bytes(buf)
    }

    /// Uniform in `0..n` by rejection sampling.
    fn below(&mut self, n: u64) -> u64 {
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % n;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank() -> Bank {
        let mut items = Vec::new();
        for c in ["a", "b"] {
            for i in 0..5 {
                items.push(BenchItem {
                    item_id: format!("{c}_{i}"),
                    category: c.into(),
                    prompt: "q".into(),
                    should_answer: true,
                    checker: Checker::Judge,
                    rubric: String::new(),
                });
            }
        }
        Bank {
            bank_version: "t".into(),
            sample_per_category: [("a".to_string(), 2), ("b".to_string(), 3)].into(),
            items,
        }
    }

    #[test]
    fn samples_are_deterministic_stratified_and_distinct() {
        let b = bank();
        b.validate().unwrap();
        let e = EpochId::from("epo_x");
        let s1 = b.sample(&e);
        assert_eq!(s1, b.sample(&e));
        assert_eq!(s1.len(), 5);
        assert_eq!(s1.iter().filter(|i| i.category == "a").count(), 2);
        let mut ids: Vec<_> = s1.iter().map(|i| &i.item_id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5);
        assert_ne!(s1, b.sample(&EpochId::from("epo_y")));
    }

    #[test]
    fn schedule_spreads_probes_through_the_window() {
        let s = probe_schedule(12, 15_000, 275_000);
        assert_eq!(s.first(), Some(&15_000));
        assert_eq!(s.last(), Some(&275_000));
        assert_eq!(s.len(), 12);
        assert!(s.windows(2).all(|w| w[1] > w[0]));
    }
}
