//! UTC formatting and the epoch clock.
//!
//! Deadlines use a monotonic clock. Official wall-clock timestamps are derived
//! from one UTC anchor taken when the clock starts, plus monotonic elapsed time,
//! so timestamps never go backwards inside an epoch and follow tokio's paused
//! time in tests. The anchor is retaken for every epoch, which bounds drift
//! (and survives a laptop sleeping between epochs).

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use tokio::time::Instant;

pub type UtcTime = DateTime<Utc>;

/// RFC 3339 with millisecond precision and a `Z` suffix, for example
/// `2026-11-26T10:15:03.412Z`.
pub fn fmt_utc(t: UtcTime) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn parse_utc(s: &str) -> Result<UtcTime, chrono::ParseError> {
    DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc))
}

/// A monotonic clock anchored to a UTC instant.
#[derive(Clone, Copy, Debug)]
pub struct EpochClock {
    utc_anchor: UtcTime,
    mono_anchor: Instant,
}

impl EpochClock {
    /// Start a clock whose zero is `utc_anchor` at the current monotonic instant.
    pub fn start(utc_anchor: UtcTime) -> Self {
        Self {
            utc_anchor,
            mono_anchor: Instant::now(),
        }
    }

    /// Start a clock anchored at the real current UTC time.
    pub fn start_now() -> Self {
        Self::start(Utc::now())
    }

    pub fn anchor_utc(&self) -> UtcTime {
        self.utc_anchor
    }

    pub fn anchor_instant(&self) -> Instant {
        self.mono_anchor
    }

    /// Milliseconds since the anchor.
    pub fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.mono_anchor.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Official UTC time now.
    pub fn now_utc(&self) -> UtcTime {
        self.utc_at_ms(self.elapsed_ms())
    }

    /// Official UTC time at `ms` after the anchor.
    pub fn utc_at_ms(&self, ms: u64) -> UtcTime {
        self.utc_anchor + TimeDelta::milliseconds(i64::try_from(ms).unwrap_or(i64::MAX))
    }

    /// The monotonic instant `ms` after the anchor.
    pub fn instant_at_ms(&self, ms: u64) -> Instant {
        self.mono_anchor + std::time::Duration::from_millis(ms)
    }

    /// Milliseconds from the anchor to `instant` (zero if before the anchor).
    pub fn ms_at(&self, instant: Instant) -> u64 {
        u64::try_from(
            instant
                .saturating_duration_since(self.mono_anchor)
                .as_millis(),
        )
        .unwrap_or(u64::MAX)
    }

    /// How far the anchored clock has drifted from the system UTC clock, in ms.
    /// Used by health checks; large values mean the machine slept or NTP stepped.
    pub fn drift_ms_vs_system(&self) -> i64 {
        (Utc::now() - self.now_utc()).num_milliseconds()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_format_has_millis_and_z() {
        let t = parse_utc("2026-11-26T10:15:03.412Z").unwrap();
        assert_eq!(fmt_utc(t), "2026-11-26T10:15:03.412Z");
        let t = parse_utc("2026-11-26T10:15:03+00:00").unwrap();
        assert_eq!(fmt_utc(t), "2026-11-26T10:15:03.000Z");
    }

    #[tokio::test(start_paused = true)]
    async fn epoch_clock_follows_paused_time() {
        let anchor = parse_utc("2026-11-26T04:44:00.000Z").unwrap();
        let clock = EpochClock::start(anchor);
        tokio::time::sleep(std::time::Duration::from_millis(18_310)).await;
        assert_eq!(clock.elapsed_ms(), 18_310);
        assert_eq!(fmt_utc(clock.now_utc()), "2026-11-26T04:44:18.310Z");
        assert_eq!(clock.ms_at(clock.instant_at_ms(5_000)), 5_000);
    }
}
