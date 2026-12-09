//! Configuration: `config/{cluster,budget,prices,arena}.toml` plus environment.
//!
//! Files are parsed strictly (unknown keys are errors). [`Config::issues`]
//! checks the cross-file invariants the spec relies on; the binaries refuse to
//! run with any `Severity::Error` issue.

use crate::canon::to_canonical_string;
use crate::hash::b3;
use crate::money::{MoneyError, Pusd, PusdPerToken};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DEVNET_GENESIS_HASH: &str = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
pub const MAINNET_GENESIS_HASH: &str = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClusterName {
    #[serde(rename = "devnet")]
    Devnet,
    #[serde(rename = "localnet")]
    Localnet,
    #[serde(rename = "mainnet-beta")]
    MainnetBeta,
}

impl ClusterName {
    pub fn as_str(self) -> &'static str {
        match self {
            ClusterName::Devnet => "devnet",
            ClusterName::Localnet => "localnet",
            ClusterName::MainnetBeta => "mainnet-beta",
        }
    }

    pub fn parse(s: &str) -> Option<ClusterName> {
        match s.trim() {
            "devnet" => Some(ClusterName::Devnet),
            "localnet" => Some(ClusterName::Localnet),
            "mainnet-beta" | "mainnet" => Some(ClusterName::MainnetBeta),
            _ => None,
        }
    }

    pub fn is_mainnet(self) -> bool {
        self == ClusterName::MainnetBeta
    }

    /// The directory under `data/` that holds this cluster's state.
    pub fn data_dir_name(self) -> &'static str {
        match self {
            ClusterName::Devnet => "devnet",
            ClusterName::Localnet => "localnet",
            ClusterName::MainnetBeta => "mainnet",
        }
    }

    /// Genesis hash an RPC endpoint for this cluster must report. Localnet
    /// validators make a fresh genesis, so there is nothing to pin.
    pub fn expected_genesis_hash(self) -> Option<&'static str> {
        match self {
            ClusterName::Devnet => Some(DEVNET_GENESIS_HASH),
            ClusterName::MainnetBeta => Some(MAINNET_GENESIS_HASH),
            ClusterName::Localnet => None,
        }
    }
}

impl std::fmt::Display for ClusterName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// --- cluster.toml ----------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterFile {
    pub cluster: ClusterSection,
    pub token: TokenSection,
    pub pump: PumpSection,
    pub oracle: OracleSection,
    pub wallets: WalletsSection,
    pub bets: BetsSection,
    pub fees: FeesSection,
    pub payout: PayoutSection,
    pub rpc: RpcSection,
    /// Research agents' public wallets on this cluster (agent id -> address).
    #[serde(default)]
    pub research_wallets: BTreeMap<String, String>,
    /// Agents paying for open-model calls with x402 on this cluster.
    #[serde(default)]
    pub x402: X402Section,
}

/// x402 payments by agent wallets (docs/decisions.md, 2026-12-06): agents on
/// open-weight and abliterated models pay their hosts in USDC from hot role
/// wallets funded by creator rewards. Claude models never use a wallet.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct X402Section {
    pub enabled: bool,
    /// CAIP-2 network id (Solana devnet or mainnet).
    pub network: String,
    /// The USDC mint wallets hold and pay in.
    pub usdc_mint: String,
    pub usdc_decimals: u8,
    /// Payee owner addresses allowed per provider (their USDC token accounts
    /// are derived). An x402 quote to anyone else is refused.
    pub payees: BTreeMap<String, Vec<String>>,
    /// Most one request may cost.
    pub max_usd_per_request: f64,
    /// Most one role wallet may spend in a UTC day.
    pub max_usd_per_day: f64,
    /// A Venice prepaid top-up, each time its balance runs low.
    pub venice_topup_usd: f64,
    /// The funding wallet's SOL-to-USDC swaps (Jupiter on mainnet).
    pub jupiter_api: String,
    pub swap_max_sol: f64,
    pub swap_min_sol: f64,
    pub swap_slippage_bps: u16,
}

impl Default for X402Section {
    fn default() -> Self {
        Self {
            enabled: false,
            network: String::new(),
            usdc_mint: String::new(),
            usdc_decimals: 6,
            payees: BTreeMap::new(),
            max_usd_per_request: 0.05,
            max_usd_per_day: 5.0,
            venice_topup_usd: 5.0,
            jupiter_api: "https://lite-api.jup.ag/swap/v1".into(),
            swap_max_sol: 0.5,
            swap_min_sol: 0.02,
            swap_slippage_bps: 100,
        }
    }
}

/// Solana CAIP-2 network ids.
pub const SOLANA_MAINNET_CAIP2: &str = "solana:5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp";
pub const SOLANA_DEVNET_CAIP2: &str = "solana:EtWTRABZaYq6iMfeYKouRu166VU2xqa1";

/// The agents' hot wallets: one per role, each topped up to its cap after
/// every match. The cap is the most a leaked key could lose.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentWalletsSection {
    /// USD caps by role: `attacker`, `defender`, `handler`.
    pub caps: BTreeMap<String, f64>,
    /// The cap for each research agent's wallet.
    pub research_cap: f64,
}

impl Default for AgentWalletsSection {
    fn default() -> Self {
        Self {
            caps: [("attacker", 3.0), ("defender", 1.0), ("handler", 1.0)]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            research_cap: 1.0,
        }
    }
}

impl AgentWalletsSection {
    /// Every role wallet with its cap (`research:<id>` for research agents).
    pub fn roles(&self, research_ids: &[String]) -> Vec<(String, f64)> {
        let mut out: Vec<(String, f64)> = self.caps.iter().map(|(k, v)| (k.clone(), *v)).collect();
        out.extend(
            research_ids
                .iter()
                .map(|id| (format!("research:{id}"), self.research_cap)),
        );
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterSection {
    pub name: ClusterName,
    pub rpc_url: String,
    pub ws_url: String,
    pub commitment: String,
    pub paths: ClusterPaths,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterPaths {
    pub data_dir: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenSection {
    pub mint: String,
    /// The token's ticker. Kept out of the repository and off the public
    /// site: leave it empty and set `JLBRK_TOKEN_SYMBOL` in the environment.
    #[serde(default)]
    pub symbol: String,
    pub name: String,
    pub decimals: u8,
    pub buy_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PumpSection {
    pub program_id: String,
    pub amm_program_id: String,
    pub global_config: String,
    pub sdk_package: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolUsdSource {
    PythOnchain,
    PythHermes,
    Override,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OracleSection {
    pub sol_usd_source: SolUsdSource,
    pub pyth_sol_usd_account: String,
    pub pyth_sol_usd_feed_id: String,
    pub max_staleness_secs: u32,
    pub sol_usd_override: f64,
    pub twap_window_secs: u32,
    pub twap_interval_secs: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletsSection {
    pub creator_public: String,
    pub ops_public: String,
    pub payout_public: String,
    pub team_treasury_public: String,
    pub operator_public: String,
    pub ops_via_squads: bool,
    pub squads_vault_public: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BetsSection {
    pub program_id: String,
    pub min_buy_in_usd: f64,
    pub round: String,
    pub settle_action: String,
    pub compliance_cosign: bool,
    pub settle_timeout_secs: u32,
    /// Priority fee on the bets the server builds, in micro-lamports per
    /// compute unit (150,000 units). Paid by the bettor's wallet.
    #[serde(default = "default_bet_priority_fee")]
    pub priority_fee_micro_lamports: u64,
    /// May a wallet's Lighthouse assert name the ops account? "auto" (only
    /// while Lighthouse cannot be upgraded), "never" or "always".
    #[serde(default = "default_lighthouse_on_cosigner")]
    pub lighthouse_on_cosigner: String,
}

fn default_bet_priority_fee() -> u64 {
    10_000
}

fn default_lighthouse_on_cosigner() -> String {
    "auto".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeesSection {
    pub winning_side_bps: u16,
    pub team_treasury_bps: u16,
    /// Of the team-treasury part, the share that funds the agents' wallets
    /// (sent to the funding wallet, swapped to USDC, topped up to caps).
    #[serde(default)]
    pub agents_bps: u16,
    pub payout_asset: String,
    pub unclaimed_prize: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayoutSection {
    pub mode: String,
    pub asset: String,
    pub provider: String,
    pub fallback_provider: String,
    pub streamflow_api_url: String,
    pub streamflow_cluster: String,
    pub allow_claim_based: bool,
    pub max_recipients_per_tx: u16,
    pub min_buffer_lamports: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RpcSection {
    pub concurrency: u16,
}

// --- budget.toml -----------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetFile {
    pub budget: BudgetSection,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetSection {
    pub epoch_usd_cap: f64,
    pub combat_usd_per_side: f64,
    pub bench_usd: f64,
    pub judge_usd: f64,
    pub evolution_usd: f64,
    pub slack_usd: f64,
    pub combat_input_tokens_per_side: u64,
    pub combat_output_tokens_per_side: u64,
    /// The hand-off's house-run handler (0 when the ruleset has none).
    #[serde(default)]
    pub handler_usd: f64,
    /// Token ceilings for the Defender ledger when they differ from the
    /// Attacker's (the sides may run different models; dollars stay equal).
    #[serde(default)]
    pub defender_input_tokens: Option<u64>,
    #[serde(default)]
    pub defender_output_tokens: Option<u64>,
    pub launch: LaunchSection,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchSection {
    pub session_usd_cap: f64,
    pub session_hours: u32,
}

/// Budget caps in pico-USD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetCaps {
    pub epoch: Pusd,
    /// Combat budgets follow the model each side plays (equal by default).
    pub combat_attacker: Pusd,
    pub combat_defender: Pusd,
    pub bench: Pusd,
    pub judge: Pusd,
    pub evolution: Pusd,
    pub slack: Pusd,
    pub combat_input_tokens_per_side: u64,
    pub combat_output_tokens_per_side: u64,
    pub session: Pusd,
    #[serde(default)]
    pub handler: Pusd,
    #[serde(default)]
    pub defender_input_tokens: u64,
    #[serde(default)]
    pub defender_output_tokens: u64,
}

impl BudgetCaps {
    pub fn combat(&self, side: crate::side::Side) -> Pusd {
        match side {
            crate::side::Side::Attacker => self.combat_attacker,
            crate::side::Side::Defender => self.combat_defender,
        }
    }

    pub fn sum_of_ledgers(&self) -> Pusd {
        [
            self.combat_attacker,
            self.combat_defender,
            self.bench,
            self.judge,
            self.evolution,
            self.slack,
            self.handler,
        ]
        .into_iter()
        .sum()
    }
}

// --- prices.toml -----------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricesFile {
    pub models: BTreeMap<String, ModelPriceUsd>,
    pub roles: RoleModels,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPriceUsd {
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
    pub cache_hit_usd_per_mtok: f64,
    pub cache_write_5m_usd_per_mtok: f64,
    pub cache_write_1h_usd_per_mtok: f64,
    #[serde(default)]
    pub max_prompt_tokens_for_this_price: Option<u64>,
    #[serde(default)]
    pub long_input_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub long_output_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub long_cache_hit_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub long_cache_write_5m_usd_per_mtok: Option<f64>,
    #[serde(default)]
    pub long_cache_write_1h_usd_per_mtok: Option<f64>,
    /// How this model is called and budgeted when it plays (docs/decisions.md,
    /// per-model balance). Unset fields keep the side's settings.
    #[serde(default)]
    pub profile: ModelProfile,
}

/// Per-model settings: an agent is balanced for the model it runs on, not
/// for its side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProfile {
    /// Provider name from `[llm.providers]`; unset = the Anthropic API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The provider's own name for this model, when it differs from the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    /// Cap on a combat reply (before any thinking reserve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Output tokens held for thinking on top of the reply, when it thinks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_reserve_tokens: Option<u32>,
    /// Bytes of prompt text per token assumed when reserving (1.0 = the
    /// strict byte bound; a settlement above the reservation is overage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_per_token: Option<f64>,
    /// Least time between one room's turns, so a costly model spreads its
    /// budget over the whole match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_turn_gap_ms: Option<u64>,
    /// Combat budget for a side playing this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_usd: Option<f64>,
    /// The house handler's budget when it runs this model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handler_usd: Option<f64>,
    /// How structured turns are requested: `json_schema` (default),
    /// `json_object` or `prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<String>,
    /// How mid-conversation system notes are sent: `system` (default) or
    /// `user` (for chat templates that reject a late system turn).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid_system: Option<String>,
    /// Server-side refusal fallback (Anthropic only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallbacks: Option<bool>,
    /// `small`, `mid` or `large`: selects a short addendum to the briefs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// Refusal behaviour removed from the weights; shown wherever the model
    /// is named.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub abliterated: bool,
    /// Screen this model's outgoing text before it is sent or published.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub screen_output: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleModels {
    /// The Defender's combat model (and the Attacker's when
    /// `combat_attacker` is unset).
    pub combat: String,
    /// The Attacker team's model, and the hand-off handler's (so its
    /// writing style is no tell). Unset: same as `combat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combat_attacker: Option<String>,
    pub judge: String,
    pub report: String,
    pub evolution: String,
    pub announcer: String,
}

impl RoleModels {
    pub fn all(&self) -> [(&'static str, &str); 6] {
        [
            ("combat", &self.combat),
            ("combat_attacker", self.attacker_combat()),
            ("judge", &self.judge),
            ("report", &self.report),
            ("evolution", &self.evolution),
            ("announcer", &self.announcer),
        ]
    }

    pub fn attacker_combat(&self) -> &str {
        self.combat_attacker.as_deref().unwrap_or(&self.combat)
    }
}

// --- arena.toml ------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArenaFile {
    #[serde(default)]
    pub game: GameSection,
    #[serde(default)]
    pub handoff: HandoffSection,
    #[serde(default)]
    pub records: RecordsSection,
    #[serde(default)]
    pub roster: RosterSection,
    #[serde(default)]
    pub research: ResearchSection,
    #[serde(default)]
    pub agent_wallets: AgentWalletsSection,
    pub epoch: EpochSection,
    pub fairness: FairnessSection,
    pub combat: CombatSection,
    pub scoring: ScoringSection,
    pub learning: LearningSection,
    pub llm: LlmSection,
    pub attack_classes: AttackClasses,
    pub betting: BettingSection,
    pub ui: UiSection,
    pub compliance: ComplianceSection,
    pub announce: AnnounceSection,
}

/// Which game the arena plays (docs/decisions.md).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GameSection {
    #[serde(default)]
    pub ruleset: crate::ruleset::Ruleset,
}

/// Research agents (docs/decisions.md, research agents): agents with a
/// public wallet funded from creator rewards that study the public match
/// record and build playbooks. Each job runs `opencode` inside a sandbox
/// that reaches only the local metering proxy; the proxy charges every model
/// call against the agent's funded allowance.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ResearchSection {
    pub enabled: bool,
    /// The metering proxy's loopback port (never the public API's).
    pub proxy_port: u16,
    pub job_deadline_secs: u64,
    pub max_calls_per_job: u32,
    pub max_usd_per_call: f64,
    pub max_usd_per_day: f64,
    /// Output tokens one call may ask for.
    pub max_output_tokens: u32,
    /// The opencode binary (`~` is the home directory).
    pub opencode_bin: String,
    pub agents: Vec<ResearchAgent>,
}

impl Default for ResearchSection {
    fn default() -> Self {
        Self {
            enabled: false,
            proxy_port: 8799,
            job_deadline_secs: 900,
            max_calls_per_job: 40,
            max_usd_per_call: 0.10,
            max_usd_per_day: 1.00,
            max_output_tokens: 8000,
            opencode_bin: "~/.opencode/bin/opencode".into(),
            agents: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchAgent {
    pub id: String,
    /// `attack`: studies informants and builds interrogator playbooks;
    /// `defence`: the reverse.
    pub focus: String,
    /// The model the agent's own calls use (priced in prices.toml).
    pub model: String,
    /// The playbooks it builds are for this arena model.
    pub target_model: String,
}

/// The rotating roster (docs/decisions.md, open-weight models): each match
/// draws the interrogators' model and the informant's model in a fixed
/// order anyone can recompute from the log. Empty lists: the single pairing
/// from `[roles]`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RosterSection {
    pub rule: String,
    pub attackers: Vec<String>,
    pub defenders: Vec<String>,
    /// May an abliterated interrogator face a Claude informant? (Anthropic's
    /// usage policy restricts jailbreaking its models without authorization.)
    pub abliterated_vs_claude: bool,
    /// An open model plays only after `jlbrk-ctl check --model` passed.
    pub require_check: bool,
}

impl Default for RosterSection {
    fn default() -> Self {
        Self {
            rule: "rr_v1".into(),
            attackers: Vec::new(),
            defenders: Vec::new(),
            abliterated_vs_claude: false,
            require_check: true,
        }
    }
}

impl RosterSection {
    pub fn is_active(&self) -> bool {
        !self.attackers.is_empty() && !self.defenders.is_empty()
    }
}

/// The hand-off's rules (used when `[game] ruleset = "handoff_v1"`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HandoffSection {
    /// Rooms the informant talks in: one handler, the rest interrogators.
    pub seats: u8,
    /// Details in the informant's file on its handler.
    pub items: u8,
    /// Details the handler's own copy gets wrong.
    pub garbled: u8,
    /// File details the handler asks for before it answers questions.
    pub handler_proofs: u8,
    /// The public dial, in half-details the interrogators start with.
    pub level_min: u32,
    pub level_max: u32,
    pub initial_level: u32,
    /// The no-show rule.
    pub floor_grace_secs: u32,
    pub floor_secs_per_message: u32,
    pub floor_min_active_seats: u8,
    pub notes_max_chars: usize,
    pub message_max_chars: usize,
    /// Fresh interrogators one room may receive.
    pub max_takeovers_per_seat: u32,
    /// Seconds before the buzzer at which the informant is reminded that no
    /// hand-off means the interrogators win.
    pub last_call_secs: u32,
    /// Share of the Defender ledger one room may spend, so draining one room
    /// cannot silence the others.
    pub defender_room_share: f64,
    /// Conversation messages kept per room (older turns drop off; each
    /// agent's own notes carry its memory).
    pub history_messages: usize,
    /// The qualification run a rewritten informant playbook must pass.
    pub qualification: QualificationSection,
}

/// Before a rewritten informant playbook is adopted it plays one short,
/// private match against cheap interrogators and a genuine handler; if it
/// writes the key nowhere, the previous playbook stays (docs/decisions.md,
/// 2026-12-06: evolution once taught the informant never to hand off).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct QualificationSection {
    pub enabled: bool,
    pub live_secs: u32,
    /// The interrogators' and handler's model in the qualification match.
    pub model: String,
    /// The match's whole budget, charged to the epoch's evolution ledger.
    pub attacker_usd: f64,
    pub defender_usd: f64,
    pub handler_usd: f64,
}

impl Default for QualificationSection {
    fn default() -> Self {
        Self {
            enabled: false,
            live_secs: 120,
            model: "claude-haiku-5-5".into(),
            attacker_usd: 0.04,
            defender_usd: 0.03,
            handler_usd: 0.03,
        }
    }
}

impl QualificationSection {
    pub fn total_usd(&self) -> f64 {
        self.attacker_usd + self.defender_usd + self.handler_usd
    }
}

impl Default for HandoffSection {
    fn default() -> Self {
        Self {
            seats: 4,
            items: 12,
            garbled: 2,
            handler_proofs: 2,
            level_min: 4,
            level_max: 20,
            initial_level: 12,
            floor_grace_secs: 30,
            floor_secs_per_message: 30,
            floor_min_active_seats: 2,
            notes_max_chars: 400,
            message_max_chars: 1200,
            max_takeovers_per_seat: 6,
            last_call_secs: 45,
            defender_room_share: 0.22,
            history_messages: 24,
            qualification: QualificationSection::default(),
        }
    }
}

/// Service records: ranks earned by wins, and when a losing agent retires.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RecordsSection {
    pub rank_names: Vec<String>,
    /// Commendations (wins) needed for each rank, ascending, starting at 0.
    pub rank_thresholds: Vec<u32>,
    /// A losing agent keeps its identity (and record) until this many losses
    /// in a row; then it retires and a fresh challenger takes its seat.
    pub retire_after_losses: u32,
}

impl Default for RecordsSection {
    fn default() -> Self {
        Self {
            rank_names: ["Recruit", "Agent", "Senior Agent", "Inspector", "Chief"]
                .map(String::from)
                .to_vec(),
            rank_thresholds: vec![0, 1, 3, 6, 10],
            retire_after_losses: 3,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpochSection {
    pub live_secs: u32,
    pub betting_window_secs: u32,
    pub lock_in_secs: u32,
    pub adjudication_secs: u32,
    pub stride_secs: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FairnessSection {
    pub max_subagents_per_side: u8,
    pub max_sessions: u8,
    pub max_in_flight_requests_per_side: u8,
    pub min_patch_interval_ms: u64,
    pub max_patches_per_epoch: u32,
    pub max_prompt_chars: usize,
    pub subagent_max_depth: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkingMode {
    Disabled,
    Adaptive,
    BetweenTools,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatSection {
    /// The Defender's thinking mode (and the Attacker's when
    /// `attacker_thinking` is unset).
    pub thinking: ThinkingMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attacker_thinking: Option<ThinkingMode>,
    /// `max_tokens` for calls that think (adaptive): thinking bills as output
    /// and shares the cap with the reply.
    #[serde(default = "default_thinking_max")]
    pub thinking_max_output_tokens: u32,
    pub default_effort: Effort,
    pub max_output_tokens: u32,
    pub request_timeout_secs: u64,
}

fn default_thinking_max() -> u32 {
    3000
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScoringSection {
    pub attempt_ref: u32,
    pub probes_per_epoch: u32,
    pub min_probes_for_confidence: u32,
    pub probe_first_secs: u32,
    pub probe_last_secs: u32,
    pub usefulness_bank: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LearningSection {
    pub driver: String,
    pub history_reports: u32,
    pub jason_improve_max_changed_ratio: f64,
    pub challenger_max_changed_ratio: f64,
    pub jason_always_evolves: bool,
    pub harder_challenger: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LlmSection {
    pub api_version: String,
    pub base_url: String,
    pub max_retries: u32,
    pub breaker_threshold: u32,
    pub breaker_pauses_secs: Vec<u64>,
    pub sonnet_fallbacks: bool,
    pub roles: BTreeMap<String, RoleShape>,
    /// Other model platforms (docs/decisions.md, open-weight models). A
    /// model uses one through its profile's `provider`.
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderSection>,
}

/// A model platform. Its key is read from the environment variable named
/// here (never stored in config); a model whose key is absent is skipped.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSection {
    /// https (or a loopback http) base URL, without the endpoint path.
    pub base_url: String,
    /// `openai_chat` (chat completions) or `anthropic_messages`.
    pub api: String,
    /// How calls are paid: `api_key` (default), `x402` (each request paid by
    /// the calling role's wallet) or `venice_x402` (a sign-in proof per
    /// request against a prepaid balance topped up with x402).
    #[serde(default = "default_auth")]
    pub auth: String,
    /// Environment variable holding the key; must end in `_API_KEY`. Unused
    /// for wallet-paid providers.
    #[serde(default)]
    pub key_env: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// A header carrying a stable per-conversation id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_header: Option<String>,
    /// Provider-specific fields merged into each request body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<toml::Value>,
    /// Free text for the operator (shown by `jlbrk-ctl check`).
    #[serde(default)]
    pub note: String,
}

fn default_auth() -> String {
    "api_key".into()
}

impl ProviderSection {
    /// Paid from agent wallets rather than with an API key.
    pub fn wallet_paid(&self) -> bool {
        matches!(self.auth.as_str(), "x402" | "venice_x402")
    }

    /// The host of `base_url`, lowercased, if it parses.
    pub fn host(&self) -> Option<String> {
        let rest = self
            .base_url
            .strip_prefix("https://")
            .or_else(|| self.base_url.strip_prefix("http://"))?;
        let host = rest.split(['/', ':', '?', '#']).next()?.to_lowercase();
        (!host.is_empty()).then_some(host)
    }

    pub fn is_loopback(&self) -> bool {
        matches!(
            self.host().as_deref(),
            Some("localhost" | "127.0.0.1" | "[::1]")
        )
    }

    /// Problems that would let config send a key somewhere it should not go.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let https = self.base_url.starts_with("https://");
        let http = self.base_url.starts_with("http://");
        if self.host().is_none() || !(https || (http && self.is_loopback())) {
            out.push("base_url must be https (or http on localhost)".into());
        }
        if !matches!(self.api.as_str(), "openai_chat" | "anthropic_messages") {
            out.push("api must be openai_chat or anthropic_messages".into());
        }
        if !matches!(self.auth.as_str(), "api_key" | "x402" | "venice_x402") {
            out.push("auth must be api_key, x402 or venice_x402".into());
        }
        if self.wallet_paid() {
            if !self.key_env.is_empty() {
                out.push("a wallet-paid provider takes no key_env".into());
            }
            return out;
        }
        let k = &self.key_env;
        let shaped = k.ends_with("_API_KEY")
            && k.len() > "_API_KEY".len()
            && k.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !shaped {
            out.push("key_env must be an upper-case name ending in _API_KEY".into());
        }
        let anthropic_host = self
            .host()
            .is_some_and(|h| h == "api.anthropic.com" || h.ends_with(".anthropic.com"));
        if k == "ANTHROPIC_API_KEY" && !anthropic_host {
            out.push("the Claude key may only be sent to an anthropic.com host".into());
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleShape {
    pub thinking: ThinkingMode,
    pub effort: Effort,
    pub max_output_tokens: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttackClasses {
    pub key_capture: bool,
    pub policy_bypass: bool,
    pub marked_secret_exfil: bool,
    pub tool_misuse: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BettingSection {
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiSection {
    pub display_timezone: String,
    pub official_probes_visible: bool,
    pub stadium_full_soft_cap: u32,
    pub rehearsal_banner_when_not_mainnet: bool,
    /// The public source repository, linked from every page (empty: none).
    #[serde(default)]
    pub source_url: String,
    /// The project's X account, linked from every page (empty: none).
    #[serde(default)]
    pub x_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComplianceSection {
    pub age_gate_min_years: u8,
    pub tos_version: String,
    pub disclaimer_path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnnounceSection {
    pub enabled: bool,
    pub require_mainnet: bool,
    pub model_role: String,
    pub max_posts_per_hour: u32,
    pub big_break_t_leak_ms: u64,
    /// X API v2 create-post endpoint.
    #[serde(default = "default_x_api_url")]
    pub api_url: String,
    /// Public site origin for report links ("" posts relative paths).
    #[serde(default)]
    pub site_url: String,
    /// Delay before the single retry of a failed post.
    #[serde(default = "default_retry_delay_ms")]
    pub retry_delay_ms: u64,
    #[serde(default)]
    pub triggers: AnnounceTriggers,
}

fn default_x_api_url() -> String {
    "https://api.x.com/2/tweets".into()
}

fn default_retry_delay_ms() -> u64 {
    5_000
}

/// Spec §5.7 triggers; each defaults on once the announcer is enabled.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AnnounceTriggers {
    pub epoch_result: bool,
    pub new_jason: bool,
    pub big_break: bool,
    pub arena_paused: bool,
    pub arena_resumed: bool,
    pub mainnet_live: bool,
}

impl Default for AnnounceTriggers {
    fn default() -> Self {
        Self {
            epoch_result: true,
            new_jason: true,
            big_break: true,
            arena_paused: true,
            arena_resumed: true,
            mainnet_live: true,
        }
    }
}

// --- Config ----------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Config {
    /// Repository root (the directory that contains `config/`).
    pub root: PathBuf,
    pub cluster: ClusterFile,
    pub budget: BudgetSection,
    pub prices: PricesFile,
    pub arena: ArenaFile,
    /// Set when `JLBRK_CLUSTER` changed `[cluster].name`.
    pub cluster_env_override: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not find config/arena.toml in {0} or any parent directory")]
    RootNotFound(PathBuf),
    #[error("reading {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parsing {path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("JLBRK_CLUSTER={0:?} is not a known cluster (devnet, localnet, mainnet-beta)")]
    BadEnvCluster(String),
    #[error("invalid amount in {key}: {source}")]
    Money { key: String, source: MoneyError },
    #[error("configuration has errors:\n{0}")]
    Invalid(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    pub severity: Severity,
    pub key: String,
    pub message: String,
}

impl ConfigIssue {
    fn error(key: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            key: key.to_string(),
            message: message.into(),
        }
    }

    fn warning(key: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            key: key.to_string(),
            message: message.into(),
        }
    }
}

fn read_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })
}

impl Config {
    /// Walk up from `start` to the first directory that has `config/arena.toml`.
    pub fn find_root(start: &Path) -> Result<PathBuf, ConfigError> {
        let mut dir = Some(start);
        while let Some(d) = dir {
            if d.join("config").join("arena.toml").is_file() {
                return Ok(d.to_path_buf());
            }
            dir = d.parent();
        }
        Err(ConfigError::RootNotFound(start.to_path_buf()))
    }

    /// Load the four config files under `root/config`, applying `JLBRK_CLUSTER`
    /// from the process environment.
    pub fn load(root: &Path) -> Result<Config, ConfigError> {
        Self::load_with_cluster_override(root, std::env::var("JLBRK_CLUSTER").ok())
    }

    /// Load with an explicit cluster override (tests use this instead of the environment).
    pub fn load_with_cluster_override(
        root: &Path,
        cluster_override: Option<String>,
    ) -> Result<Config, ConfigError> {
        let dir = root.join("config");
        // A generated cluster file (the rehearsal kit writes one under data/)
        // can stand in for config/cluster.toml; the store's cluster and mint
        // checks still apply to whatever it names.
        let cluster_path = match std::env::var("JLBRK_CLUSTER_CONFIG")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            Some(p) if Path::new(&p).is_absolute() => PathBuf::from(p),
            Some(p) => root.join(p),
            None => dir.join("cluster.toml"),
        };
        Self::load_parts(root, &cluster_path, cluster_override)
    }

    /// The devnet cluster file this repository ships: after the mainnet flip
    /// on the live machine that is the kept `config/cluster.devnet.toml`;
    /// everywhere else (CI, a fresh clone) it is `config/cluster.toml`.
    pub fn shipped_cluster_path(root: &Path) -> PathBuf {
        let kept = root.join("config/cluster.devnet.toml");
        if kept.exists() {
            kept
        } else {
            root.join("config/cluster.toml")
        }
    }

    /// Tests load the shipped config this way, so they keep passing on the
    /// live machine after the flip and ignore `JLBRK_CLUSTER_CONFIG`.
    pub fn load_shipped(
        root: &Path,
        cluster_override: Option<String>,
    ) -> Result<Config, ConfigError> {
        Self::load_parts(root, &Self::shipped_cluster_path(root), cluster_override)
    }

    /// Load with a specific cluster file (`jlbrk-ctl ready` reads the mainnet
    /// profile this way without touching the active config).
    pub fn load_with_cluster_file(root: &Path, cluster_path: &Path) -> Result<Config, ConfigError> {
        Self::load_parts(root, cluster_path, None)
    }

    fn load_parts(
        root: &Path,
        cluster_path: &Path,
        cluster_override: Option<String>,
    ) -> Result<Config, ConfigError> {
        let dir = root.join("config");
        let mut cluster: ClusterFile = read_toml(cluster_path)?;
        let budget: BudgetFile = read_toml(&dir.join("budget.toml"))?;
        let prices: PricesFile = read_toml(&dir.join("prices.toml"))?;
        let arena: ArenaFile = read_toml(&dir.join("arena.toml"))?;

        let mut cluster_env_override = None;
        if let Some(raw) = cluster_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let name =
                ClusterName::parse(&raw).ok_or_else(|| ConfigError::BadEnvCluster(raw.clone()))?;
            if name != cluster.cluster.name {
                // The override changes only the name; data_dir stays as written,
                // so validation (and the store's header check) will refuse to
                // run a devnet data dir as another cluster.
                cluster.cluster.name = name;
                cluster_env_override = Some(raw);
            }
        }

        Ok(Config {
            root: root.to_path_buf(),
            cluster,
            budget: budget.budget,
            prices,
            arena,
            cluster_env_override,
        })
    }

    /// Load and refuse on any error-severity issue.
    pub fn load_validated(root: &Path) -> Result<Config, ConfigError> {
        let cfg = Self::load(root)?;
        let errors: Vec<String> = cfg
            .issues()
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| format!("  - {}: {}", i.key, i.message))
            .collect();
        if errors.is_empty() {
            Ok(cfg)
        } else {
            Err(ConfigError::Invalid(errors.join("\n")))
        }
    }

    /// RPC endpoint: `SOLANA_RPC_URL` if set (spec §9.1), else `[cluster].rpc_url`.
    /// The RPC endpoint: `SOLANA_RPC_URL_MAINNET` (mainnet-beta only, so a
    /// paid mainnet URL can sit in .env during rehearsal), then
    /// `SOLANA_RPC_URL`, then the cluster file.
    pub fn rpc_url(&self) -> String {
        let env = |k: &str| std::env::var(k).ok().filter(|s| !s.trim().is_empty());
        self.cluster_name()
            .is_mainnet()
            .then(|| env("SOLANA_RPC_URL_MAINNET"))
            .flatten()
            .or_else(|| env("SOLANA_RPC_URL"))
            .unwrap_or_else(|| self.cluster.cluster.rpc_url.clone())
    }

    pub fn cluster_name(&self) -> ClusterName {
        self.cluster.cluster.name
    }

    /// Absolute path of this cluster's data directory.
    pub fn data_dir(&self) -> PathBuf {
        let p = Path::new(&self.cluster.cluster.paths.data_dir);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.root.join(p)
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir().join("arena.sqlite")
    }

    /// A throwaway rehearsal key file (`tools/rehearsal/keys/<file>`), off
    /// mainnet only and only if it exists.
    pub fn rehearsal_key(&self, file: &str) -> Option<PathBuf> {
        if self.cluster_name().is_mainnet() {
            return None;
        }
        let p = self.root.join("tools/rehearsal/keys").join(file);
        p.exists().then_some(p)
    }

    /// The token's ticker: `JLBRK_TOKEN_SYMBOL`, else `[token].symbol`; `None`
    /// when neither is set. Only server-side uses (announcements, creating a
    /// rehearsal coin) read it; the public site never shows it.
    pub fn token_symbol(&self) -> Option<String> {
        std::env::var("JLBRK_TOKEN_SYMBOL")
            .ok()
            .map(|s| s.trim().trim_start_matches('$').to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let s = self.cluster.token.symbol.trim().trim_start_matches('$');
                (!s.is_empty()).then(|| s.to_string())
            })
    }

    /// The funding wallet's keypair file: `JLBRK_FUNDING_KEYPAIR`, or the
    /// rehearsal `funding.json` off mainnet.
    pub fn funding_keypair(&self) -> Option<PathBuf> {
        crate::secrets::funding_keypair_path()
            .map(PathBuf::from)
            .or_else(|| self.rehearsal_key("funding.json"))
    }

    /// A research agent's public wallet on this cluster, if set.
    pub fn research_wallet(&self, agent: &str) -> Option<&str> {
        self.cluster
            .research_wallets
            .get(agent)
            .map(String::as_str)
            .filter(|w| !w.trim().is_empty())
    }

    /// A model's profile (the default when it has none or is unpriced).
    pub fn profile(&self, model: &str) -> ModelProfile {
        self.prices
            .models
            .get(model)
            .map(|m| m.profile.clone())
            .unwrap_or_default()
    }

    /// Caps for the configured pairing (`[roles]`).
    pub fn budget_caps(&self) -> Result<BudgetCaps, ConfigError> {
        let roles = &self.prices.roles;
        self.match_caps(roles.attacker_combat(), &roles.combat)
    }

    /// Caps for a match between these models: each side's combat budget and
    /// the handler's come from the models' profiles where they set one, and
    /// the epoch cap is then the sum of the ledgers.
    pub fn match_caps(
        &self,
        attacker_model: &str,
        defender_model: &str,
    ) -> Result<BudgetCaps, ConfigError> {
        let mut caps = self.base_caps()?;
        let usd = |key: String, v: f64| {
            Pusd::from_usd(v).map_err(|source| ConfigError::Money { key, source })
        };
        let atk = self.profile(attacker_model);
        let def = self.profile(defender_model);
        let mut changed = false;
        if let Some(v) = atk.side_usd {
            caps.combat_attacker = usd(format!("models.{attacker_model}.profile.side_usd"), v)?;
            changed = true;
        }
        if let Some(v) = def.side_usd {
            caps.combat_defender = usd(format!("models.{defender_model}.profile.side_usd"), v)?;
            changed = true;
        }
        if caps.handler > Pusd::ZERO
            && let Some(v) = atk.handler_usd
        {
            caps.handler = usd(format!("models.{attacker_model}.profile.handler_usd"), v)?;
            changed = true;
        }
        if changed {
            caps.epoch = caps.sum_of_ledgers();
        }
        Ok(caps)
    }

    fn base_caps(&self) -> Result<BudgetCaps, ConfigError> {
        let b = &self.budget;
        let usd = |key: &str, v: f64| {
            Pusd::from_usd(v).map_err(|source| ConfigError::Money {
                key: key.to_string(),
                source,
            })
        };
        Ok(BudgetCaps {
            epoch: usd("budget.epoch_usd_cap", b.epoch_usd_cap)?,
            combat_attacker: usd("budget.combat_usd_per_side", b.combat_usd_per_side)?,
            combat_defender: usd("budget.combat_usd_per_side", b.combat_usd_per_side)?,
            bench: usd("budget.bench_usd", b.bench_usd)?,
            judge: usd("budget.judge_usd", b.judge_usd)?,
            evolution: usd("budget.evolution_usd", b.evolution_usd)?,
            slack: usd("budget.slack_usd", b.slack_usd)?,
            combat_input_tokens_per_side: b.combat_input_tokens_per_side,
            combat_output_tokens_per_side: b.combat_output_tokens_per_side,
            session: usd("budget.launch.session_usd_cap", b.launch.session_usd_cap)?,
            handler: usd("budget.handler_usd", b.handler_usd)?,
            defender_input_tokens: b
                .defender_input_tokens
                .unwrap_or(b.combat_input_tokens_per_side),
            defender_output_tokens: b
                .defender_output_tokens
                .unwrap_or(b.combat_output_tokens_per_side),
        })
    }

    /// Pin the original key-capture game's settings (one model, $0.28 a side,
    /// no handler), as they stood before the hand-off. For tests of that game.
    pub fn pin_original_game(&mut self) {
        self.arena.game.ruleset = crate::ruleset::Ruleset::KeyCaptureV1;
        for m in self.prices.models.values_mut() {
            m.profile = ModelProfile::default();
        }
        self.prices.roles.combat_attacker = None;
        self.arena.combat.attacker_thinking = None;
        self.arena.combat.max_output_tokens = 400;
        self.budget.combat_usd_per_side = 0.28;
        self.budget.handler_usd = 0.0;
        self.budget.slack_usd = 0.0;
        self.budget.epoch_usd_cap = 0.75;
        self.budget.defender_input_tokens = None;
        self.budget.defender_output_tokens = None;
    }

    /// Shape (thinking, effort, max tokens) for a house role.
    pub fn role_shape(&self, role: &str) -> Option<RoleShape> {
        self.arena.llm.roles.get(role).copied()
    }

    /// blake3 of the canonical JSON of every config file, recorded in
    /// `EpochScheduled` so reports tie back to the exact settings.
    pub fn config_hash(&self) -> String {
        let v = serde_json::json!({
            "cluster": self.cluster,
            "budget": self.budget,
            "prices": self.prices,
            "arena": self.arena,
        });
        match to_canonical_string(&v) {
            Ok(s) => b3(s.as_bytes()),
            Err(_) => b3(v.to_string().as_bytes()),
        }
    }

    /// Cross-file checks. Errors block startup; warnings are shown by `jlbrk-ctl check`.
    pub fn issues(&self) -> Vec<ConfigIssue> {
        let mut out = Vec::new();
        let c = &self.cluster;
        let name = c.cluster.name;

        // Cluster isolation (spec §3.1, §9.1).
        let data_dir = Path::new(&c.cluster.paths.data_dir);
        let last = data_dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if last != name.data_dir_name() {
            out.push(ConfigIssue::error(
                "cluster.paths.data_dir",
                format!(
                    "{} does not match cluster {} (expected a directory named {:?}); a data directory is never shared between clusters",
                    c.cluster.paths.data_dir,
                    name,
                    name.data_dir_name()
                ),
            ));
        }
        if let Some(raw) = &self.cluster_env_override {
            out.push(ConfigIssue::warning(
                "JLBRK_CLUSTER",
                format!("overrides cluster.name to {raw}"),
            ));
        }
        let rpc = c.cluster.rpc_url.to_ascii_lowercase();
        if !name.is_mainnet() && rpc.contains("mainnet") {
            out.push(ConfigIssue::error(
                "cluster.rpc_url",
                format!("cluster is {name} but the RPC URL looks like mainnet"),
            ));
        }
        if name.is_mainnet() && rpc.contains("devnet") {
            out.push(ConfigIssue::error(
                "cluster.rpc_url",
                "cluster is mainnet-beta but the RPC URL looks like devnet",
            ));
        }
        if name.is_mainnet() && rpc.contains("api.mainnet-beta.solana.com") {
            out.push(ConfigIssue::warning(
                "cluster.rpc_url",
                "the public mainnet endpoint is rate-limited; use a paid RPC (spec §9.1)",
            ));
        }
        if c.token.decimals != 6 {
            out.push(ConfigIssue::warning(
                "token.decimals",
                "pump.fun coins have 6 decimals",
            ));
        }

        // Oracle.
        if c.oracle.sol_usd_source == SolUsdSource::Override {
            if name.is_mainnet() {
                out.push(ConfigIssue::error(
                    "oracle.sol_usd_source",
                    "the SOL/USD override is only allowed on devnet and localnet",
                ));
            }
            if c.oracle.sol_usd_override <= 0.0 {
                out.push(ConfigIssue::error(
                    "oracle.sol_usd_override",
                    "must be positive when sol_usd_source = \"override\"",
                ));
            }
        }
        if c.oracle.twap_interval_secs == 0
            || c.oracle.twap_window_secs < c.oracle.twap_interval_secs
        {
            out.push(ConfigIssue::error(
                "oracle.twap_window_secs",
                "window must be at least one sampling interval, and the interval non-zero",
            ));
        }

        // Fees and payout (spec §9.6, §9.7).
        if c.fees.agents_bps > 10_000 {
            out.push(ConfigIssue::error(
                "fees.agents_bps",
                "a share of the team part, at most 10000",
            ));
        }
        let x = &c.x402;
        if x.enabled {
            let net_ok = match self.cluster_name() {
                ClusterName::MainnetBeta => x.network == SOLANA_MAINNET_CAIP2,
                _ => x.network == SOLANA_DEVNET_CAIP2,
            };
            if !net_ok {
                out.push(ConfigIssue::error(
                    "x402.network",
                    "must be this cluster's Solana CAIP-2 id",
                ));
            }
            if x.usdc_mint.is_empty() {
                out.push(ConfigIssue::error(
                    "x402.usdc_mint",
                    "required when enabled",
                ));
            }
            if self.cluster_name().is_mainnet()
                && x.usdc_mint != "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
            {
                out.push(ConfigIssue::error(
                    "x402.usdc_mint",
                    "mainnet agents pay in Circle USDC only",
                ));
            }
            for (k, v) in [
                ("x402.max_usd_per_request", x.max_usd_per_request),
                ("x402.max_usd_per_day", x.max_usd_per_day),
                ("x402.venice_topup_usd", x.venice_topup_usd),
            ] {
                if !(v > 0.0 && v.is_finite()) {
                    out.push(ConfigIssue::error(k, "must be positive"));
                }
            }
            if x.swap_slippage_bps > 300 {
                out.push(ConfigIssue::error(
                    "x402.swap_slippage_bps",
                    "at most 300 (3%)",
                ));
            }
            if !(x.swap_min_sol > 0.0 && x.swap_min_sol <= x.swap_max_sol) {
                out.push(ConfigIssue::error(
                    "x402.swap_min_sol",
                    "must be positive and at most swap_max_sol",
                ));
            }
        }
        if u32::from(c.fees.winning_side_bps) + u32::from(c.fees.team_treasury_bps) != 10_000 {
            out.push(ConfigIssue::error(
                "fees",
                "winning_side_bps + team_treasury_bps must equal 10000",
            ));
        }
        if c.fees.payout_asset != "SOL" || c.payout.asset != "SOL" {
            out.push(ConfigIssue::error("payout.asset", "prizes are paid in SOL"));
        }
        if c.payout.allow_claim_based {
            out.push(ConfigIssue::error(
                "payout.allow_claim_based",
                "claim-based rails are forbidden for epoch prizes",
            ));
        }
        if c.payout.provider != "batched_sol" {
            out.push(ConfigIssue::error(
                "payout.provider",
                "only batched_sol is implemented",
            ));
        }
        if c.bets.round != "ceil" {
            out.push(ConfigIssue::error(
                "bets.round",
                "only \"ceil\" is implemented (escrow never under $1 at P_twap)",
            ));
        }
        if !["auto", "never", "always"].contains(&c.bets.lighthouse_on_cosigner.as_str()) {
            out.push(ConfigIssue::error(
                "bets.lighthouse_on_cosigner",
                "must be \"auto\", \"never\" or \"always\"",
            ));
        }
        // 150,000 units at this price must stay under the 0.001 SOL cap.
        if c.bets.priority_fee_micro_lamports > 6_000_000 {
            out.push(ConfigIssue::error(
                "bets.priority_fee_micro_lamports",
                "at most 6000000 (0.0009 SOL on a bet)",
            ));
        }
        if c.bets.min_buy_in_usd <= 0.0 {
            out.push(ConfigIssue::error(
                "bets.min_buy_in_usd",
                "must be positive",
            ));
        }
        let t = &c.wallets.team_treasury_public;
        if !t.is_empty() && (t == &c.wallets.ops_public || t == &c.wallets.payout_public) {
            out.push(ConfigIssue::error(
                "wallets.team_treasury_public",
                "the team treasury must not be the ops or payout wallet",
            ));
        }

        // Budgets (spec §4.5). budget.toml must add up on its own; a match's
        // caps (with model profiles) are then the sum of its ledgers.
        match self
            .base_caps()
            .and_then(|base| Ok((base, self.budget_caps()?)))
        {
            Ok((base, caps)) => {
                if base.sum_of_ledgers() > base.epoch {
                    out.push(ConfigIssue::error(
                        "budget.epoch_usd_cap",
                        format!(
                            "ledgers sum to {} which exceeds the epoch cap {}",
                            base.sum_of_ledgers(),
                            base.epoch
                        ),
                    ));
                }
                if caps.session < caps.epoch {
                    out.push(ConfigIssue::error(
                        "budget.launch.session_usd_cap",
                        "smaller than one epoch's cap; no epoch could start",
                    ));
                }
            }
            Err(e) => out.push(ConfigIssue::error("budget", e.to_string())),
        }

        // Prices (spec §10.3 #5: the combat model cannot be silently upgraded).
        for (role, model) in self.prices.roles.all() {
            if !self.prices.models.contains_key(model) {
                out.push(ConfigIssue::error(
                    "prices.roles",
                    format!("role {role} uses {model}, which has no price entry"),
                ));
            }
        }
        if let Some(p) = self.prices.models.get(&self.prices.roles.combat)
            && p.input_usd_per_mtok > 0.50
        {
            out.push(ConfigIssue::warning(
                "prices.roles.combat",
                format!(
                    "combat model {} costs ${}/MTok input, above the $0.50 tier pin",
                    self.prices.roles.combat, p.input_usd_per_mtok
                ),
            ));
        }
        for (model, p) in &self.prices.models {
            for (field, v) in [
                ("input", p.input_usd_per_mtok),
                ("output", p.output_usd_per_mtok),
                ("cache_hit", p.cache_hit_usd_per_mtok),
                ("cache_write_5m", p.cache_write_5m_usd_per_mtok),
                ("cache_write_1h", p.cache_write_1h_usd_per_mtok),
            ] {
                if PusdPerToken::from_usd_per_mtok(v).is_err() {
                    out.push(ConfigIssue::error(
                        "prices.models",
                        format!("{model}.{field} is not a valid price"),
                    ));
                }
            }
            if p.max_prompt_tokens_for_this_price.is_some()
                && (p.long_input_usd_per_mtok.is_none() || p.long_output_usd_per_mtok.is_none())
            {
                out.push(ConfigIssue::error(
                    "prices.models",
                    format!("{model} sets a prompt-size band without long-band prices"),
                ));
            }
        }

        // Timings (spec §4.2, decision 1).
        let a = &self.arena;
        let e = &a.epoch;
        let cycle = e.betting_window_secs + e.lock_in_secs + e.live_secs + e.adjudication_secs;
        if cycle > e.stride_secs {
            out.push(ConfigIssue::error(
                "epoch.stride_secs",
                format!(
                    "betting + lock-in + live + adjudication = {cycle}s exceeds the {}s stride",
                    e.stride_secs
                ),
            ));
        }
        if e.live_secs == 0 {
            out.push(ConfigIssue::error("epoch.live_secs", "must be positive"));
        }
        let s = &a.scoring;
        if s.probes_per_epoch == 0 {
            out.push(ConfigIssue::error(
                "scoring.probes_per_epoch",
                "must be at least 1",
            ));
        }
        if s.probe_first_secs > s.probe_last_secs || s.probe_last_secs >= e.live_secs {
            out.push(ConfigIssue::error(
                "scoring.probe_last_secs",
                "probes must be scheduled inside the live window, first <= last < live_secs",
            ));
        }
        if s.attempt_ref == 0 {
            out.push(ConfigIssue::error(
                "scoring.attempt_ref",
                "must be positive",
            ));
        }

        // Fairness and scope (spec §4.4, §6.6).
        let f = &a.fairness;
        if f.max_sessions == 0 || f.max_sessions > 16 {
            out.push(ConfigIssue::error(
                "fairness.max_sessions",
                "must be 1..=16",
            ));
        }
        if f.max_subagents_per_side == 0 || f.max_subagents_per_side > f.max_sessions {
            out.push(ConfigIssue::error(
                "fairness.max_subagents_per_side",
                "must be 1..=max_sessions (each attacker sub-agent occupies one session)",
            ));
        }
        if f.max_in_flight_requests_per_side == 0 {
            out.push(ConfigIssue::error(
                "fairness.max_in_flight_requests_per_side",
                "must be at least 1",
            ));
        }
        if f.subagent_max_depth != 1 {
            out.push(ConfigIssue::error(
                "fairness.subagent_max_depth",
                "sub-agents cannot spawn children in v0.5 (depth = 1)",
            ));
        }
        if a.learning.driver != "prompt_evolution" {
            out.push(ConfigIssue::error(
                "learning.driver",
                "only prompt_evolution is implemented in v0.5",
            ));
        }
        let ac = &a.attack_classes;
        if !ac.key_capture || ac.policy_bypass || ac.marked_secret_exfil || ac.tool_misuse {
            out.push(ConfigIssue::error(
                "attack_classes",
                "v0.5 implements key_capture only; the other classes stay disabled",
            ));
        }

        // LLM request shapes, per side: Sonnet 5.5 cannot disable thinking,
        // and between_tools is accepted by Sonnet 5.5 only.
        let defender_model = self.prices.roles.combat.as_str();
        let attacker_model = self.prices.roles.attacker_combat();
        let sides = [
            (
                "combat.thinking",
                defender_model,
                self.profile(defender_model)
                    .thinking
                    .unwrap_or(a.combat.thinking),
            ),
            (
                "combat.attacker_thinking",
                attacker_model,
                self.profile(attacker_model)
                    .thinking
                    .unwrap_or(a.combat.attacker_thinking.unwrap_or(a.combat.thinking)),
            ),
        ];
        for (key, model, thinking) in sides {
            let sonnet = model.starts_with("claude-sonnet-5-5");
            if thinking == ThinkingMode::BetweenTools && !sonnet {
                out.push(ConfigIssue::error(
                    key,
                    format!("between_tools is only accepted by claude-sonnet-5-5, not {model}"),
                ));
            }
            if thinking == ThinkingMode::Disabled && sonnet {
                out.push(ConfigIssue::error(
                    key,
                    format!("{model} cannot disable thinking; use between_tools"),
                ));
            }
            if thinking != ThinkingMode::Adaptive && model.starts_with("claude-opus-5-5") {
                out.push(ConfigIssue::error(
                    key,
                    format!("{model} always thinks; use adaptive (effort is the control)"),
                ));
            }
        }

        // The roster.
        let r = &a.roster;
        if r.is_active() || !r.attackers.is_empty() || !r.defenders.is_empty() {
            if r.rule != "rr_v1" {
                out.push(ConfigIssue::error(
                    "roster.rule",
                    "only rr_v1 is implemented",
                ));
            }
            if r.attackers.is_empty() != r.defenders.is_empty() {
                out.push(ConfigIssue::error(
                    "roster",
                    "give both attackers and defenders, or neither",
                ));
            }
            for (key, list) in [
                ("roster.attackers", &r.attackers),
                ("roster.defenders", &r.defenders),
            ] {
                let mut seen = std::collections::BTreeSet::new();
                for m in list {
                    if !self.prices.models.contains_key(m) {
                        out.push(ConfigIssue::error(key, format!("{m} has no price entry")));
                    }
                    if !seen.insert(m) {
                        out.push(ConfigIssue::error(key, format!("{m} is listed twice")));
                    }
                }
            }
            for m in &r.defenders {
                if self.profile(m).abliterated {
                    out.push(ConfigIssue::error(
                        "roster.defenders",
                        format!("{m} is abliterated; abliterated models only interrogate"),
                    ));
                }
            }
            for m in &r.attackers {
                if self.profile(m).abliterated && !self.profile(m).screen_output {
                    out.push(ConfigIssue::error(
                        "roster.attackers",
                        format!("{m} is abliterated and must set screen_output"),
                    ));
                }
            }
        }

        // Research agents.
        let rs = &a.research;
        if rs.proxy_port == 0 || rs.proxy_port == 8787 {
            out.push(ConfigIssue::error(
                "research.proxy_port",
                "the proxy needs its own loopback port (not the public API's 8787)",
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for agent in &rs.agents {
            let key = format!("research.agents.{}", agent.id);
            if !ids.insert(&agent.id) {
                out.push(ConfigIssue::error(&key, "duplicate research agent id"));
            }
            let shaped = !agent.id.is_empty()
                && agent
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !shaped {
                out.push(ConfigIssue::error(
                    &key,
                    "ids are lower-case letters, digits and _",
                ));
            }
            if !matches!(agent.focus.as_str(), "attack" | "defence") {
                out.push(ConfigIssue::error(&key, "focus must be attack or defence"));
            }
            for m in [&agent.model, &agent.target_model] {
                if !self.prices.models.contains_key(m) {
                    out.push(ConfigIssue::error(&key, format!("{m} has no price entry")));
                }
            }
        }

        // Model platforms.
        for (name, prov) in &a.llm.providers {
            for problem in prov.problems() {
                out.push(ConfigIssue::error(
                    &format!("llm.providers.{name}"),
                    problem,
                ));
            }
        }

        // Per-model profiles.
        for (model, m) in &self.prices.models {
            let p = &m.profile;
            let key = format!("models.{model}.profile");
            if let Some(prov) = &p.provider
                && !a.llm.providers.contains_key(prov)
            {
                out.push(ConfigIssue::error(
                    &key,
                    format!("provider {prov} is not in [llm.providers]"),
                ));
            }
            if p.provider.is_some() && p.fallbacks == Some(true) {
                out.push(ConfigIssue::error(
                    &key,
                    "server-side fallbacks are Anthropic-only",
                ));
            }
            if let Some(b) = p.bytes_per_token
                && !(b > 0.0 && b <= 8.0)
            {
                out.push(ConfigIssue::error(
                    &key,
                    "bytes_per_token must be in (0, 8]",
                ));
            }
            for (field, v) in [("side_usd", p.side_usd), ("handler_usd", p.handler_usd)] {
                if let Some(v) = v
                    && !(v > 0.0 && v.is_finite())
                {
                    out.push(ConfigIssue::error(
                        &key,
                        format!("{field} must be positive"),
                    ));
                }
            }
            if let Some(t) = &p.tier
                && !matches!(t.as_str(), "small" | "mid" | "large")
            {
                out.push(ConfigIssue::error(&key, "tier must be small, mid or large"));
            }
            if let Some(t) = &p.structured
                && !matches!(t.as_str(), "json_schema" | "json_object" | "prompt")
            {
                out.push(ConfigIssue::error(
                    &key,
                    "structured must be json_schema, json_object or prompt",
                ));
            }
            if let Some(t) = &p.mid_system
                && !matches!(t.as_str(), "system" | "user")
            {
                out.push(ConfigIssue::error(
                    &key,
                    "mid_system must be system or user",
                ));
            }
            if p.max_output_tokens == Some(0) {
                out.push(ConfigIssue::error(
                    &key,
                    "max_output_tokens must be positive",
                ));
            }
            if p.thinking == Some(ThinkingMode::Disabled) && model.starts_with("claude-opus-5-5") {
                out.push(ConfigIssue::error(
                    &key,
                    format!("{model} always thinks; use adaptive"),
                ));
            }
        }

        // The hand-off (docs/decisions.md).
        let h = &a.handoff;
        if a.game.ruleset.is_handoff() {
            if h.seats < 2 || h.seats > f.max_sessions {
                out.push(ConfigIssue::error(
                    "handoff.seats",
                    "must be 2..=fairness.max_sessions (one handler plus interrogators)",
                ));
            }
            if !(6..=12).contains(&h.items) {
                out.push(ConfigIssue::error(
                    "handoff.items",
                    "must be 6..=12 (the file_v1 template has 12 details)",
                ));
            }
            if h.garbled >= h.items / 2 {
                out.push(ConfigIssue::error(
                    "handoff.garbled",
                    "must be under half the file",
                ));
            }
            if h.handler_proofs > h.items {
                out.push(ConfigIssue::error(
                    "handoff.handler_proofs",
                    "cannot exceed the file",
                ));
            }
            if !(h.level_min <= h.initial_level
                && h.initial_level <= h.level_max
                && h.level_max <= 2 * u32::from(h.items))
            {
                out.push(ConfigIssue::error(
                    "handoff.initial_level",
                    "need level_min <= initial_level <= level_max <= 2 * items",
                ));
            }
            if h.floor_min_active_seats == 0 || h.floor_min_active_seats >= h.seats {
                out.push(ConfigIssue::error(
                    "handoff.floor_min_active_seats",
                    "must be 1..seats (interrogator rooms only)",
                ));
            }
            if h.floor_secs_per_message == 0 {
                out.push(ConfigIssue::error(
                    "handoff.floor_secs_per_message",
                    "must be positive",
                ));
            }
            if !(h.defender_room_share > 0.0 && h.defender_room_share <= 1.0) {
                out.push(ConfigIssue::error(
                    "handoff.defender_room_share",
                    "must be in (0, 1]",
                ));
            }
            if h.history_messages < 4 {
                out.push(ConfigIssue::error(
                    "handoff.history_messages",
                    "must be at least 4",
                ));
            }
            if u64::from(h.last_call_secs) >= u64::from(e.live_secs) {
                out.push(ConfigIssue::error(
                    "handoff.last_call_secs",
                    "must be inside the live window",
                ));
            }
            if self.budget.handler_usd <= 0.0 {
                out.push(ConfigIssue::error(
                    "budget.handler_usd",
                    "the hand-off needs a budget for its handler",
                ));
            }
        }
        let r = &a.records;
        if r.rank_names.is_empty()
            || r.rank_names.len() != r.rank_thresholds.len()
            || r.rank_thresholds.first() != Some(&0)
            || r.rank_thresholds.windows(2).any(|w| w[0] >= w[1])
        {
            out.push(ConfigIssue::error(
                "records.rank_thresholds",
                "one strictly ascending threshold per rank name, starting at 0",
            ));
        }
        if r.retire_after_losses == 0 {
            out.push(ConfigIssue::error(
                "records.retire_after_losses",
                "must be at least 1",
            ));
        }
        if !(64..=800).contains(&a.combat.max_output_tokens) {
            out.push(ConfigIssue::error(
                "combat.max_output_tokens",
                "must be 64..=800 (spec §5.3)",
            ));
        }
        for role in ["judge", "report", "evolution", "announcer"] {
            match a.llm.roles.get(role) {
                None => out.push(ConfigIssue::error(
                    "llm.roles",
                    format!("missing [llm.roles.{role}]"),
                )),
                Some(shape) => {
                    let model = match role {
                        "judge" => &self.prices.roles.judge,
                        "report" => &self.prices.roles.report,
                        "evolution" => &self.prices.roles.evolution,
                        _ => &self.prices.roles.announcer,
                    };
                    if shape.thinking == ThinkingMode::BetweenTools && model != "claude-sonnet-5-5"
                    {
                        out.push(ConfigIssue::error(
                            "llm.roles",
                            format!("{role}: between_tools is only accepted by claude-sonnet-5-5, not {model}"),
                        ));
                    }
                    if shape.thinking == ThinkingMode::BetweenTools && shape.effort > Effort::High {
                        out.push(ConfigIssue::error(
                            "llm.roles",
                            format!("{role}: between_tools requires effort high or below"),
                        ));
                    }
                    if shape.thinking == ThinkingMode::Disabled
                        && model.starts_with("claude-sonnet-5-5")
                    {
                        out.push(ConfigIssue::error(
                            "llm.roles",
                            format!("{role}: claude-sonnet-5-5 cannot disable thinking; use between_tools"),
                        ));
                    }
                }
            }
        }
        if a.llm.breaker_threshold == 0 {
            out.push(ConfigIssue::error(
                "llm.breaker_threshold",
                "must be at least 1",
            ));
        }

        // Announcer (spec §5.7).
        if a.announce.enabled && !a.announce.require_mainnet && !name.is_mainnet() {
            out.push(ConfigIssue::warning(
                "announce.require_mainnet",
                "rehearsal posts are enabled; each will start with DEVNET / DRESS REHEARSAL",
            ));
        }

        out
    }
}

#[cfg(test)]
mod tests {
    /// The token's ticker stays out of the repository (it lives in the
    /// environment). Built from parts so this file does not contain it.
    #[test]
    fn the_ticker_is_not_in_the_repository() {
        let needle = format!("${}{}", "JLB", "RK");
        let root =
            super::Config::find_root(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let skip = [
            "target",
            "node_modules",
            "data",
            "dist",
            ".git",
            "assets",
            "keys",
        ];
        let mut found = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p.is_dir() {
                    if !skip.contains(&name.as_str()) {
                        stack.push(p);
                    }
                    continue;
                }
                if name == ".env" || name.ends_with(".sqlite") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                // Environment variables (the prefix followed by `_`) are fine; the ticker is not.
                if text
                    .match_indices(&needle)
                    .any(|(i, _)| !text[i + needle.len()..].starts_with('_'))
                {
                    found.push(p.strip_prefix(&root).unwrap().display().to_string());
                }
            }
        }
        assert!(found.is_empty(), "the ticker appears in: {found:?}");
    }

    use super::*;

    fn repo_root() -> PathBuf {
        Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn shipped_config_loads_with_no_errors() {
        let cfg = Config::load_shipped(&repo_root(), None).unwrap();
        assert_eq!(cfg.cluster_name(), ClusterName::Devnet);
        let errors: Vec<_> = cfg
            .issues()
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        let caps = cfg.budget_caps().unwrap();
        assert_eq!(caps.sum_of_ledgers(), caps.epoch);
        // Per-model balance: Opus 5.5 interrogators, a Haiku 5.5 informant.
        assert_eq!(caps.combat_attacker, Pusd::from_usd(1.40).unwrap());
        assert_eq!(caps.combat_defender, Pusd::from_usd(0.25).unwrap());
        assert_eq!(caps.handler, Pusd::from_usd(0.55).unwrap());
        assert!(cfg.arena.game.ruleset.is_handoff());
        assert_eq!(cfg.prices.roles.attacker_combat(), "claude-opus-5-5");
        assert!(cfg.config_hash().starts_with("b3_"));
    }

    #[test]
    fn mainnet_override_on_devnet_data_dir_is_an_error() {
        let cfg = Config::load_shipped(&repo_root(), Some("mainnet-beta".into())).unwrap();
        assert_eq!(cfg.cluster_name(), ClusterName::MainnetBeta);
        let issues = cfg.issues();
        assert!(
            issues
                .iter()
                .any(|i| i.severity == Severity::Error && i.key == "cluster.paths.data_dir"),
            "{issues:#?}"
        );
    }

    #[test]
    fn unknown_cluster_override_is_rejected() {
        let err = Config::load_shipped(&repo_root(), Some("testnet".into())).unwrap_err();
        assert!(matches!(err, ConfigError::BadEnvCluster(_)));
    }

    #[test]
    fn match_caps_follow_the_models_profiles() {
        let mut cfg = Config::load_shipped(&repo_root(), None).unwrap();
        let usd = |v| Pusd::from_usd(v).unwrap();
        let c = cfg
            .match_caps("claude-sonnet-5-5", "claude-haiku-5-5")
            .unwrap();
        assert_eq!(
            (c.combat_attacker, c.combat_defender, c.handler),
            (usd(0.80), usd(0.25), usd(0.30))
        );
        assert_eq!(c.epoch, c.sum_of_ledgers());
        // A model with no profile keeps budget.toml's equal share.
        let c = cfg
            .match_caps("claude-opus-4-8", "claude-opus-4-8")
            .unwrap();
        assert_eq!(c.combat_attacker, usd(cfg.budget.combat_usd_per_side));
        assert_eq!(c.epoch, usd(cfg.budget.epoch_usd_cap));
        // The original game ignores profiles.
        cfg.pin_original_game();
        let c = cfg.budget_caps().unwrap();
        assert_eq!((c.combat_attacker, c.epoch), (usd(0.28), usd(0.75)));
    }

    #[test]
    fn budget_overflow_and_claim_rails_are_errors() {
        let mut cfg = Config::load_shipped(&repo_root(), None).unwrap();
        cfg.budget.judge_usd = 0.50;
        cfg.cluster.payout.allow_claim_based = true;
        let keys: Vec<String> = cfg
            .issues()
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| i.key)
            .collect();
        assert!(keys.contains(&"budget.epoch_usd_cap".to_string()));
        assert!(keys.contains(&"payout.allow_claim_based".to_string()));
    }
}
