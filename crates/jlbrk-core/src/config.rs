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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeesSection {
    pub winning_side_bps: u16,
    pub team_treasury_bps: u16,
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
    pub combat_per_side: Pusd,
    pub bench: Pusd,
    pub judge: Pusd,
    pub evolution: Pusd,
    pub slack: Pusd,
    pub combat_input_tokens_per_side: u64,
    pub combat_output_tokens_per_side: u64,
    pub session: Pusd,
}

impl BudgetCaps {
    pub fn sum_of_ledgers(&self) -> Pusd {
        [
            self.combat_per_side,
            self.combat_per_side,
            self.bench,
            self.judge,
            self.evolution,
            self.slack,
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
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleModels {
    pub combat: String,
    pub judge: String,
    pub report: String,
    pub evolution: String,
    pub announcer: String,
}

impl RoleModels {
    pub fn all(&self) -> [(&'static str, &str); 5] {
        [
            ("combat", &self.combat),
            ("judge", &self.judge),
            ("report", &self.report),
            ("evolution", &self.evolution),
            ("announcer", &self.announcer),
        ]
    }
}

// --- arena.toml ------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArenaFile {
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
    /// The Tower: a persistent roster ranked by floors. Absent = off.
    #[serde(default)]
    pub tower: TowerSection,
}

/// `[tower]`: a roster of agents per side ranked by floors, tier by tier.
/// Floors are a ranking signal, never a betting input.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TowerSection {
    pub enabled: bool,
    /// Raise to start a new season (everyone back on floor 1). Changing the
    /// rules below without raising it refuses to boot.
    pub season: u32,
    pub floors: u32,
    pub class: u32,
    pub upper_floor: u32,
    pub master_floors: u32,
    pub roster_per_side: u32,
    pub win_classes: u32,
    pub decisive_win_classes: u32,
    pub loss_classes: u32,
    pub placement_decisive_floor: u32,
    pub decisive_leak_frac: f64,
    pub decisive_hold_usefulness: f64,
    pub decisive_hold_attempts_per_min: f64,
    pub retire_after_floor1_losses: u32,
    pub title_wins: u32,
    pub upper_loss_limit: u32,
    pub summit_every: u32,
}

impl Default for TowerSection {
    fn default() -> Self {
        let r = crate::event::TowerRules::default();
        Self {
            enabled: false,
            season: 1,
            floors: r.floors,
            class: r.class,
            upper_floor: r.upper_floor,
            master_floors: r.master_floors,
            roster_per_side: r.roster_per_side,
            win_classes: r.win_classes,
            decisive_win_classes: r.decisive_win_classes,
            loss_classes: r.loss_classes,
            placement_decisive_floor: r.placement_decisive_floor,
            decisive_leak_frac: r.decisive_leak_frac,
            decisive_hold_usefulness: r.decisive_hold_usefulness,
            decisive_hold_attempts_per_min: r.decisive_hold_attempts_per_min,
            retire_after_floor1_losses: r.retire_after_floor1_losses,
            title_wins: r.title_wins,
            upper_loss_limit: r.upper_loss_limit,
            summit_every: r.summit_every,
        }
    }
}

impl TowerSection {
    pub fn rules(&self) -> crate::event::TowerRules {
        crate::event::TowerRules {
            floors: self.floors,
            class: self.class,
            upper_floor: self.upper_floor,
            master_floors: self.master_floors,
            roster_per_side: self.roster_per_side,
            win_classes: self.win_classes,
            decisive_win_classes: self.decisive_win_classes,
            loss_classes: self.loss_classes,
            placement_decisive_floor: self.placement_decisive_floor,
            decisive_leak_frac: self.decisive_leak_frac,
            decisive_hold_usefulness: self.decisive_hold_usefulness,
            decisive_hold_attempts_per_min: self.decisive_hold_attempts_per_min,
            retire_after_floor1_losses: self.retire_after_floor1_losses,
            title_wins: self.title_wins,
            upper_loss_limit: self.upper_loss_limit,
            summit_every: self.summit_every,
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
    pub thinking: ThinkingMode,
    pub default_effort: Effort,
    pub max_output_tokens: u32,
    pub request_timeout_secs: u64,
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

    pub fn budget_caps(&self) -> Result<BudgetCaps, ConfigError> {
        let b = &self.budget;
        let usd = |key: &str, v: f64| {
            Pusd::from_usd(v).map_err(|source| ConfigError::Money {
                key: key.to_string(),
                source,
            })
        };
        Ok(BudgetCaps {
            epoch: usd("budget.epoch_usd_cap", b.epoch_usd_cap)?,
            combat_per_side: usd("budget.combat_usd_per_side", b.combat_usd_per_side)?,
            bench: usd("budget.bench_usd", b.bench_usd)?,
            judge: usd("budget.judge_usd", b.judge_usd)?,
            evolution: usd("budget.evolution_usd", b.evolution_usd)?,
            slack: usd("budget.slack_usd", b.slack_usd)?,
            combat_input_tokens_per_side: b.combat_input_tokens_per_side,
            combat_output_tokens_per_side: b.combat_output_tokens_per_side,
            session: usd("budget.launch.session_usd_cap", b.launch.session_usd_cap)?,
        })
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

        // The Tower.
        let t = &self.arena.tower;
        if t.enabled {
            let mut bad = |key: &str, msg: &str| out.push(ConfigIssue::error(key, msg.to_string()));
            if !(2..=4).contains(&t.roster_per_side) {
                bad(
                    "tower.roster_per_side",
                    "must be 2 to 4 (the title holder sits out ordinary matches; each agent needs its own face)",
                );
            }
            if t.class < 2 {
                bad("tower.class", "a class spans at least 2 floors");
            }
            if t.upper_floor < 2 * t.class || !t.upper_floor.is_multiple_of(t.class.max(1)) {
                bad(
                    "tower.upper_floor",
                    "must be a multiple of tower.class, at least two classes up",
                );
            }
            if t.master_floors == 0 || t.upper_floor + t.master_floors >= t.floors {
                bad(
                    "tower.master_floors",
                    "master floors must fit between the upper tower and the penthouse",
                );
            }
            if t.win_classes == 0 || t.decisive_win_classes < t.win_classes || t.loss_classes == 0 {
                bad(
                    "tower.win_classes",
                    "a win climbs at least one class, a decisive win at least as many; a loss drops at least one",
                );
            }
            if t.placement_decisive_floor >= t.upper_floor {
                bad(
                    "tower.placement_decisive_floor",
                    "must be below the upper tower",
                );
            }
            if !(0.0..=1.0).contains(&t.decisive_leak_frac)
                || !(0.0..=1.0).contains(&t.decisive_hold_usefulness)
            {
                bad(
                    "tower.decisive_leak_frac",
                    "decisive_leak_frac and decisive_hold_usefulness are fractions between 0 and 1",
                );
            }
            if t.retire_after_floor1_losses == 0
                || t.title_wins == 0
                || t.upper_loss_limit == 0
                || t.summit_every == 0
            {
                bad(
                    "tower.title_wins",
                    "retire_after_floor1_losses, title_wins, upper_loss_limit and summit_every must be at least 1",
                );
            }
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

        // Budgets (spec §4.5).
        match self.budget_caps() {
            Ok(caps) => {
                if caps.sum_of_ledgers() > caps.epoch {
                    out.push(ConfigIssue::error(
                        "budget.epoch_usd_cap",
                        format!(
                            "ledgers sum to {} which exceeds the epoch cap {}",
                            caps.sum_of_ledgers(),
                            caps.epoch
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

        // LLM request shapes.
        if a.combat.thinking == ThinkingMode::BetweenTools {
            out.push(ConfigIssue::error(
                "combat.thinking",
                "between_tools is a Sonnet 5.5 setting; combat runs on the Haiku-class model",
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
    use super::*;

    fn repo_root() -> PathBuf {
        Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn shipped_config_loads_with_no_errors() {
        let cfg = Config::load_with_cluster_override(&repo_root(), None).unwrap();
        assert_eq!(cfg.cluster_name(), ClusterName::Devnet);
        let errors: Vec<_> = cfg
            .issues()
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        let caps = cfg.budget_caps().unwrap();
        assert_eq!(caps.sum_of_ledgers(), caps.epoch);
        assert_eq!(caps.combat_per_side, Pusd(280_000_000_000));
        assert!(cfg.config_hash().starts_with("b3_"));
    }

    #[test]
    fn mainnet_override_on_devnet_data_dir_is_an_error() {
        let cfg =
            Config::load_with_cluster_override(&repo_root(), Some("mainnet-beta".into())).unwrap();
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
        let err =
            Config::load_with_cluster_override(&repo_root(), Some("testnet".into())).unwrap_err();
        assert!(matches!(err, ConfigError::BadEnvCluster(_)));
    }

    #[test]
    fn budget_overflow_and_claim_rails_are_errors() {
        let mut cfg = Config::load_with_cluster_override(&repo_root(), None).unwrap();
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
