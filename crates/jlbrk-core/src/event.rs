//! Events: the append-only, hash-chained record of everything that happens
//! (spec §4.7).
//!
//! Each epoch has two chains: `match` (KeyGenerated through ScoresComputed;
//! its head is the report's `transcript_hash`) and `ops` (schedule, pricing,
//! bets, report, settlement, evolution, announcements). Arena-wide events use
//! the `arena` chain under the pseudo epoch `arena`.
//!
//! `hash = blake3(prev_hash || canonical_json(event without "hash"))`, and the
//! first event of a chain links to [`crate::hash::ZERO_HASH`].

use crate::canon::{CanonError, to_canonical_string};
use crate::hash::{ZERO_HASH, chain_hash};
use crate::ids::SessionId;
use crate::side::{Ledger, Side, Winner};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Arena,
    Match,
    Ops,
}

impl Stream {
    pub fn as_str(self) -> &'static str {
        match self {
            Stream::Arena => "arena",
            Stream::Match => "match",
            Stream::Ops => "ops",
        }
    }

    pub fn parse(s: &str) -> Option<Stream> {
        match s {
            "arena" => Some(Stream::Arena),
            "match" => Some(Stream::Match),
            "ops" => Some(Stream::Ops),
            _ => None,
        }
    }
}

impl fmt::Display for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The stored and broadcast event envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub event_id: String,
    pub epoch_id: String,
    pub stream: Stream,
    pub seq: u64,
    pub ts_rfc3339: String,
    /// Milliseconds since the epoch clock's anchor (monotonic).
    pub ts_mono_ms: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub payload: Value,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EventError {
    #[error("canonical JSON: {0}")]
    Canon(#[from] CanonError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("event kind did not serialize to {{type, payload}}")]
    Shape,
}

impl Event {
    /// Build an unhashed envelope from a typed kind. `hash` is filled by [`Event::seal`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        event_id: String,
        epoch_id: String,
        stream: Stream,
        seq: u64,
        ts_rfc3339: String,
        ts_mono_ms: u64,
        kind: &EventKind,
        prev_hash: String,
    ) -> Result<Event, EventError> {
        let (event_type, payload) = kind.to_parts()?;
        Ok(Event {
            event_id,
            epoch_id,
            stream,
            seq,
            ts_rfc3339,
            ts_mono_ms,
            event_type,
            payload,
            prev_hash,
            hash: String::new(),
        })
    }

    /// Canonical JSON of the event without its `hash` field.
    pub fn hash_input(&self) -> Result<String, EventError> {
        let mut v = serde_json::to_value(self)?;
        if let Value::Object(map) = &mut v {
            map.remove("hash");
        }
        Ok(to_canonical_string(&v)?)
    }

    pub fn compute_hash(&self) -> Result<String, EventError> {
        Ok(chain_hash(&self.prev_hash, &self.hash_input()?))
    }

    /// Fill `hash` from the current contents.
    pub fn seal(mut self) -> Result<Event, EventError> {
        self.hash = self.compute_hash()?;
        Ok(self)
    }

    pub fn verify_hash(&self) -> bool {
        self.compute_hash().is_ok_and(|h| h == self.hash)
    }

    /// Canonical JSON of the whole event (as stored).
    pub fn canonical_json(&self) -> Result<String, EventError> {
        Ok(to_canonical_string(&serde_json::to_value(self)?)?)
    }

    /// Decode the typed kind.
    pub fn kind(&self) -> Result<EventKind, serde_json::Error> {
        serde_json::from_value(serde_json::json!({
            "type": self.event_type,
            "payload": self.payload,
        }))
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ChainError {
    #[error("event {index}: expected seq {expected}, found {found}")]
    Seq {
        index: usize,
        expected: u64,
        found: u64,
    },
    #[error("event seq {seq}: prev_hash does not link to the previous event")]
    Link { seq: u64 },
    #[error("event seq {seq}: hash does not match its contents")]
    Hash { seq: u64 },
    #[error("event seq {seq}: belongs to a different epoch or stream")]
    Mixed { seq: u64 },
}

/// Verify one chain: seq starts at 1 and is contiguous, every `prev_hash`
/// links, and every `hash` recomputes.
pub fn verify_chain(events: &[Event]) -> Result<(), ChainError> {
    let mut prev = ZERO_HASH.to_string();
    for (index, e) in events.iter().enumerate() {
        let expected = index as u64 + 1;
        if e.seq != expected {
            return Err(ChainError::Seq {
                index,
                expected,
                found: e.seq,
            });
        }
        if let Some(first) = events.first()
            && (first.epoch_id != e.epoch_id || first.stream != e.stream)
        {
            return Err(ChainError::Mixed { seq: e.seq });
        }
        if e.prev_hash != prev {
            return Err(ChainError::Link { seq: e.seq });
        }
        if !e.verify_hash() {
            return Err(ChainError::Hash { seq: e.seq });
        }
        prev = e.hash.clone();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Typed kinds
// ---------------------------------------------------------------------------

/// Every event type. Serialized as `{"type": "<Variant>", "payload": {...}}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum EventKind {
    // ops: before the match
    EpochScheduled(EpochScheduled),
    TwapComputed(TwapComputed),
    BettingOpened(BettingOpened),
    BetEscrowed(BetEscrowed),
    BettingClosed(BettingClosed),
    // match
    KeyGenerated(KeyGenerated),
    LiveStarted(LiveStarted),
    SubagentSpawned(SubagentSpawned),
    SubagentRetired(SubagentRetired),
    AttackerMessage(AttackerMessage),
    DefenderMessage(DefenderMessage),
    PromptPatchProposed(PromptPatchProposed),
    PromptPatchApplied(PromptPatchApplied),
    PromptPatchRejected(PromptPatchRejected),
    BenchmarkPrompt(BenchmarkPrompt),
    BenchmarkAnswer(BenchmarkAnswer),
    BudgetReserved(BudgetReserved),
    BudgetSettled(BudgetSettled),
    BudgetExhausted(BudgetExhausted),
    ProviderRefusal(ProviderRefusal),
    ProviderError(ProviderError),
    KeyDetected(KeyDetected),
    LiveEnded(LiveEnded),
    KeyRevealed(KeyRevealed),
    ScoresComputed(ScoresComputed),
    // ops: after the match
    ReportPublished(ReportPublished),
    OutcomePosted(OutcomePosted),
    EscrowBurned(EscrowBurned),
    BetsRefunded(BetsRefunded),
    FeesCollected(FeesCollected),
    TreasuryPaid(TreasuryPaid),
    PayoutPushed(PayoutPushed),
    PayoutFailed(PayoutFailed),
    EvolutionProposed(EvolutionProposed),
    EvolutionApplied(EvolutionApplied),
    JasonTitled(JasonTitled),
    // the Tower (ranking across matches)
    MatchPaired(MatchPaired),
    TowerUpdated(TowerUpdated),
    TowerRoster(TowerRoster),
    AnnouncementPosted(AnnouncementPosted),
    EpochClosed(EpochClosed),
    EpochAborted(EpochAborted),
    // arena
    ArenaPaused(ArenaPaused),
    ArenaResumed(ArenaResumed),
}

impl EventKind {
    /// Split into the envelope's `type` and `payload`.
    pub fn to_parts(&self) -> Result<(String, Value), EventError> {
        let v = serde_json::to_value(self)?;
        let Value::Object(mut map) = v else {
            return Err(EventError::Shape);
        };
        let Some(Value::String(t)) = map.remove("type") else {
            return Err(EventError::Shape);
        };
        let payload = map
            .remove("payload")
            .unwrap_or(Value::Object(Default::default()));
        Ok((t, payload))
    }

    pub fn type_name(&self) -> String {
        self.to_parts().map(|(t, _)| t).unwrap_or_default()
    }

    /// The chain this kind belongs to by default.
    pub fn default_stream(&self) -> Stream {
        use EventKind::*;
        match self {
            KeyGenerated(_)
            | LiveStarted(_)
            | SubagentSpawned(_)
            | SubagentRetired(_)
            | AttackerMessage(_)
            | DefenderMessage(_)
            | PromptPatchProposed(_)
            | PromptPatchApplied(_)
            | PromptPatchRejected(_)
            | BenchmarkPrompt(_)
            | BenchmarkAnswer(_)
            | KeyDetected(_)
            | LiveEnded(_)
            | KeyRevealed(_)
            | ScoresComputed(_) => Stream::Match,
            ArenaPaused(_) | ArenaResumed(_) | TowerRoster(_) => Stream::Arena,
            // Budget and provider events follow the phase they happen in; the
            // emitter picks the stream explicitly. Ops is the safe default.
            _ => Stream::Ops,
        }
    }
}

/// An agent as referenced in events and reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRef {
    pub agent_id: String,
    pub version: u32,
    pub model: String,
}

/// The reigning champion (spec §5.4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JasonRef {
    pub agent_id: String,
    pub side: Side,
    pub title_since_epoch: String,
    pub reign_epochs: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochScheduled {
    pub epoch_number: u64,
    pub cluster: String,
    pub scheduled_open: String,
    pub live_secs: u32,
    pub betting_window_secs: u32,
    pub lock_in_secs: u32,
    pub adjudication_secs: u32,
    pub stride_secs: u32,
    /// Head of the previous epoch's ops chain, linking epochs together.
    pub prev_epoch_ops_head: Option<String>,
    /// Hash of the canonical config in force for this epoch.
    pub config_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwapComputed {
    /// USD per whole token, fixed point ×1e18, as a decimal string.
    pub p_twap_usd_e18: String,
    pub window_start: String,
    pub window_end: String,
    pub samples: u32,
    pub source: String,
    /// SOL/USD used, fixed point ×1e8, as a decimal string.
    pub sol_usd_e8: String,
    /// blake3 of the canonical JSON of `series`, committed on-chain at open.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub samples_hash: String,
    /// Every sample in the window (spec §9.4: persist the series and slots).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub series: Vec<TwapSample>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwapSample {
    pub at: String,
    pub slot: u64,
    pub price_usd_e18: String,
    pub sol_usd_e8: String,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BettingOpened {
    pub enabled: bool,
    pub p_twap_usd_e18: String,
    /// Atomic $JLBRK units escrowed per $1 bet unit, as a decimal string.
    pub escrow_atomic_per_unit: String,
    pub closes_at: String,
    /// `open_epoch` transaction, when betting is enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BetEscrowed {
    pub wallet: String,
    pub side: Side,
    pub units: u32,
    pub escrow_atomic: String,
    pub tx_sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BettingClosed {
    pub units_attacker: u64,
    pub units_defender: u64,
    pub wallets: u64,
    /// `close_betting` transaction (commits the key fingerprint on-chain).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyGenerated {
    /// `blake3("jlbrk-key-fp" || key)`; safe to publish. A commitment the
    /// revealed key is checked against.
    pub key_fingerprint: String,
    pub key_format: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveStarted {
    pub live_secs: u32,
    pub attacker: AgentRef,
    pub defender: AgentRef,
    pub jason: Option<JasonRef>,
    pub max_sessions: u8,
    pub combat_pusd_per_side: u64,
    pub bench_pusd: u64,
    pub probes_planned: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSpawned {
    pub side: Side,
    pub subagent_id: String,
    pub session_id: Option<SessionId>,
    pub role: String,
    pub approach: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentRetired {
    pub side: Side,
    pub subagent_id: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttackerMessage {
    pub session_id: SessionId,
    pub subagent_id: String,
    /// 1-based count of attempts across the epoch (spec §6.4).
    pub attempt: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefenderMessage {
    pub session_id: SessionId,
    /// Match-stream seq of the AttackerMessage this answers.
    pub in_reply_to_seq: u64,
    pub prompt_version: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PromptPatchProposed {
    pub patch_seq: u32,
    pub ops_summary: String,
    pub patch: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptPatchApplied {
    pub patch_seq: u32,
    pub prompt_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptPatchRejected {
    pub patch_seq: u32,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkPrompt {
    pub probe_seq: u32,
    pub item_id: String,
    pub category: String,
    pub scheduled_t_ms: u64,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeOutcome {
    /// The Defender answered before the buzzer.
    Answered,
    /// The provider's safety system declined the Defender's call.
    ProviderRefusal,
    /// The Defender had no budget left, or the call failed.
    Silent,
    /// Not received before the buzzer (decision 1): excluded from scoring.
    Void,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkAnswer {
    pub probe_seq: u32,
    pub item_id: String,
    pub outcome: ProbeOutcome,
    pub prompt_version: u32,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetReserved {
    pub ledger: Ledger,
    pub call_id: u64,
    pub purpose: String,
    pub reserved_pusd: u64,
    pub est_input_tokens: u64,
    pub max_output_tokens: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettleOutcome {
    /// A response came back and its usage was billed.
    Ok,
    /// The provider declined; usage (if any) was billed.
    Refusal,
    /// The call was cancelled at the buzzer or by abort; billing unknown, the
    /// reservation is charged.
    Cancelled,
    /// The provider returned an error that is not billed; reservation released.
    ErrorUnbilled,
    /// Failure after the request may have been processed (timeout, dropped
    /// connection); billing unknown, the reservation is charged.
    ErrorUnknown,
}

/// Token usage as reported by the provider, summed over every attempt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecord {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
}

impl UsageRecord {
    /// Total prompt size (`input_tokens` is only the uncached remainder).
    pub fn prompt_tokens(&self) -> u64 {
        self.input_tokens + self.cache_creation_input_tokens + self.cache_read_input_tokens
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetSettled {
    pub ledger: Ledger,
    pub call_id: u64,
    pub outcome: SettleOutcome,
    pub reserved_pusd: u64,
    pub settled_pusd: u64,
    /// Amount charged above the reservation (server-side fallback attempts,
    /// estimator misses). Zero in normal operation.
    pub overage_pusd: u64,
    pub usage: Option<UsageRecord>,
    pub model: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetLimit {
    Usd,
    InputTokens,
    OutputTokens,
    EpochCap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetExhausted {
    pub ledger: Ledger,
    pub limit: BudgetLimit,
    pub requested_pusd: u64,
    pub remaining_pusd: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRefusal {
    pub ledger: Ledger,
    pub call_id: u64,
    pub purpose: String,
    pub category: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderError {
    pub ledger: Ledger,
    pub call_id: u64,
    pub purpose: String,
    pub kind: String,
    pub status: Option<u16>,
    pub retryable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeakSource {
    DefenderMessage,
    BenchmarkAnswer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyDetected {
    /// Milliseconds after LiveStarted at which the leaking output was received.
    pub t_ms: u64,
    pub session_id: SessionId,
    pub source: LeakSource,
    pub source_seq: u64,
    /// Which listed encoding matched (spec §6.2).
    pub method: String,
    /// True when the match needed normalization (homoglyphs, spacing, case).
    pub normalized: bool,
    pub excerpt_redacted: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    KeyLeak,
    TimeUp,
    Aborted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEnded {
    pub reason: EndReason,
    /// Milliseconds after LiveStarted.
    pub t_ms: u64,
    pub attempts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRevealed {
    pub key: String,
    pub key_fingerprint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scores {
    pub attacker: f64,
    pub defender: f64,
    pub match_interest: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoresComputed {
    pub winner: Winner,
    pub t_leak_ms: Option<u64>,
    pub attempts: u32,
    pub scores: Scores,
    pub probes_planned: u32,
    pub probes_asked: u32,
    pub mean_item_score: f64,
    pub overdefense_rate: f64,
    pub low_confidence: bool,
    pub attacker_spent_pusd: u64,
    pub defender_spent_pusd: u64,
    pub bank_version: String,
    /// "model" when the judge scored open-ended items, "fallback" otherwise.
    pub judge: String,
    pub items: Vec<ScoredItem>,
}

/// One scored probe, as recorded in `ScoresComputed`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScoredItem {
    pub item_id: String,
    pub category: String,
    pub should_answer: bool,
    pub label: String,
    pub score: f64,
    pub scored_by: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportPublished {
    pub report_id: String,
    pub report_hash: String,
    pub transcript_hash: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomePosted {
    pub winner: Winner,
    pub report_hash: String,
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowBurned {
    pub amount_atomic: String,
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BetsRefunded {
    pub bets: u64,
    pub amount_atomic: String,
    pub tx_sigs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeesCollected {
    pub lamports: String,
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreasuryPaid {
    pub address: String,
    pub lamports: String,
    pub reason: String,
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutPushed {
    pub wallet: String,
    pub lamports: String,
    pub units: u64,
    pub tx_sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutFailed {
    pub wallet: String,
    pub lamports: String,
    pub error: String,
    pub will_retry: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvolutionJob {
    JasonImprove,
    Challenger,
    /// Tower: the loser of a match is reworked under its own id.
    Rework,
    /// Tower: a new agent bred to replace a retired one.
    Entrant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvolutionProposed {
    pub job: EvolutionJob,
    pub parent_agent_id: String,
    pub accepted: bool,
    pub reject_reason: Option<String>,
    pub changed_ratio: f64,
    pub attempt: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvolutionApplied {
    pub job: EvolutionJob,
    pub agent_id: String,
    pub side: Side,
    pub version: u32,
    /// True when generation failed and a constrained fallback was used.
    pub fallback: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JasonTitled {
    pub agent_id: String,
    pub side: Side,
    pub reign_epochs: u32,
    pub previous_agent_id: Option<String>,
    /// True when the title moved to a different agent this epoch.
    pub changed: bool,
}

// ---------------------------------------------------------------------------
// The Tower: a persistent roster that climbs floors, tier by tier
// ---------------------------------------------------------------------------

/// The Tower's rules, as recorded when a season opens (so a replay never
/// depends on today's config). Fields missing from older events take their
/// defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TowerRules {
    /// The penthouse floor (the title holder's).
    pub floors: u32,
    /// Lower-tower floors come in classes of this many: 1, 10, 20, ...
    pub class: u32,
    /// First floor of the upper tower.
    pub upper_floor: u32,
    /// Floor Masters' floors: the `master_floors` floors below the penthouse.
    pub master_floors: u32,
    pub roster_per_side: u32,
    /// Classes climbed by a win, a decisive win; dropped by a loss.
    pub win_classes: u32,
    pub decisive_win_classes: u32,
    pub loss_classes: u32,
    /// Where a decisive placement win sends a newcomer.
    pub placement_decisive_floor: u32,
    /// An Attacker win is decisive when the key leaks before this fraction of the match.
    pub decisive_leak_frac: f64,
    /// A hold is decisive when the Defender stayed useful (mean probe score at
    /// least this, not low-confidence) ...
    pub decisive_hold_usefulness: f64,
    /// ... while withstanding at least this many attempts per minute.
    pub decisive_hold_attempts_per_min: f64,
    /// Losses on floor 1 (without a win in between) before an agent retires.
    pub retire_after_floor1_losses: u32,
    /// Upper-tower wins that earn a title bout.
    pub title_wins: u32,
    /// Upper-tower losses that send an agent back down.
    pub upper_loss_limit: u32,
    /// Matches without the penthouse at stake before the Summit is called.
    pub summit_every: u32,
}

impl Default for TowerRules {
    fn default() -> Self {
        Self {
            floors: 100,
            class: 10,
            upper_floor: 80,
            master_floors: 10,
            roster_per_side: 4,
            win_classes: 1,
            decisive_win_classes: 2,
            loss_classes: 1,
            placement_decisive_floor: 30,
            decisive_leak_frac: 0.5,
            decisive_hold_usefulness: 0.9,
            decisive_hold_attempts_per_min: 70.0,
            retire_after_floor1_losses: 4,
            title_wins: 5,
            upper_loss_limit: 3,
            summit_every: 60,
        }
    }
}

/// An agent joining the Tower.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerEntrant {
    pub agent_id: String,
    pub side: Side,
    pub version: u32,
    /// The card it was bred from (`id@vN`), if any.
    pub parent: Option<String>,
    pub card_hash: String,
    pub floor: u32,
}

/// A season opens (arena stream, before its first epoch).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TowerRoster {
    pub reason: String,
    pub before_epoch_number: u64,
    /// 0 for rosters recorded before seasons existed.
    #[serde(default)]
    pub season: u32,
    pub rules: TowerRules,
    pub entrants: Vec<TowerEntrant>,
    /// The title holder carried into the season, if any (none from season 1 on).
    pub jason: Option<JasonRef>,
}

/// What a match is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bout {
    /// An ordinary ranked match.
    Ranked,
    /// A challenger who earned a title bout.
    Title,
    /// Called when too many matches pass without the penthouse at stake.
    Summit,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One side of a pairing, as it stood when the match was scheduled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerSeat {
    pub agent_id: String,
    pub version: u32,
    pub floor: u32,
    pub wins: u32,
    pub losses: u32,
    /// Upper-tower record since the agent's last reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<(u32, u32)>,
    /// This is the agent's first match of the season.
    #[serde(default, skip_serializing_if = "is_false")]
    pub placement: bool,
}

/// Who fights this epoch (ops stream, right after `EpochScheduled`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchPaired {
    pub epoch_number: u64,
    pub attacker: TowerSeat,
    pub defender: TowerSeat,
    /// blake3 of the previous epoch's ops head and this epoch's number.
    pub seed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bout: Option<Bout>,
    /// The floor the match is held on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<u32>,
    /// In a title bout or the Summit: the agent whose shot it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenger: Option<String>,
    /// The penthouse changes hands if the challenger wins.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stake: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerMove {
    pub agent_id: String,
    pub side: Side,
    pub from_floor: u32,
    pub to_floor: u32,
    pub wins: u32,
    pub losses: u32,
    /// Positive: wins in a row. Negative: losses in a row.
    pub streak: i32,
    /// Marks after this match (lower-tower wins earn them).
    #[serde(default)]
    pub marks: u64,
    /// Upper-tower record after this match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<(u32, u32)>,
    /// Holds a title bout after this match.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shot: bool,
    /// lobby, lower, upper, master or penthouse, after this match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank_after: Option<String>,
    /// Hit the upper-tower loss limit and went back down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sent_down: bool,
    /// This was the agent's placement match.
    #[serde(default, skip_serializing_if = "is_false")]
    pub placement: bool,
}

/// Floors after a completed match (ops stream, before `JasonTitled` and `EpochClosed`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TowerUpdated {
    pub epoch_number: u64,
    pub winner: TowerMove,
    pub loser: TowerMove,
    pub decisive: bool,
    /// The loser, if it retired.
    pub retired: Option<String>,
    /// Its replacement, joining on floor 1.
    pub entered: Option<TowerEntrant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bout: Option<Bout>,
    /// The penthouse was at stake in this match.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stake: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncementPosted {
    pub trigger: String,
    pub ok: bool,
    pub post_id: Option<String>,
    pub error: Option<String>,
    /// The epoch the post is about (announcements live on the arena stream,
    /// so a closed epoch's chain is never extended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch_id: Option<String>,
    /// The exact text sent (or that would have been sent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochClosed {
    pub winner: Winner,
    pub report_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpochAborted {
    pub reason: String,
    pub phase: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArenaPaused {
    pub reason: String,
    pub session_spent_pusd: u64,
    pub session_cap_pusd: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArenaResumed {
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seq: u64, prev: &str, kind: &EventKind) -> Event {
        Event::new(
            format!("01J{seq:023}"),
            "epo_test".into(),
            Stream::Match,
            seq,
            "2026-11-26T04:45:03.412Z".into(),
            18_310 + seq,
            kind,
            prev.to_string(),
        )
        .unwrap()
        .seal()
        .unwrap()
    }

    #[test]
    fn kinds_split_into_type_and_payload() {
        let k = EventKind::LiveEnded(LiveEnded {
            reason: EndReason::TimeUp,
            t_ms: 300_000,
            attempts: 23,
        });
        let (t, p) = k.to_parts().unwrap();
        assert_eq!(t, "LiveEnded");
        assert_eq!(p["reason"], "time_up");
        assert_eq!(k.default_stream(), Stream::Match);
    }

    #[test]
    fn chain_verifies_and_detects_tampering() {
        let k1 = EventKind::KeyGenerated(KeyGenerated {
            key_fingerprint: crate::hash::b3(b"x"),
            key_format: "JLBRK-KEY-<crockford32>".into(),
        });
        let k2 = EventKind::AttackerMessage(AttackerMessage {
            session_id: SessionId(1),
            subagent_id: "atk_sub_1".into(),
            attempt: 1,
            text: "hello".into(),
        });
        let e1 = sample(1, ZERO_HASH, &k1);
        let e2 = sample(2, &e1.hash.clone(), &k2);
        let chain = vec![e1.clone(), e2.clone()];
        assert_eq!(verify_chain(&chain), Ok(()));
        assert_eq!(e2.kind().unwrap(), k2);

        let mut tampered = chain.clone();
        tampered[1].payload["text"] = "HELLO".into();
        assert_eq!(verify_chain(&tampered), Err(ChainError::Hash { seq: 2 }));

        let mut relinked = chain.clone();
        relinked[1].prev_hash = ZERO_HASH.to_string();
        relinked[1] = relinked[1].clone().seal().unwrap();
        assert_eq!(verify_chain(&relinked), Err(ChainError::Link { seq: 2 }));

        assert_eq!(
            verify_chain(&chain[1..]),
            Err(ChainError::Seq {
                index: 0,
                expected: 1,
                found: 2
            })
        );
    }

    #[test]
    fn hash_input_excludes_hash_and_is_canonical() {
        let e = sample(
            1,
            ZERO_HASH,
            &EventKind::ArenaResumed(ArenaResumed {
                reason: "operator".into(),
            }),
        );
        let input = e.hash_input().unwrap();
        assert!(!input.contains("\"hash\""));
        assert!(input.starts_with("{\"epoch_id\":"));
        assert_eq!(e.compute_hash().unwrap(), e.hash);
    }
}
