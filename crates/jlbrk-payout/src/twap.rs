//! The pre-open TWAP (spec §9.4): sample the token's USD price every
//! `twap_interval_secs`, and at betting open average the window that ends
//! there. The whole series, its sources and slots go into `TwapComputed`.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use jlbrk_core::canon::canonicalize;
use jlbrk_core::event::{TwapComputed, TwapSample};
use jlbrk_core::hash::b3;
use jlbrk_core::time::fmt_utc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Unix milliseconds.
    pub at_ms: i64,
    pub slot: u64,
    pub price_usd_e18: u128,
    pub sol_usd_e8: u64,
    pub source: String,
}

#[async_trait::async_trait]
pub trait PriceSource: Send + Sync {
    async fn sample(&self) -> Result<Sample, String>;
}

pub struct Sampler {
    samples: Mutex<VecDeque<Sample>>,
    keep_ms: i64,
}

impl Sampler {
    pub fn new(window_secs: u32) -> Self {
        Self {
            samples: Mutex::new(VecDeque::new()),
            keep_ms: i64::from(window_secs) * 2_000,
        }
    }

    pub fn push(&self, s: Sample) {
        let mut q = self.samples.lock().expect("sampler lock");
        let floor = s.at_ms - self.keep_ms;
        q.push_back(s);
        while q.front().is_some_and(|f| f.at_ms < floor) {
            q.pop_front();
        }
    }

    /// Samples with `start_ms <= at_ms < end_ms`.
    pub fn window(&self, start_ms: i64, end_ms: i64) -> Vec<Sample> {
        let q = self.samples.lock().expect("sampler lock");
        q.iter()
            .filter(|s| s.at_ms >= start_ms && s.at_ms < end_ms)
            .cloned()
            .collect()
    }

    pub async fn run(
        &self,
        source: &dyn PriceSource,
        interval_secs: u32,
        cancel: CancellationToken,
    ) {
        let mut tick = tokio::time::interval(Duration::from_secs(u64::from(interval_secs.max(1))));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tick.tick() => {}
            }
            match source.sample().await {
                Ok(s) => self.push(s),
                Err(e) => tracing::warn!("TWAP sample failed: {e}"),
            }
        }
    }
}

/// The TWAP over `[start_ms, end_ms)`, or why it cannot be computed.
pub fn compute(
    samples: &[Sample],
    start_ms: i64,
    end_ms: i64,
    min_samples: usize,
) -> Result<(u128, TwapComputed), String> {
    if samples.len() < min_samples {
        return Err(format!(
            "{} samples in the TWAP window, need {min_samples}",
            samples.len()
        ));
    }
    let secs = |ms: i64| u64::try_from((ms - start_ms) / 1_000).unwrap_or(0);
    let points: Vec<(u64, u128)> = samples
        .iter()
        .map(|s| (secs(s.at_ms), s.price_usd_e18))
        .collect();
    let p = jlbrk_fixed::twap_e18(&points, 0, secs(end_ms))
        .filter(|p| *p > 0)
        .ok_or("empty TWAP window")?;
    let series: Vec<TwapSample> = samples
        .iter()
        .map(|s| TwapSample {
            at: fmt_utc(chrono::DateTime::from_timestamp_millis(s.at_ms).unwrap_or_default()),
            slot: s.slot,
            price_usd_e18: s.price_usd_e18.to_string(),
            sol_usd_e8: s.sol_usd_e8.to_string(),
            source: s.source.clone(),
        })
        .collect();
    let samples_hash = b3(canonicalize(&series).map_err(|e| e.to_string())?.as_bytes());
    let sol_mean = samples
        .iter()
        .map(|s| u128::from(s.sol_usd_e8))
        .sum::<u128>()
        / samples.len() as u128;
    let mut sources: Vec<&str> = samples.iter().map(|s| s.source.as_str()).collect();
    sources.dedup();
    let utc = |ms: i64| fmt_utc(chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default());
    Ok((
        p,
        TwapComputed {
            p_twap_usd_e18: p.to_string(),
            window_start: utc(start_ms),
            window_end: utc(end_ms),
            samples: samples.len() as u32,
            source: sources.join("+"),
            sol_usd_e8: sol_mean.to_string(),
            samples_hash,
            series,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(at_ms: i64, price: u128) -> Sample {
        Sample {
            at_ms,
            slot: 1,
            price_usd_e18: price,
            sol_usd_e8: 15_000_000_000,
            source: "curve".into(),
        }
    }

    #[test]
    fn time_weighted_over_the_window_ending_at_open() {
        let (p, t) = compute(&[s(0, 100), s(90_000, 200)], 0, 120_000, 2).unwrap();
        assert_eq!(p, (100 * 90 + 200 * 30) / 120);
        assert_eq!(t.samples, 2);
        assert_eq!(t.series.len(), 2);
        assert_eq!(t.window_end, "1970-01-01T00:02:00.000Z");
        assert!(jlbrk_core::hash::is_well_formed(&t.samples_hash));
        assert!(
            compute(&[s(0, 100)], 0, 120_000, 2).is_err(),
            "too few samples"
        );
    }

    #[test]
    fn the_sampler_keeps_two_windows_and_filters_by_time() {
        let sm = Sampler::new(120);
        for i in 0..100 {
            sm.push(s(i * 5_000, 1));
        }
        // 100 samples over 495 s; only the last 240 s are kept.
        let all = sm.window(0, i64::MAX);
        assert!(all.first().unwrap().at_ms >= 495_000 - 240_000);
        assert_eq!(sm.window(400_000, 460_000).len(), 12);
    }
}
