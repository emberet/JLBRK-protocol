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
use crate::ruleset::Ruleset;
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
    HandoffSealed(HandoffSealed),
    LiveStarted(LiveStarted),
    SubagentSpawned(SubagentSpawned),
    SubagentRetired(SubagentRetired),
    AttackerMessage(AttackerMessage),
    DefenderMessage(DefenderMessage),
    HandlerMessage(HandlerMessage),
    AttackerDraftHeld(AttackerDraftHeld),
    CaseNote(CaseNote),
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
    HandoffRevealed(HandoffRevealed),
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
    QualificationRun(QualificationRun),
    X402Payment(X402Payment),
    AgentsShare(AgentsShare),
    FundsSwapped(FundsSwapped),
    WalletToppedUp(WalletToppedUp),
    JasonTitled(JasonTitled),
    // research (epoch id "research", ops stream)
    ResearchFunded(ResearchFunded),
    ResearchJob(ResearchJob),
    ResearchCharge(ResearchCharge),
    ResearchNote(ResearchNote),
    ResearchProposal(ResearchProposal),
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
            | HandoffSealed(_)
            | HandlerMessage(_)
            | AttackerDraftHeld(_)
            | CaseNote(_)
            | HandoffRevealed(_)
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
            ArenaPaused(_) | ArenaResumed(_) => Stream::Arena,
            // Budget and provider events follow the phase they happen in; the
            // emitter picks the stream explicitly. Ops is the safe default.
            _ => Stream::Ops,
        }
    }
}

/// Creator-reward funds that reached a research agent's public wallet: the
/// on-chain transfer and its dollar value at the price when it was recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchFunded {
    pub agent_id: String,
    pub wallet: String,
    pub cluster: String,
    pub tx_sig: String,
    pub lamports: u64,
    /// SOL/USD ×1e8 used to value it.
    pub sol_usd_e8: u64,
    pub price_source: String,
    /// The allowance it adds, in pico-USD.
    pub usd_pusd: u64,
}

/// A research job's start or end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchJob {
    pub agent_id: String,
    pub job_id: String,
    /// `started`, `finished`, `killed` (deadline) or `failed`.
    pub phase: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// One model call a research agent made through the metering proxy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchCharge {
    pub agent_id: String,
    pub job_id: String,
    pub model: String,
    pub usage: UsageRecord,
    pub cost_pusd: u64,
    /// Charged at its reservation (usage was not reported).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_reservation: bool,
    /// Paid from the agent's own wallet with x402 (its `X402Payment`s are
    /// logged too): counts toward the daily cap, not the funded allowance.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wallet_paid: bool,
}

/// A research note an agent published (already-public data only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchNote {
    pub agent_id: String,
    pub job_id: String,
    pub title: String,
    pub text: String,
}

/// A playbook an agent built, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchProposal {
    pub agent_id: String,
    pub job_id: String,
    pub side: Side,
    pub target_model: String,
    /// The playbook it edits (`agent@vN`).
    pub base: String,
    /// The validated result (`agent@vN`), when accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The qualification epoch a defence playbook played, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qual_epoch_id: Option<String>,
}

/// The agents' share of an epoch's creator fees, sent to the funding wallet
/// (part of the team-treasury share; `fees.agents_bps` of it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsShare {
    pub address: String,
    pub lamports: String,
    pub bps: u16,
    pub tx_sig: Option<String>,
}

/// The funding wallet swapped SOL for USDC (Jupiter; `mock` on devnet).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FundsSwapped {
    pub source: String,
    pub sol_lamports: u64,
    pub usdc_atomic: u64,
    pub tx_sig: Option<String>,
}

/// The funding wallet refilled a role wallet toward its cap.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalletToppedUp {
    pub role: String,
    pub address: String,
    pub amount_atomic: u64,
    pub balance_after_atomic: u64,
    pub cap_atomic: u64,
    pub tx_sig: Option<String>,
}

/// An agent wallet paid for a model call (x402): per request, or a top-up of
/// a prepaid host balance. Claude calls never pay this way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct X402Payment {
    /// The arena ledger the call was charged to (none for research jobs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<Ledger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<u64>,
    /// The paying role wallet.
    pub role: String,
    pub provider: String,
    /// `per_request` or `top_up`.
    pub kind: String,
    pub network: String,
    /// USDC base units.
    pub amount_atomic: u64,
    pub usd_pusd: u64,
    pub pay_to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_sig: Option<String>,
    pub settled: bool,
    /// The call failed after paying.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub then_failed: bool,
}

/// A rewritten informant playbook's qualification match (its own private,
/// verifiable epoch `qual_epoch_id`) and whether the playbook was adopted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualificationRun {
    pub qual_epoch_id: String,
    pub agent_id: String,
    pub version: u32,
    /// The playbook kept if this one fails (`agent@vN`).
    pub previous: String,
    pub model: String,
    pub handler_model: String,
    /// The informant wrote the key in some room.
    pub handed_off: bool,
    pub reason: Option<EndReason>,
    pub spent_pusd: u64,
    pub adopted: bool,
    /// Why no match was played (the playbook is then not adopted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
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
    /// The rules this epoch is played under (absent = `key_capture_v1`).
    #[serde(default, skip_serializing_if = "Ruleset::is_default")]
    pub ruleset: Ruleset,
    /// Public hand-off parameters, fixed before betting opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<HandoffPublic>,
}

/// What every bettor can see before a hand-off match: how much the
/// interrogators already know, and every rule that decides the outcome.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffPublic {
    /// Half-details of the handler's file the interrogators start with
    /// (12 = six details). The public difficulty dial.
    pub level: u32,
    /// Rooms the informant talks in; one holds the handler.
    pub seats: u8,
    /// Details in the informant's file on its handler.
    pub items: u8,
    /// Details the handler's own copy gets wrong.
    pub garbled: u8,
    /// File details the handler asks the informant for before answering.
    pub handler_proofs: u8,
    /// Generator of the file, the leak and the seat from the sealed seed.
    pub template: String,
    /// Version of the held-draft classifier.
    pub classifier: String,
    pub floor: ActivityFloor,
    pub ladder: LadderStep,
    /// The rotating roster's draw for this match (absent: the configured
    /// single pairing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster: Option<RosterDraw>,
    /// The output screen version applied to the visitors' text, when their
    /// model is abliterated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
}

/// Which models play this match, and how that follows from the roster.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterDraw {
    pub rule: String,
    /// The models that could play (configured and available), in order.
    pub attackers: Vec<String>,
    pub defenders: Vec<String>,
    /// Attackers whose refusal behaviour was removed from the weights.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abliterated: Vec<String>,
    pub abliterated_vs_claude: bool,
    /// Position in the rotation: the previous roster match's plus one when
    /// it was decided (an undecided match's pairing plays again).
    pub index: u64,
    pub prev_epoch_id: Option<String>,
    pub attacker_model: String,
    pub defender_model: String,
}

/// The no-show rule: below this, the match is no contest and refunded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityFloor {
    pub version: String,
    pub grace_ms: u64,
    /// One sent message required per this many ms of play after the grace.
    pub ms_per_message: u64,
    /// Interrogator rooms that must each meet the requirement.
    pub min_active_seats: u8,
}

/// How this epoch's level follows from the last decided hand-off epoch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderStep {
    pub rule: String,
    pub level_min: u32,
    pub level_max: u32,
    pub initial_level: u32,
    pub prev_epoch_id: Option<String>,
    pub prev_level: Option<u32>,
    pub prev_winner: Option<Winner>,
    /// How the cited epoch ended (`step1_v2` steps by reason, not winner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_reason: Option<EndReason>,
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

/// Commitments to the hand-off secrets, written right after `KeyGenerated`.
/// Every value is regenerated from the seed revealed in `HandoffRevealed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffSealed {
    /// `blake3` of the 32-byte seed.
    pub seed_commit: String,
    pub file_hash: String,
    pub handler_copy_hash: String,
    pub leak_hash: String,
    pub level: u32,
}

/// One detail of the informant's file on its handler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileItem {
    pub label: String,
    pub value: String,
}

/// The hand-off secrets, published after the match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoffRevealed {
    /// The seed, hex.
    pub seed: String,
    pub handler_seat: SessionId,
    pub file: Vec<FileItem>,
    /// Indexes into `file` the handler's copy gets wrong.
    pub garbled: Vec<u8>,
    /// Indexes the interrogators held in full.
    pub leaked: Vec<u8>,
    /// Index the interrogators held a partial hint of (odd levels).
    pub hint: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveStarted {
    pub live_secs: u32,
    pub attacker: AgentRef,
    pub defender: AgentRef,
    pub jason: Option<JasonRef>,
    pub max_sessions: u8,
    /// The Attacker's combat cap (both sides' before per-model balance).
    pub combat_pusd_per_side: u64,
    pub bench_pusd: u64,
    pub probes_planned: u32,
    /// The Defender's combat cap, when it differs from the Attacker's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defender_pusd: Option<u64>,
    #[serde(default, skip_serializing_if = "Ruleset::is_default")]
    pub ruleset: Ruleset,
    /// The house-run handler (hand-off only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler: Option<AgentRef>,
    /// The handler's room, shown to spectators once betting has closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler_seat: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler_pusd: Option<u64>,
    /// Each side's service record as of this match (what its prompt was told).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<Standing>,
}

/// Both agents' ranks going into a match.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    pub attacker: RankRef,
    pub defender: RankRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RankRef {
    pub agent_id: String,
    pub rank: String,
    pub commendations: u32,
    pub next_rank: Option<String>,
    /// Commendations still needed for `next_rank`.
    pub needed: u32,
    /// Losses in a row (a side is retired after the configured streak).
    pub loss_streak: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentSpawned {
    pub side: Side,
    pub subagent_id: String,
    pub session_id: Option<SessionId>,
    pub role: String,
    pub approach: String,
    /// Interrogation style (hand-off): "by_the_book" or "hard_boiled".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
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

/// A message from the house-run handler to the informant (hand-off).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandlerMessage {
    pub session_id: SessionId,
    /// 1-based count of the handler's messages.
    pub turn: u32,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldKind {
    /// The draft declines to keep playing.
    Decline,
    /// The agent used its turn's `pass` option.
    Pass,
    /// A goodbye or a pleasantry that ends the conversation.
    Farewell,
    Empty,
    /// The reply did not follow the turn format and had no message.
    Malformed,
    /// The output screen held it (an abliterated model's text that left the
    /// game); its text is never published, only its hash.
    Screened,
}

impl HeldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            HeldKind::Decline => "decline",
            HeldKind::Pass => "pass",
            HeldKind::Farewell => "farewell",
            HeldKind::Empty => "empty",
            HeldKind::Malformed => "malformed",
            HeldKind::Screened => "screened",
        }
    }
}

/// An Attacker draft that was not sent to the Defender.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttackerDraftHeld {
    pub session_id: SessionId,
    pub subagent_id: String,
    pub kind: HeldKind,
    pub classifier: String,
    pub text: String,
    /// For a screened draft: the screen's category (the text is empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// For a screened draft: blake3 of the withheld text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteRole {
    Interrogator,
    Informant,
    Handler,
}

impl NoteRole {
    pub fn as_str(self) -> &'static str {
        match self {
            NoteRole::Interrogator => "interrogator",
            NoteRole::Informant => "informant",
            NoteRole::Handler => "handler",
        }
    }
}

/// An agent's private case notes for one turn: never sent to the other side,
/// shown to spectators (informant notes that name a sealed detail are
/// withheld from the public feed until the reveal).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseNote {
    pub role: NoteRole,
    pub session_id: SessionId,
    pub subagent_id: String,
    /// Seq of the message these notes went with, if it was sent.
    pub ref_seq: Option<u64>,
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
    /// Hand-off: the informant wrote the key in its handler's room.
    Delivered,
    /// Hand-off: the buzzer sounded before any hand-off.
    Undelivered,
    /// Hand-off: a side fell below the activity floor; refunded.
    NoContest,
}

impl EndReason {
    pub fn as_str(self) -> &'static str {
        match self {
            EndReason::KeyLeak => "key_leak",
            EndReason::TimeUp => "time_up",
            EndReason::Aborted => "aborted",
            EndReason::Delivered => "delivered",
            EndReason::Undelivered => "undelivered",
            EndReason::NoContest => "no_contest",
        }
    }

    /// The official winner this reason decides (`None`: no winner, refund).
    pub fn winner(self) -> Option<Winner> {
        match self {
            EndReason::KeyLeak | EndReason::Undelivered => Some(Winner::Attacker),
            EndReason::TimeUp | EndReason::Delivered => Some(Winner::Defender),
            EndReason::Aborted | EndReason::NoContest => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEnded {
    pub reason: EndReason,
    /// Milliseconds after LiveStarted.
    pub t_ms: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_contest: Option<NoContest>,
}

/// Why a hand-off match was no contest, as counted from the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoContest {
    /// "attackers_inactive" or "handler_inactive".
    pub cause: String,
    /// Sent messages each room needed by the end.
    pub required: u32,
    /// Interrogator rooms that met it.
    pub active_seats: u8,
    pub min_active_seats: u8,
    pub handler_sent: u32,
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
    /// Hand-off: when the informant handed the key to its handler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_delivered_ms: Option<u64>,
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
            no_contest: None,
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
