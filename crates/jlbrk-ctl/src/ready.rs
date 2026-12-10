//! `jlbrk-ctl ready` and `jlbrk-ctl set-mainnet-ca` (spec §9.2).
//!
//! `ready --cluster mainnet-beta` checks the mainnet profile
//! (`config/cluster.mainnet-beta.toml`) while the arena keeps running on
//! devnet. `set-mainnet-ca <CA>` re-runs that checklist, validates the CA on
//! mainnet, and only then (without `--dry-run`) initialises the bets config
//! for that mint and promotes the profile to `config/cluster.toml` with a
//! fresh `data/mainnet/`. Anything red refuses, and nothing is written.
//!
//! Every network fact comes through [`Probe`], so each refusal is tested
//! against fixtures without a network or keys.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use jlbrk_chain::Pubkey;
use jlbrk_chain::programs::{PUMP, PUMP_AMM, SYSTEM, TOKEN, TOKEN_2022};
use jlbrk_core::config::{ClusterName, Config, Severity};
use jlbrk_core::secrets::Secrets;
use jlbrk_core::time::fmt_utc;
use jlbrk_store::Store;
use serde::Serialize;

pub const MAINNET_PROFILE: &str = "config/cluster.mainnet-beta.toml";
pub const ACTIVE_CLUSTER: &str = "config/cluster.toml";
pub const DEVNET_BACKUP: &str = "config/cluster.devnet.toml";

/// A system account needs this many lamports to exist (rent floor, no data).
pub const RENT_FLOOR_LAMPORTS: u64 = 890_880;
/// Ops co-signs and fronts Bet rent; below this it is a warning.
pub const OPS_LOW_LAMPORTS: u64 = 50_000_000;
/// Largest clock difference to the chain that still counts as sane.
pub const MAX_CLOCK_SKEW_SECS: i64 = 30;
/// Rent ops locks in each match's Epoch account (8 + about 415 bytes, a
/// little over the exact figure); jlbrk-bets does not close it yet.
pub const EPOCH_RENT_LAMPORTS: u64 = 3_900_000;
/// The host of an RPC URL, lowercased: safe to print, unlike the URL, whose
/// path or query often carries the provider's API key.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// The public mainnet endpoint: rate-limited, unfit for a live arena.
pub const PUBLIC_MAINNET_RPC_HOST: &str = "api.mainnet-beta.solana.com";
/// What the self-funded launch needs in the creator wallet before betting
/// opens: the bets program deposit and deploy fees, plus ops, payout and
/// treasury funding (docs/decisions.md, 2026-12-09).
pub const LAUNCH_COST_LAMPORTS: u64 = 2_950_000_000;

/// Which launch the checklist is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Real matches and on-chain betting (`--launch --chain`).
    Betting,
    /// Real matches on mainnet with betting off (`--launch`, no `--chain`):
    /// nothing is signed or sent, so keys, balances and the bets program are
    /// needed only before betting opens.
    DisplayOnly,
}

/// Items a display-only launch does not need yet: in that mode a failure is
/// a warning, "needed before betting".
const BETTING_ONLY_ITEMS: &[&str] = &[
    "treasury",
    "ops key",
    "payout key",
    "creator key",
    "payout buffer",
    "ops balance",
    "creator balance",
    "bets.program",
    "oracle",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Not checked (`--offline`); never green.
    Skip,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Warn => "WARN",
            Status::Fail => "FAIL",
            Status::Skip => "SKIP",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub status: Status,
    pub item: String,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Checklist {
    pub cluster: String,
    pub checks: Vec<Check>,
}

impl Checklist {
    fn push(&mut self, status: Status, item: &str, detail: impl Into<String>) {
        self.checks.push(Check {
            status,
            item: item.into(),
            detail: detail.into(),
        });
    }

    pub fn green(&self) -> bool {
        self.checks
            .iter()
            .all(|c| matches!(c.status, Status::Pass | Status::Warn))
    }

    pub fn red(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|c| matches!(c.status, Status::Fail | Status::Skip))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct AccountInfo {
    pub owner: Pubkey,
    pub executable: bool,
    pub lamports: u64,
}

#[derive(Clone, Debug)]
pub struct MintReport {
    pub ok: bool,
    pub problems: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRole {
    Ops,
    Payout,
    Creator,
}

impl KeyRole {
    pub fn env(self) -> &'static str {
        match self {
            KeyRole::Ops => "JLBRK_OPS_KEYPAIR",
            KeyRole::Payout => "JLBRK_PAYOUT_KEYPAIR",
            KeyRole::Creator => "JLBRK_CREATOR_KEYPAIR",
        }
    }
    fn name(self) -> &'static str {
        match self {
            KeyRole::Ops => "ops",
            KeyRole::Payout => "payout",
            KeyRole::Creator => "creator",
        }
    }
}

/// Everything `ready` and `set-mainnet-ca` learn from outside the repo.
#[async_trait::async_trait]
pub trait Probe: Send + Sync {
    async fn genesis(&self) -> Result<String>;
    async fn account(&self, key: &Pubkey) -> Result<Option<AccountInfo>>;
    /// A Pyth SOL/USD price that passed the feed, staleness and confidence checks.
    async fn sol_usd(&self) -> Result<f64>;
    /// Block time of a recent slot, unix seconds.
    async fn chain_time_unix(&self) -> Result<i64>;
    /// Whether ANTHROPIC_API_KEY is set (checked even offline).
    fn anthropic_key_set(&self) -> bool;
    /// One-token call to the combat model; returns the serving model.
    async fn anthropic(&self) -> Result<String>;
    /// Load a role key from its environment path and sign a no-op transaction
    /// offline (never sent). Returns the key's address.
    fn signer(&self, role: KeyRole) -> Result<Pubkey>;
    /// pump.fun shape checks for `mint` against the configured creator.
    async fn inspect_mint(&self, mint: &Pubkey) -> Result<MintReport>;
    /// Create the jlbrk-bets config for `mint` (signed by ops) unless it
    /// exists; an existing one must match. Only the live flip calls this.
    async fn ensure_bets_config(&self, mint: &Pubkey) -> Result<String>;
    /// Creator fees for `mint` not yet claimed into the creator wallet
    /// (pump.fun's creator vaults plus the coin's un-swept bucket), lamports.
    async fn pending_creator_fees(&self, mint: &Pubkey) -> Result<u64>;
    /// An environment variable (blank counts as unset). Tests override it.
    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.trim().is_empty())
    }
}

/// Environment overrides that would keep a mainnet run off its own file:
/// `JLBRK_CLUSTER_CONFIG` replaces `config/cluster.toml` outright, and a
/// `JLBRK_CLUSTER` other than mainnet-beta renames it (and then the data
/// directory check refuses to start).
pub fn env_findings(cluster: Option<&str>, cluster_config: Option<&str>) -> Vec<(Status, String)> {
    let mut out = vec![];
    if let Some(p) = cluster_config {
        out.push((
            Status::Fail,
            format!("JLBRK_CLUSTER_CONFIG is set ({p}); remove it from .env so the arena reads config/cluster.toml"),
        ));
    }
    match cluster {
        Some(n) if n != ClusterName::MainnetBeta.as_str() => out.push((
            Status::Fail,
            format!("JLBRK_CLUSTER is {n}; remove it from .env before the switch"),
        )),
        _ => {}
    }
    if out.is_empty() {
        out.push((
            Status::Pass,
            "no cluster overrides in the environment".into(),
        ));
    }
    out
}

/// Roster models that will not play, and why: their platform key is not set,
/// they are wallet-paid with x402 off, or they have not passed
/// `jlbrk-ctl check --model`. Claude models are covered by the anthropic check.
pub fn roster_findings(
    cfg: &Config,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<(Status, String)> {
    let checked = jlbrk_engine::arena::open_models_available(cfg, |_| true);
    let mut seen = std::collections::BTreeSet::new();
    let mut out = vec![];
    let mut playing = 0;
    let roster = &cfg.arena.roster;
    for m in roster.attackers.iter().chain(&roster.defenders) {
        if !seen.insert(m.clone()) {
            continue;
        }
        let Some(provider) = cfg
            .prices
            .models
            .get(m)
            .and_then(|p| p.profile.provider.clone())
        else {
            continue;
        };
        let Some(section) = cfg.arena.llm.providers.get(&provider) else {
            out.push((
                Status::Fail,
                format!("{m}: provider {provider} is not configured"),
            ));
            continue;
        };
        let why = if section.wallet_paid() {
            (!cfg.cluster.x402.enabled).then(|| "wallet-paid and [x402] is off".to_string())
        } else if env(&section.key_env).is_none() {
            Some(format!("{} is not set", section.key_env))
        } else {
            None
        };
        let why = why.or_else(|| {
            (roster.require_check && !checked.contains(m))
                .then(|| format!("run jlbrk-ctl check --model {m}"))
        });
        match why {
            Some(w) => out.push((Status::Warn, format!("{m} will not play: {w}"))),
            None => playing += 1,
        }
    }
    out.push((
        Status::Pass,
        format!("{playing} open model(s) ready to play"),
    ));
    out
}

/// The config `ready` checks for `cluster`: the active one if it is that
/// cluster, else (for mainnet-beta) the mainnet profile.
pub fn target_config(root: &Path, cluster: ClusterName) -> Result<(Config, PathBuf)> {
    let active = Config::load(root)?;
    if active.cluster_name() == cluster && active.cluster_env_override.is_none() {
        return Ok((active, root.join(ACTIVE_CLUSTER)));
    }
    if cluster.is_mainnet() {
        let p = root.join(MAINNET_PROFILE);
        let cfg = Config::load_with_cluster_file(root, &p)
            .with_context(|| format!("reading the mainnet profile {MAINNET_PROFILE}"))?;
        if !cfg.cluster_name().is_mainnet() {
            bail!("{MAINNET_PROFILE} does not say name = \"mainnet-beta\"");
        }
        return Ok((cfg, p));
    }
    bail!(
        "the active config is {}; `ready --cluster {}` checks only the active cluster or mainnet-beta",
        active.cluster_name(),
        cluster
    )
}

fn parse_key(s: &str) -> Option<Pubkey> {
    Pubkey::from_str(s.trim()).ok()
}

fn idl_program_id(root: &Path) -> Option<String> {
    let text =
        std::fs::read_to_string(root.join("programs/jlbrk-bets/idl/jlbrk_bets.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v["address"].as_str().map(str::to_string)
}

/// Run every §9.2 check. With `offline`, network checks are SKIP (not green).
pub async fn evaluate(root: &Path, cfg: &Config, probe: &dyn Probe, offline: bool) -> Checklist {
    evaluate_for(root, cfg, probe, offline, Mode::Betting).await
}

/// The checklist for `mode`. A display-only launch still needs everything the
/// matches and the site need; the signing keys, balances, the bets program
/// and the price oracle only warn ("needed before betting").
pub async fn evaluate_for(
    root: &Path,
    cfg: &Config,
    probe: &dyn Probe,
    offline: bool,
    mode: Mode,
) -> Checklist {
    let mut l = evaluate_all(root, cfg, probe, offline, mode).await;
    if mode == Mode::DisplayOnly {
        for c in &mut l.checks {
            if c.status == Status::Fail && BETTING_ONLY_ITEMS.contains(&c.item.as_str()) {
                c.status = Status::Warn;
                c.detail = format!("needed before betting: {}", c.detail);
            }
        }
    }
    l
}

async fn evaluate_all(
    root: &Path,
    cfg: &Config,
    probe: &dyn Probe,
    offline: bool,
    mode: Mode,
) -> Checklist {
    let mut l = Checklist {
        cluster: cfg.cluster_name().as_str().into(),
        checks: vec![],
    };
    let c = &cfg.cluster;
    let name = cfg.cluster_name();
    let skip =
        |l: &mut Checklist, item: &str| l.push(Status::Skip, item, "not checked (--offline)");

    // Config cross-checks for this cluster (data_dir naming, RPC, oracle, models).
    let issues = cfg.issues();
    let errors: Vec<_> = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .collect();
    if errors.is_empty() {
        l.push(Status::Pass, "config", "no errors for this cluster");
    } else {
        for i in errors {
            l.push(Status::Fail, "config", format!("{}: {}", i.key, i.message));
        }
    }
    // The RPC the arena will actually use (Config::rpc_url's order). The
    // file's public endpoint is only a fallback when .env names another.
    let effective_rpc = name
        .is_mainnet()
        .then(|| probe.env("SOLANA_RPC_URL_MAINNET"))
        .flatten()
        .or_else(|| probe.env("SOLANA_RPC_URL"))
        .unwrap_or_else(|| c.cluster.rpc_url.clone());
    let rpc_overridden = effective_rpc != c.cluster.rpc_url;
    for i in issues.iter().filter(|i| i.severity == Severity::Warning) {
        if i.key == "cluster.rpc_url" && rpc_overridden {
            continue;
        }
        l.push(Status::Warn, "config", format!("{}: {}", i.key, i.message));
    }
    if rpc_overridden {
        l.push(
            Status::Pass,
            "rpc endpoint",
            format!(
                "{} from .env (the file's endpoint is only a fallback)",
                url_host(&effective_rpc).unwrap_or_else(|| "unparsed URL".into())
            ),
        );
    }

    // RPC is the cluster it claims.
    if offline {
        skip(&mut l, "rpc");
    } else {
        match probe.genesis().await {
            Ok(g) => match name.expected_genesis_hash() {
                Some(want) if want == g => {
                    l.push(Status::Pass, "rpc", format!("genesis {g} is {name}"))
                }
                Some(want) => l.push(
                    Status::Fail,
                    "rpc",
                    format!("RPC genesis {g} is not {name} ({want}); check SOLANA_RPC_URL"),
                ),
                None => l.push(Status::Pass, "rpc", format!("genesis {g}")),
            },
            Err(e) => l.push(Status::Fail, "rpc", format!("unreachable: {e:#}")),
        }
    }

    if name.is_mainnet() {
        if effective_rpc.contains(PUBLIC_MAINNET_RPC_HOST)
            && cfg.arena.betting.enabled
            && mode == Mode::Betting
        {
            l.push(
                Status::Fail,
                "rpc",
                "the arena would use the public mainnet endpoint; set SOLANA_RPC_URL_MAINNET in .env to a paid RPC",
            );
        }
        // Nothing in the environment overrides the mainnet file.
        let (cl, cc) = (
            probe.env("JLBRK_CLUSTER"),
            probe.env("JLBRK_CLUSTER_CONFIG"),
        );
        for (st, d) in env_findings(cl.as_deref(), cc.as_deref()) {
            l.push(st, "environment", d);
        }
    }

    // Wallets: set, valid, and the treasury is none of the signing keys.
    let w = &c.wallets;
    let addrs = [
        ("creator_public", &w.creator_public),
        ("ops_public", &w.ops_public),
        ("payout_public", &w.payout_public),
        ("team_treasury_public", &w.team_treasury_public),
        ("operator_public", &w.operator_public),
    ];
    let mut wallets_ok = true;
    for (k, v) in addrs {
        if v.trim().is_empty() {
            wallets_ok = false;
            l.push(Status::Fail, "wallets", format!("{k} is empty"));
        } else if parse_key(v).is_none() {
            wallets_ok = false;
            l.push(
                Status::Fail,
                "wallets",
                format!("{k} is not a valid address"),
            );
        }
    }
    let treasury = parse_key(&w.team_treasury_public);
    if let Some(t) = treasury {
        for (k, v) in [
            ("ops_public", &w.ops_public),
            ("payout_public", &w.payout_public),
            ("creator_public", &w.creator_public),
        ] {
            if parse_key(v) == Some(t) {
                wallets_ok = false;
                l.push(
                    Status::Fail,
                    "wallets",
                    format!("team_treasury_public equals {k}; the treasury is receive-only and never a key this app holds"),
                );
            }
        }
    }
    if wallets_ok {
        l.push(
            Status::Pass,
            "wallets",
            "all set; treasury is receive-only and distinct",
        );
    }

    // The treasury exists, so a small team share can land.
    match (treasury, offline) {
        (None, _) => l.push(Status::Fail, "treasury", "no valid treasury address"),
        (Some(_), true) => skip(&mut l, "treasury"),
        (Some(t), false) => match probe.account(&t).await {
            Ok(Some(a)) if a.lamports >= RENT_FLOOR_LAMPORTS => l.push(
                Status::Pass,
                "treasury",
                format!("{t} exists ({} lamports)", a.lamports),
            ),
            Ok(_) => l.push(
                Status::Fail,
                "treasury",
                format!(
                    "{t} must hold at least {RENT_FLOOR_LAMPORTS} lamports (rent floor) on {name}"
                ),
            ),
            Err(e) => l.push(Status::Fail, "treasury", format!("{e:#}")),
        },
    }

    // Signing keys load, match the config, and sign a no-op offline.
    for (role, want) in [
        (KeyRole::Ops, &w.ops_public),
        (KeyRole::Payout, &w.payout_public),
        (KeyRole::Creator, &w.creator_public),
    ] {
        let item = format!("{} key", role.name());
        match probe.signer(role) {
            Ok(k) if parse_key(want) == Some(k) => l.push(
                Status::Pass,
                &item,
                format!("{} loads and signs a no-op offline", role.env()),
            ),
            Ok(k) => l.push(
                Status::Fail,
                &item,
                format!(
                    "{} is {k}, not the configured {}_public",
                    role.env(),
                    role.name()
                ),
            ),
            Err(e) => l.push(Status::Fail, &item, format!("{e:#}")),
        }
    }

    // Balances: the payout buffer is required, low ops SOL is a warning.
    if offline {
        skip(&mut l, "balances");
    } else {
        if let Some(p) = parse_key(&w.payout_public) {
            let min = c.payout.min_buffer_lamports;
            match probe.account(&p).await {
                Ok(Some(a)) if a.lamports >= min => l.push(
                    Status::Pass,
                    "payout buffer",
                    format!("{} lamports (minimum {min})", a.lamports),
                ),
                Ok(a) => l.push(
                    Status::Fail,
                    "payout buffer",
                    format!(
                        "{} lamports; fund the payout wallet to at least {min}",
                        a.map_or(0, |a| a.lamports)
                    ),
                ),
                Err(e) => l.push(Status::Fail, "payout buffer", format!("{e:#}")),
            }
        }
        if let Some(o) = parse_key(&w.ops_public) {
            // Each match locks an Epoch account's rent; keep a day's worth.
            let stride = u64::from(cfg.arena.epoch.stride_secs.max(1));
            let per_day = 86_400 / stride * EPOCH_RENT_LAMPORTS;
            let low = OPS_LOW_LAMPORTS.max(per_day);
            let hours = |lamports: u64| lamports / EPOCH_RENT_LAMPORTS * stride / 3600;
            match probe.account(&o).await {
                Ok(Some(a)) if a.lamports >= low => l.push(
                    Status::Pass,
                    "ops balance",
                    format!(
                        "{} lamports, about {} h of match rent",
                        a.lamports,
                        hours(a.lamports)
                    ),
                ),
                Ok(a) => {
                    let n = a.map_or(0, |a| a.lamports);
                    l.push(
                        Status::Warn,
                        "ops balance",
                        format!(
                            "{n} lamports, about {} h of match rent; ops pays fees, fronts Bet rent and locks {EPOCH_RENT_LAMPORTS} per match (about {per_day} a day)",
                            hours(n)
                        ),
                    )
                }
                Err(e) => l.push(Status::Fail, "ops balance", format!("{e:#}")),
            }
        }
        // `jlbrk-api --chain` refuses to start below the rent floor.
        if let Some(cr) = parse_key(&w.creator_public) {
            match probe.account(&cr).await {
                Ok(Some(a)) if a.lamports >= RENT_FLOOR_LAMPORTS => l.push(
                    Status::Pass,
                    "creator balance",
                    format!("{} lamports", a.lamports),
                ),
                Ok(a) => l.push(
                    Status::Fail,
                    "creator balance",
                    format!(
                        "{} lamports; the creator wallet needs at least {RENT_FLOOR_LAMPORTS} (rent floor) or the arena will not start",
                        a.map_or(0, |a| a.lamports)
                    ),
                ),
                Err(e) => l.push(Status::Fail, "creator balance", format!("{e:#}")),
            }
        }
    }

    // jlbrk-bets is deployed with the id this build declares.
    let program = c.bets.program_id.trim();
    let idl = idl_program_id(root);
    if program.is_empty() {
        l.push(
            Status::Fail,
            "bets.program",
            format!("bets.program_id is empty; deploy jlbrk-bets on {name} first"),
        );
    } else if idl.as_deref() != Some(program) {
        l.push(
            Status::Fail,
            "bets.program",
            format!(
                "bets.program_id {program} is not the id this build declares ({}); deploy the program built from this repo",
                idl.as_deref().unwrap_or("IDL missing")
            ),
        );
    } else if offline {
        skip(&mut l, "bets.program");
    } else {
        match parse_key(program) {
            None => l.push(Status::Fail, "bets.program", "not a valid address"),
            Some(p) => match probe.account(&p).await {
                Ok(Some(a)) if a.executable => l.push(
                    Status::Pass,
                    "bets.program",
                    format!("{p} deployed on {name}"),
                ),
                Ok(_) => l.push(
                    Status::Fail,
                    "bets.program",
                    format!("{p} is not deployed on {name}"),
                ),
                Err(e) => l.push(Status::Fail, "bets.program", format!("{e:#}")),
            },
        }
    }

    // The combat model answers.
    if !probe.anthropic_key_set() {
        l.push(Status::Fail, "anthropic", "ANTHROPIC_API_KEY is not set");
    } else if offline {
        skip(&mut l, "anthropic");
    } else {
        match probe.anthropic().await {
            Ok(m) => l.push(
                Status::Pass,
                "anthropic",
                format!(
                    "1-token call to {} answered (served by {m})",
                    cfg.prices.roles.combat
                ),
            ),
            Err(e) => l.push(Status::Fail, "anthropic", format!("{e:#}")),
        }
    }

    // The oracle is reachable and sane on this cluster.
    if offline {
        skip(&mut l, "oracle");
    } else {
        match probe.sol_usd().await {
            Ok(p) => l.push(
                Status::Pass,
                "oracle",
                format!("Pyth SOL/USD ${p:.2}, fresh and tight"),
            ),
            Err(e) => l.push(Status::Fail, "oracle", format!("{e:#}")),
        }
    }

    // Compliance surfaces ship (spec §8.7): 18+, current Terms, disclaimer.
    let comp = &cfg.arena.compliance;
    if comp.age_gate_min_years < 18 {
        l.push(
            Status::Fail,
            "compliance",
            format!(
                "age gate is {}; it must be at least 18",
                comp.age_gate_min_years
            ),
        );
    }
    let terms = std::fs::read_to_string(root.join("web/public/legal/terms.md")).unwrap_or_default();
    if terms.trim().is_empty() {
        l.push(
            Status::Fail,
            "compliance",
            "web/public/legal/terms.md is missing",
        );
    } else if !terms.contains(&comp.tos_version) {
        l.push(
            Status::Fail,
            "compliance",
            format!("the Terms do not carry tos_version {}", comp.tos_version),
        );
    } else if terms.contains("PLACEHOLDER") || terms.contains("(STUB") {
        l.push(
            Status::Fail,
            "compliance",
            "the Terms are still the placeholder; replace them with counsel-reviewed text (spec §13.1)",
        );
    }
    let disclaimer = std::fs::read_to_string(root.join(&comp.disclaimer_path)).unwrap_or_default();
    if disclaimer.trim().is_empty() {
        l.push(
            Status::Fail,
            "compliance",
            format!("{} is missing", comp.disclaimer_path),
        );
    }
    if !c.bets.compliance_cosign {
        l.push(
            Status::Fail,
            "compliance",
            "bets.compliance_cosign must be true (decision 2)",
        );
    }
    if !l.checks.iter().any(|x| x.item == "compliance") {
        l.push(
            Status::Pass,
            "compliance",
            format!("18+ gate, Terms {}, disclaimer", comp.tos_version),
        );
    }

    // The site serves web/dist: its Terms must be the ones checked above.
    match std::fs::read_to_string(root.join("web/dist/legal/terms.md")) {
        Ok(built) if built == terms => {
            l.push(Status::Pass, "site build", "web/dist has the current Terms")
        }
        Ok(_) => l.push(
            Status::Fail,
            "site build",
            "web/dist/legal/terms.md differs from web/public; run npm run build",
        ),
        Err(_) => l.push(
            Status::Warn,
            "site build",
            "web/dist is not built; run npm run build before starting the arena",
        ),
    }

    // Betting and the token page.
    if !cfg.arena.betting.enabled {
        l.push(
            Status::Warn,
            "betting",
            "[betting] enabled = false: the arena opens display-only and --chain refuses to start",
        );
    }
    if !c.token.mint.trim().is_empty() && c.token.buy_url.trim().is_empty() {
        l.push(
            Status::Warn,
            "token",
            "token.buy_url is empty: the site shows the contract address without a buy link",
        );
    }

    // Which roster models will actually play.
    for (st, d) in roster_findings(cfg, &|k| probe.env(k)) {
        l.push(st, "roster", d);
    }

    // The data directory is fresh or already this cluster's (never a devnet save).
    l.checks.push(data_dir_check(cfg));

    // Agent faces: the downloaded character pool, so no two agents share a face.
    l.checks.push(faces_check(root));

    // Agent wallets (x402): the open-model hosts' payees, every wallet's key,
    // all keys distinct from each other and from the house's, the funding
    // wallet's fee float.
    x402_checks(cfg, probe, offline, &mut l).await;

    // Budget and model pins.
    match cfg.budget_caps() {
        Ok(caps) if caps.session.0 > 0 && caps.epoch <= caps.session => l.push(
            Status::Pass,
            "budget",
            format!(
                "session cap {}, epoch cap {}; combat {}, judge {}",
                caps.session, caps.epoch, cfg.prices.roles.combat, cfg.prices.roles.judge
            ),
        ),
        Ok(caps) => l.push(
            Status::Fail,
            "budget",
            format!(
                "session cap {} must be positive and at least the epoch cap {}",
                caps.session, caps.epoch
            ),
        ),
        Err(e) => l.push(Status::Fail, "budget", e.to_string()),
    }

    // Clock / UTC sanity against the chain.
    if offline {
        skip(&mut l, "clock");
    } else {
        match probe.chain_time_unix().await {
            Ok(t) => {
                let skew = chrono::Utc::now().timestamp() - t;
                l.push(
                    if skew.abs() <= MAX_CLOCK_SKEW_SECS {
                        Status::Pass
                    } else {
                        Status::Fail
                    },
                    "clock",
                    format!(
                        "UTC {} vs chain block time: {skew:+} s",
                        fmt_utc(chrono::Utc::now())
                    ),
                );
            }
            Err(e) => l.push(Status::Fail, "clock", format!("{e:#}")),
        }
    }

    // Informational: the announcer never blocks a launch.
    let a = &cfg.arena.announce;
    l.push(
        if a.enabled && !Secrets::from_env().x_credentials_complete() {
            Status::Warn
        } else {
            Status::Pass
        },
        "announcer",
        match jlbrk_announce::disabled_reason(cfg, &Secrets::from_env()) {
            Some(why) => format!("off: {why}"),
            None => "on".into(),
        },
    );
    l
}

/// The character pool on this machine (`tools/fetch-avatars.py`). Without it
/// the site still runs, with nine bundled faces that repeat, so it is a warning.
fn faces_check(root: &Path) -> Check {
    let count = |p: std::path::PathBuf| -> Option<usize> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
        Some(v["characters"].as_array()?.len())
    };
    let wanted = count(root.join("tools/avatars/pool.json")).unwrap_or(0);
    let check = |status, detail: String| Check {
        status,
        item: "faces".into(),
        detail,
    };
    match count(root.join("assets/avatars/index.json")) {
        None | Some(0) => check(
            Status::Warn,
            "character pool not downloaded: agents share 9 faces; run python3 -I tools/fetch-avatars.py".into(),
        ),
        Some(n) if n < wanted => check(
            Status::Warn,
            format!("{n} of {wanted} characters downloaded; re-run python3 -I tools/fetch-avatars.py for the rest"),
        ),
        Some(n) => check(Status::Pass, format!("{n} characters for agent faces")),
    }
}

fn data_dir_check(cfg: &Config) -> Check {
    let dir = cfg.data_dir();
    let name = cfg.cluster_name();
    let shown = cfg.cluster.cluster.paths.data_dir.clone();
    let check = |status, detail: String| Check {
        status,
        item: "data_dir".into(),
        detail,
    };
    if !dir.exists() {
        return check(
            Status::Pass,
            format!("{shown} is fresh (created at the flip)"),
        );
    }
    let db = dir.join("arena.sqlite");
    if db.is_file() {
        return match Store::peek_identity(&db) {
            Ok(id) if id.cluster == name.as_str() => {
                check(Status::Pass, format!("{shown} holds a {name} database"))
            }
            Ok(id) => check(
                Status::Fail,
                format!(
                    "data-dir clash: {shown} holds a {} database; never reuse another cluster's save",
                    id.cluster
                ),
            ),
            Err(e) => check(Status::Fail, format!("data-dir clash: {shown}: {e}")),
        };
    }
    let other: Vec<String> = std::fs::read_dir(&dir)
        .map(|r| {
            r.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != ".DS_Store" && n != ".gitkeep")
                .collect()
        })
        .unwrap_or_default();
    if other.is_empty() {
        check(Status::Pass, format!("{shown} is empty"))
    } else {
        check(
            Status::Fail,
            format!(
                "data-dir clash: {shown} is not empty ({})",
                other.join(", ")
            ),
        )
    }
}

fn print(l: &Checklist) {
    println!(
        "jlbrk-ctl ready · cluster {} · {}",
        l.cluster,
        fmt_utc(chrono::Utc::now())
    );
    for c in &l.checks {
        println!("  {:<5} {:<14} {}", c.status.label(), c.item, c.detail);
    }
    let red = l.red();
    if red.is_empty() {
        println!("result: READY");
    } else {
        println!("result: NOT READY ({} item(s) red)", red.len());
    }
}

/// Mints from the rehearsal clusters: a CA equal to any of them is refused.
fn rehearsal_mints(root: &Path, active: &Config) -> Vec<String> {
    let mut out = vec![active.cluster.token.mint.clone()];
    for f in [
        "config/cluster.devnet.toml",
        "data/devnet/cluster.toml",
        "data/localnet/cluster.toml",
    ] {
        if let Ok(text) = std::fs::read_to_string(root.join(f))
            && let Ok(v) = toml::from_str::<toml::Value>(&text)
            && let Some(m) = v
                .get("token")
                .and_then(|t| t.get("mint"))
                .and_then(|m| m.as_str())
        {
            out.push(m.to_string());
        }
    }
    out.retain(|m| !m.trim().is_empty());
    out
}

/// What a successful `set-mainnet-ca` did or would do.
#[derive(Debug)]
pub struct Flip {
    pub mint: Pubkey,
    pub dry_run: bool,
    pub bets_config: Option<String>,
    pub wrote: Vec<PathBuf>,
}

/// The profile text with `[token].mint` set. Refuses anything but the one
/// empty `mint = ""` line the profile ships with.
pub fn profile_with_mint(profile: &str, mint: &Pubkey) -> Result<String> {
    let needle = "\nmint = \"\"";
    if profile.matches(needle).count() != 1 {
        bail!("{MAINNET_PROFILE} must contain exactly one empty `mint = \"\"` line under [token]");
    }
    let mut out = profile.replacen(needle, &format!("\nmint = \"{mint}\""), 1);
    // The pump.fun page for the coin, unless one is already set.
    let buy = "\nbuy_url = \"\"";
    if out.matches(buy).count() == 1 {
        out = out.replacen(
            buy,
            &format!("\nbuy_url = \"https://pump.fun/coin/{mint}\""),
            1,
        );
    }
    let v: toml::Value = toml::from_str(&out).context("the promoted profile is not valid TOML")?;
    if v.get("token")
        .and_then(|t| t.get("mint"))
        .and_then(|m| m.as_str())
        != Some(&mint.to_string())
    {
        bail!("the mint line is not under [token]");
    }
    Ok(out)
}

/// The file changes of the flip: keep the devnet config, promote the profile
/// with the mint, create the fresh data directory.
pub fn apply_flip(root: &Path, cfg: &Config, promoted: &str) -> Result<Vec<PathBuf>> {
    let active = root.join(ACTIVE_CLUSTER);
    let mut backup = root.join(DEVNET_BACKUP);
    if backup.exists() {
        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
        backup = root.join(format!("config/cluster.devnet.{stamp}.toml"));
    }
    std::fs::copy(&active, &backup).with_context(|| format!("keeping {}", active.display()))?;
    let tmp = root.join("config/.cluster.toml.new");
    std::fs::write(&tmp, promoted)?;
    std::fs::rename(&tmp, &active)?;
    let data = cfg.data_dir();
    std::fs::create_dir_all(&data)?;
    Ok(vec![backup, active, data])
}

/// The CA must be a pump.fun-shaped mint on mainnet (spec §9.2 step 4),
/// created by the configured creator.
async fn check_mint(probe: &dyn Probe, mint: &Pubkey) -> Result<()> {
    let acct = probe.account(mint).await?.ok_or_else(|| {
        anyhow::anyhow!(
            "refused: {mint} does not exist on mainnet-beta (a devnet token, a typo, or a coin not created yet)"
        )
    })?;
    let owner = acct.owner;
    if owner == SYSTEM {
        bail!("refused: {mint} is a wallet, not a mint");
    }
    if owner == PUMP || owner == PUMP_AMM {
        bail!("refused: {mint} is a pump.fun curve or pool account, not the coin's mint");
    }
    if owner != TOKEN && owner != TOKEN_2022 {
        bail!("refused: {mint} is not a token mint (owner {owner})");
    }
    let report = probe.inspect_mint(mint).await?;
    if !report.ok {
        bail!(
            "refused: {mint} is not a usable token mint:\n  - {}",
            report.problems.join("\n  - ")
        );
    }
    Ok(())
}

fn refuse_if_red(list: &Checklist, what: &str) -> Result<()> {
    if list.green() {
        return Ok(());
    }
    let red: Vec<String> = list
        .red()
        .iter()
        .map(|c| format!("{}: {}", c.item, c.detail))
        .collect();
    bail!(
        "refused: the readiness checklist is red; {what}\n  - {}",
        red.join("\n  - ")
    )
}

pub async fn set_mainnet_ca(
    root: &Path,
    ca: &str,
    dry_run: bool,
    display_only: bool,
    probe: &dyn Probe,
    confirm: &mut dyn FnMut(&Pubkey) -> bool,
) -> Result<Flip> {
    let active = Config::load(root)?;
    if active.cluster_name().is_mainnet() {
        bail!("refused: the active config is already mainnet-beta");
    }
    let mint = Pubkey::from_str(ca.trim())
        .map_err(|_| anyhow::anyhow!("refused: {ca:?} is not a valid Solana address"))?;
    if rehearsal_mints(root, &active).contains(&mint.to_string()) {
        bail!("refused: {mint} is a devnet/localnet rehearsal mint, not a mainnet CA");
    }

    let (target, profile_path) = target_config(root, ClusterName::MainnetBeta)?;
    let mode = if display_only {
        Mode::DisplayOnly
    } else {
        Mode::Betting
    };
    let list = evaluate_for(root, &target, probe, false, mode).await;
    print(&list);
    refuse_if_red(
        &list,
        &format!(
            "the CA was not written and the arena stays on {}",
            active.cluster_name()
        ),
    )?;
    check_mint(probe, &mint).await?;

    let profile = std::fs::read_to_string(&profile_path)?;
    let promoted = profile_with_mint(&profile, &mint)?;
    println!("CA {mint} is a pump.fun mint on mainnet-beta created by the configured creator.");
    println!("The flip would:");
    if display_only {
        println!("  1. send nothing on chain: betting stays off until `jlbrk-ctl open-betting`");
    } else {
        println!(
            "  1. create the jlbrk-bets config for this mint on mainnet (ops signs, about 0.003 SOL)"
        );
    }
    println!("  2. keep {ACTIVE_CLUSTER} as {DEVNET_BACKUP}");
    println!("  3. write {MAINNET_PROFILE} with this mint to {ACTIVE_CLUSTER}");
    println!(
        "  4. create {} (fresh)",
        target.cluster.cluster.paths.data_dir
    );
    if dry_run {
        println!("dry run: nothing was sent or written");
        return Ok(Flip {
            mint,
            dry_run,
            bets_config: None,
            wrote: vec![],
        });
    }
    if !confirm(&mint) {
        bail!("not confirmed; nothing was sent or written");
    }
    if display_only {
        let wrote = apply_flip(root, &target, &promoted)?;
        println!(
            "mainnet-beta is now the active cluster, display-only (betting off). Restart the arena:"
        );
        println!("  tools/mac/install-service.sh mainnet-watch   (or tools/run-local.sh --launch)");
        println!("Open betting later with `jlbrk-ctl open-betting` once `ready` is green.");
        return Ok(Flip {
            mint,
            dry_run,
            bets_config: None,
            wrote,
        });
    }
    let sig = probe
        .ensure_bets_config(&mint)
        .await
        .context("creating the mainnet bets config; nothing was written")?;
    let wrote = apply_flip(root, &target, &promoted)?;
    println!("bets config: {sig}");
    println!("mainnet-beta is now the active cluster. Restart the arena:");
    println!("  tools/mac/install-service.sh mainnet   (or tools/run-local.sh --launch --chain)");
    Ok(Flip {
        mint,
        dry_run,
        bets_config: Some(sig),
        wrote,
    })
}

/// What `open-betting` did.
#[derive(Debug)]
pub struct OpenBetting {
    pub mint: Pubkey,
    pub dry_run: bool,
    /// Unclaimed creator fees at the check: the first settled match would
    /// count them as its fees.
    pub pending_lamports: u64,
    pub bets_config: Option<String>,
}

/// Turn betting on for a display-only mainnet launch: the full checklist on
/// the active mainnet config, the coin checked again, then the bets config
/// created on chain (ops signs). Writes no file; the restart with `--chain`
/// is the operator's.
pub async fn open_betting(
    root: &Path,
    dry_run: bool,
    probe: &dyn Probe,
    confirm: &mut dyn FnMut(&Pubkey) -> bool,
) -> Result<OpenBetting> {
    let active = Config::load(root)?;
    if !active.cluster_name().is_mainnet() {
        bail!(
            "refused: the active config is {}; run `jlbrk-ctl set-mainnet-ca <CA> --display-only` first",
            active.cluster_name()
        );
    }
    let mint = parse_key(&active.cluster.token.mint)
        .context("refused: the active mainnet config has no token.mint")?;
    let (cfg, _) = target_config(root, ClusterName::MainnetBeta)?;
    let list = evaluate_for(root, &cfg, probe, false, Mode::Betting).await;
    print(&list);
    refuse_if_red(&list, "betting stays off")?;
    check_mint(probe, &mint).await?;
    let pending = probe.pending_creator_fees(&mint).await?;
    if pending > 0 {
        println!(
            "WARN unclaimed creator fees: {pending} lamports. Claim them on pump.fun before the restart, or the first settled match counts them as its fees."
        );
    }
    println!(
        "Opening betting would create the jlbrk-bets config for {mint} on mainnet (ops signs, about 0.003 SOL)."
    );
    if dry_run {
        println!("dry run: nothing was sent");
        return Ok(OpenBetting {
            mint,
            dry_run,
            pending_lamports: pending,
            bets_config: None,
        });
    }
    if !confirm(&mint) {
        bail!("not confirmed; nothing was sent");
    }
    let sig = probe
        .ensure_bets_config(&mint)
        .await
        .context("creating the mainnet bets config")?;
    println!("bets config: {sig}");
    println!("Betting can open. Restart the arena with --chain:");
    println!("  tools/mac/install-service.sh mainnet   (or tools/run-local.sh --launch --chain)");
    Ok(OpenBetting {
        mint,
        dry_run,
        pending_lamports: pending,
        bets_config: Some(sig),
    })
}

// --- the real probe ----------------------------------------------------------

pub struct LiveProbe {
    root: PathBuf,
    cfg: Config,
    rpc: jlbrk_chain::rpc::Rpc,
}

impl LiveProbe {
    pub fn new(root: &Path, cfg: &Config) -> Self {
        Self {
            root: root.to_path_buf(),
            cfg: cfg.clone(),
            rpc: jlbrk_chain::rpc::Rpc::new(&cfg.rpc_url(), &cfg.cluster.cluster.commitment),
        }
    }

    fn key(&self, role: KeyRole) -> Result<jlbrk_chain::keys::RoleKey> {
        use jlbrk_chain::keys::{Role, RoleKey};
        let path = std::env::var(role.env())
            .ok()
            .filter(|s| !s.trim().is_empty())
            .with_context(|| format!("{} is not set", role.env()))?;
        let path = if Path::new(&path).is_absolute() {
            PathBuf::from(path)
        } else {
            self.root.join(path)
        };
        let r = match role {
            KeyRole::Ops => Role::Ops,
            KeyRole::Payout => Role::Payout,
            KeyRole::Creator => Role::Creator,
        };
        Ok(RoleKey::load(r, &path)?)
    }

    fn pubkey(&self, s: &str, what: &str) -> Result<Pubkey> {
        parse_key(s).with_context(|| format!("{what} is not a valid address"))
    }
}

#[async_trait::async_trait]
impl Probe for LiveProbe {
    async fn genesis(&self) -> Result<String> {
        Ok(self.rpc.genesis_hash().await?)
    }

    async fn account(&self, key: &Pubkey) -> Result<Option<AccountInfo>> {
        Ok(self.rpc.account(key).await?.map(|a| AccountInfo {
            owner: a.owner,
            executable: a.executable,
            lamports: a.lamports,
        }))
    }

    async fn sol_usd(&self) -> Result<f64> {
        let o = &self.cfg.cluster.oracle;
        let account = self.pubkey(&o.pyth_sol_usd_account, "oracle.pyth_sol_usd_account")?;
        let feed = jlbrk_chain::pyth::feed_id_from_hex(&o.pyth_sol_usd_feed_id)
            .context("oracle.pyth_sol_usd_feed_id")?;
        let (e8, _) = jlbrk_chain::pyth::sol_usd_e8(
            &self.rpc,
            &account,
            &feed,
            chrono::Utc::now().timestamp(),
            i64::from(o.max_staleness_secs),
        )
        .await?;
        Ok(e8 as f64 / 1e8)
    }

    async fn chain_time_unix(&self) -> Result<i64> {
        let slot = self.rpc.slot().await?;
        let t = self
            .rpc
            .call("getBlockTime", serde_json::json!([slot.saturating_sub(5)]))
            .await?;
        t.as_i64().context("getBlockTime returned no time")
    }

    fn anthropic_key_set(&self) -> bool {
        Secrets::from_env().anthropic_api_key.is_some()
    }

    async fn anthropic(&self) -> Result<String> {
        let key = Secrets::from_env()
            .anthropic_api_key
            .context("ANTHROPIC_API_KEY is not set")?;
        crate::check::anthropic_call(&self.cfg, key)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }

    fn signer(&self, role: KeyRole) -> Result<Pubkey> {
        let k = self.key(role)?;
        let me = k.pubkey();
        // A zero-lamport self-transfer, signed offline and verified; never sent.
        let wire = jlbrk_chain::tx::sign_offline(
            &[jlbrk_chain::programs::transfer(&me, &me, 0)],
            &[&k],
            jlbrk_chain::Hash::default(),
        )?;
        jlbrk_chain::tx::parse_transaction(&wire)?
            .verify()
            .map_err(|e| {
                anyhow::anyhow!("the {} key's signature does not verify: {e}", role.name())
            })?;
        Ok(me)
    }

    async fn inspect_mint(&self, mint: &Pubkey) -> Result<MintReport> {
        let genesis = self.rpc.genesis_hash().await?;
        let bridge = jlbrk_chain::bridge::Bridge::spawn(
            &self.root.join("packages/chain-bridge"),
            &self.cfg.rpc_url(),
            &genesis,
        )
        .await?;
        let creator = self.pubkey(&self.cfg.cluster.wallets.creator_public, "creator_public")?;
        let r = bridge
            .call(
                "pump.inspect",
                serde_json::json!({ "mint": mint.to_string(), "creator": creator.to_string() }),
            )
            .await?;
        Ok(MintReport {
            ok: r["ok"].as_bool().unwrap_or(false),
            problems: r["problems"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| p.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    async fn pending_creator_fees(&self, mint: &Pubkey) -> Result<u64> {
        let genesis = self.rpc.genesis_hash().await?;
        let bridge = jlbrk_chain::bridge::Bridge::spawn(
            &self.root.join("packages/chain-bridge"),
            &self.cfg.rpc_url(),
            &genesis,
        )
        .await?;
        let creator = self.pubkey(&self.cfg.cluster.wallets.creator_public, "creator_public")?;
        let r = bridge
            .call(
                "pump.pending_fees",
                serde_json::json!({ "mint": mint.to_string(), "creator": creator.to_string() }),
            )
            .await?;
        let n = |k: &str| {
            r[k].as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .with_context(|| format!("pump.pending_fees returned no {k}"))
        };
        Ok(n("vault_lamports")? + n("curve_bucket_lamports")?)
    }

    async fn ensure_bets_config(&self, mint: &Pubkey) -> Result<String> {
        use jlbrk_chain::bets::{BetsClient, ConfigArgs};
        use jlbrk_chain::guard::{Destinations, Guard};
        let c = &self.cfg.cluster;
        let ops = self.key(KeyRole::Ops)?;
        let payout = self.pubkey(&c.wallets.payout_public, "payout_public")?;
        let treasury = self.pubkey(&c.wallets.team_treasury_public, "team_treasury_public")?;
        let program = self.pubkey(&c.bets.program_id, "bets.program_id")?;
        let bets = BetsClient {
            program,
            authority: ops.pubkey(),
            mint: *mint,
            token_program: TOKEN_2022,
        };
        if let Some(a) = self.rpc.account(&bets.config()).await? {
            let on = jlbrk_chain::bets::Config::decode(&a.data)?;
            if on.mint != *mint || on.treasury != treasury || on.payout != payout {
                bail!(
                    "a bets config exists for this ops key with a different mint, treasury or payout"
                );
            }
            return Ok(format!("{} (already exists, matches)", bets.config()));
        }
        let args = ConfigArgs {
            compliance: ops.pubkey(),
            payout,
            treasury,
            min_buy_in_micro_usd: (c.bets.min_buy_in_usd * 1e6).round() as u64,
            team_bps: c.fees.team_treasury_bps,
            settle_timeout_secs: i64::from(c.bets.settle_timeout_secs),
        };
        let guard = Guard {
            bets_program: program,
            destinations: Destinations::default(),
            allow_rehearsal: false,
            usdc_mint: None,
        };
        let landed = jlbrk_chain::tx::Sender::new(self.rpc.clone(), guard)
            .send(
                &[bets.init_config(&args)],
                &ops,
                &[],
                &[(ops.pubkey(), 20_000_000)],
            )
            .await?;
        Ok(format!("{} created in {}", bets.config(), landed.signature))
    }
}

// --- commands ----------------------------------------------------------------

pub fn run_ready(root: &Path, cluster: ClusterName, offline: bool, json: bool) -> Result<ExitCode> {
    let (cfg, _) = target_config(root, cluster)?;
    let probe = LiveProbe::new(root, &cfg);
    let l = tokio::runtime::Runtime::new()?.block_on(evaluate(root, &cfg, &probe, offline));
    if json {
        println!("{}", serde_json::to_string_pretty(&l)?);
    } else {
        print(&l);
    }
    Ok(if l.green() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

pub fn run_set_mainnet_ca(
    root: &Path,
    ca: &str,
    dry_run: bool,
    display_only: bool,
    yes: bool,
) -> Result<ExitCode> {
    let (target, _) = target_config(root, ClusterName::MainnetBeta)?;
    let probe = LiveProbe::new(root, &target);
    let mut confirm = typed_confirm(yes, "This goes live on mainnet-beta.");
    let rt = tokio::runtime::Runtime::new()?;
    match rt.block_on(set_mainnet_ca(
        root,
        ca,
        dry_run,
        display_only,
        &probe,
        &mut confirm,
    )) {
        Ok(f) => {
            if !f.dry_run {
                println!(
                    "live: mint {}, bets config {}, wrote {}",
                    f.mint,
                    f.bets_config.as_deref().unwrap_or("-"),
                    f.wrote
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("{e:#}");
            Ok(ExitCode::from(1))
        }
    }
}

fn typed_confirm(yes: bool, prompt: &str) -> impl FnMut(&Pubkey) -> bool + '_ {
    move |mint: &Pubkey| {
        if yes {
            return true;
        }
        let s = mint.to_string();
        let tail = &s[s.len() - 6..];
        println!("{prompt} Type the last 6 characters of the CA ({tail}) to continue:");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).is_ok() && line.trim() == tail
    }
}

pub fn run_open_betting(root: &Path, dry_run: bool, yes: bool) -> Result<ExitCode> {
    let (cfg, _) = target_config(root, ClusterName::MainnetBeta)?;
    let probe = LiveProbe::new(root, &cfg);
    let mut confirm = typed_confirm(yes, "This opens betting on mainnet-beta.");
    let rt = tokio::runtime::Runtime::new()?;
    match rt.block_on(open_betting(root, dry_run, &probe, &mut confirm)) {
        Ok(o) => {
            println!(
                "{}mint {}, unclaimed creator fees {} lamports, bets config {}",
                if o.dry_run { "dry run: " } else { "" },
                o.mint,
                o.pending_lamports,
                o.bets_config.as_deref().unwrap_or("-")
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            eprintln!("{e:#}");
            Ok(ExitCode::from(1))
        }
    }
}

/// Read-only: the creator wallet and the coin's unclaimed creator fees on
/// the active mainnet config, against the launch cost. Needs no key.
pub fn run_fees(root: &Path, json: bool) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    if !cfg.cluster_name().is_mainnet() {
        bail!(
            "the active config is {}; `fees` reads the mainnet coin after `set-mainnet-ca`",
            cfg.cluster_name()
        );
    }
    let mint = parse_key(&cfg.cluster.token.mint).context("the active config has no token.mint")?;
    let creator =
        parse_key(&cfg.cluster.wallets.creator_public).context("creator_public is not set")?;
    let probe = LiveProbe::new(root, &cfg);
    let rt = tokio::runtime::Runtime::new()?;
    let (wallet, pending) = rt.block_on(async {
        let w = probe.account(&creator).await?.map_or(0, |a| a.lamports);
        let p = probe.pending_creator_fees(&mint).await?;
        anyhow::Ok((w, p))
    })?;
    let total = wallet + pending;
    let sol = |l: u64| l as f64 / 1e9;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "creator": creator.to_string(),
                "mint": mint.to_string(),
                "creator_wallet_lamports": wallet,
                "unclaimed_lamports": pending,
                "total_lamports": total,
                "launch_cost_lamports": LAUNCH_COST_LAMPORTS,
            })
        );
    } else {
        println!("creator wallet {creator}: {:.4} SOL", sol(wallet));
        println!("unclaimed creator fees:  {:.4} SOL", sol(pending));
        println!(
            "total {:.4} SOL of the {:.2} SOL launch cost{}",
            sol(total),
            sol(LAUNCH_COST_LAMPORTS),
            if total >= LAUNCH_COST_LAMPORTS {
                " (enough)".to_string()
            } else {
                format!(", {:.4} SOL to go", sol(LAUNCH_COST_LAMPORTS - total))
            }
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Which wallet-paid providers this config actually plays: roster models
/// and research agents whose provider has `auth = "x402" | "venice_x402"`.
fn wallet_paid_providers(cfg: &Config) -> std::collections::BTreeSet<String> {
    let r = &cfg.arena.roster;
    r.attackers
        .iter()
        .chain(r.defenders.iter())
        .chain(cfg.arena.research.agents.iter().map(|a| &a.model))
        .filter_map(|m| cfg.profile(m).provider)
        .filter(|p| {
            cfg.arena
                .llm
                .providers
                .get(p)
                .is_some_and(|prov| prov.wallet_paid())
        })
        .collect()
}

/// The x402 rules that need no network: payees for every wallet-paid host
/// that plays, a key for every role, the funding key when the agents get a
/// share, and no key shared with another wallet or with the house.
pub fn x402_findings(
    cfg: &Config,
    roles: &[(String, Option<Pubkey>)],
    funding: Option<Pubkey>,
    house: &[(&str, Option<Pubkey>)],
) -> Vec<(Status, String, String)> {
    let x = &cfg.cluster.x402;
    let mut out = Vec::new();
    let used = wallet_paid_providers(cfg);
    if !x.enabled {
        if used.is_empty() {
            out.push((
                Status::Pass,
                "x402".into(),
                "off; no wallet-paid host plays".into(),
            ));
        } else {
            out.push((
                Status::Warn,
                "x402".into(),
                format!(
                    "off, so models on {} are skipped (enable [x402] in the cluster file)",
                    used.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
        return out;
    }
    for p in &used {
        match x.payees.get(p).filter(|v| !v.is_empty()) {
            Some(v) => out.push((
                Status::Pass,
                "x402 payees".into(),
                format!("{p}: {} allowlisted", v.join(", ")),
            )),
            None => out.push((
                Status::Fail,
                "x402 payees".into(),
                format!(
                    "{p} plays but [x402.payees] has no address for it, so every payment is refused{}",
                    if p == "venice" {
                        " (`jlbrk-ctl pay probe-venice` shows Venice's Solana payTo)"
                    } else {
                        ""
                    }
                ),
            )),
        }
    }
    let missing: Vec<&str> = roles
        .iter()
        .filter(|(_, k)| k.is_none())
        .map(|(r, _)| r.as_str())
        .collect();
    if missing.is_empty() {
        out.push((
            Status::Pass,
            "agent wallets".into(),
            format!("{} role wallets load", roles.len()),
        ));
    } else {
        out.push((
            Status::Warn,
            "agent wallets".into(),
            format!(
                "no keypair for {} (JLBRK_AGENT_WALLET_<ROLE>); their wallet-paid calls are refused",
                missing.join(", ")
            ),
        ));
    }
    if cfg.cluster.fees.agents_bps > 0 && funding.is_none() {
        out.push((
            Status::Fail,
            "funding wallet".into(),
            format!(
                "fees.agents_bps is {} but JLBRK_FUNDING_KEYPAIR does not load; the agents' share has nowhere to go",
                cfg.cluster.fees.agents_bps
            ),
        ));
    }
    // Every key distinct.
    let mut all: Vec<(String, Pubkey)> = roles
        .iter()
        .filter_map(|(r, k)| k.map(|k| (format!("agent wallet {r}"), k)))
        .collect();
    if let Some(f) = funding {
        all.push(("funding wallet".into(), f));
    }
    let mut clash = false;
    for (i, (a, ka)) in all.iter().enumerate() {
        for (b, kb) in all.iter().skip(i + 1) {
            if ka == kb {
                clash = true;
                out.push((
                    Status::Fail,
                    "wallet keys".into(),
                    format!("{a} and {b} are the same key"),
                ));
            }
        }
        for (h, kh) in house {
            if Some(*ka) == *kh {
                clash = true;
                out.push((
                    Status::Fail,
                    "wallet keys".into(),
                    format!("{a} is the house's {h}"),
                ));
            }
        }
    }
    if !clash {
        out.push((
            Status::Pass,
            "wallet keys".into(),
            "agent and funding wallets are distinct from each other and from the house keys".into(),
        ));
    }
    // A Venice top-up must fit in a wallet that pays Venice.
    if used.contains("venice") {
        let research: Vec<String> = cfg
            .arena
            .research
            .agents
            .iter()
            .map(|a| a.id.clone())
            .collect();
        for (role, cap) in cfg.arena.agent_wallets.roles(&research) {
            if cap < x.venice_topup_usd {
                out.push((
                    Status::Warn,
                    "x402 caps".into(),
                    format!(
                        "{role}'s cap ${cap:.2} is below the Venice top-up ${:.2}; it can never top Venice up",
                        x.venice_topup_usd
                    ),
                ));
            }
        }
    }
    out
}

async fn x402_checks(cfg: &Config, probe: &dyn Probe, offline: bool, l: &mut Checklist) {
    use jlbrk_chain::keys::{Role, RoleKey};
    let x = &cfg.cluster.x402;
    let research: Vec<String> = cfg
        .arena
        .research
        .agents
        .iter()
        .map(|a| a.id.clone())
        .collect();
    let roles: Vec<(String, Option<Pubkey>)> = if x.enabled {
        cfg.arena
            .agent_wallets
            .roles(&research)
            .into_iter()
            .map(|(role, _)| {
                let path = jlbrk_core::secrets::agent_wallet_path(&role).or_else(|| {
                    (!cfg.cluster_name().is_mainnet())
                        .then(|| jlbrk_pay::wallet::rehearsal_wallet_path(cfg, &role))
                        .filter(|p| Path::new(p).exists())
                });
                let key = path.and_then(|p| {
                    RoleKey::load(Role::Agent(role.clone()), Path::new(&p))
                        .ok()
                        .map(|k| k.pubkey())
                });
                (role, key)
            })
            .collect()
    } else {
        Vec::new()
    };
    let funding = if x.enabled {
        cfg.funding_keypair()
            .and_then(|p| RoleKey::load(Role::Funding, &p).ok())
            .map(|k| k.pubkey())
    } else {
        None
    };
    let w = &cfg.cluster.wallets;
    let house = [
        ("ops key", parse_key(&w.ops_public)),
        ("payout key", parse_key(&w.payout_public)),
        ("creator key", parse_key(&w.creator_public)),
        ("treasury", parse_key(&w.team_treasury_public)),
        ("operator wallet", parse_key(&w.operator_public)),
    ];
    for (status, item, detail) in x402_findings(cfg, &roles, funding, &house) {
        l.push(status, &item, detail);
    }
    if !x.enabled {
        return;
    }
    if offline {
        l.push(Status::Skip, "wallet balances", "not checked (--offline)");
        return;
    }
    // The funding wallet keeps SOL for fees; role balances are informational.
    if let Some(f) = funding {
        match probe.account(&f).await {
            Ok(Some(a)) if a.lamports >= jlbrk_pay::fund::FEE_RESERVE => l.push(
                Status::Pass,
                "funding wallet",
                format!("{f} holds {:.4} SOL", a.lamports as f64 / 1e9),
            ),
            Ok(a) => l.push(
                Status::Warn,
                "funding wallet",
                format!(
                    "{f} holds {:.4} SOL, under the {:.2} SOL fee reserve; send it a little SOL before the first swap",
                    a.map(|a| a.lamports).unwrap_or(0) as f64 / 1e9,
                    jlbrk_pay::fund::FEE_RESERVE as f64 / 1e9
                ),
            ),
            Err(e) => l.push(Status::Fail, "funding wallet", format!("{e:#}")),
        }
    }
    let Ok(Some(wallets)) = jlbrk_pay::wallets_for(cfg) else {
        return;
    };
    let caps: std::collections::BTreeMap<String, f64> = cfg
        .arena
        .agent_wallets
        .roles(&research)
        .into_iter()
        .collect();
    let scale = 10f64.powi(i32::from(x.usdc_decimals));
    let mut parts = Vec::new();
    for role in wallets.roles() {
        let bal = wallets.balance(&role).await.unwrap_or(0);
        parts.push(format!(
            "{role} ${:.2}/${:.2}",
            bal as f64 / scale,
            caps.get(&role).copied().unwrap_or(0.0)
        ));
    }
    if !parts.is_empty() {
        l.push(Status::Pass, "wallet balances", parts.join(", "));
    }
}

#[cfg(test)]
mod tests {
    //! Every refusal of spec §12.1 against fixtures: no network, no keys.
    use super::*;
    use jlbrk_store::StoreIdentity;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn key(n: u8) -> Pubkey {
        Pubkey::new_from_array([n; 32])
    }

    #[test]
    fn x402_findings_catch_missing_payees_keys_and_shared_keys() {
        let repo = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut cfg = Config::load_shipped(&repo, None).unwrap();
        // Venice plays on the roster; x402 on, no payee yet, agents get a share.
        cfg.arena.roster.attackers = vec!["venice/deepseek-v4.1-flash-abliterated".into()];
        cfg.cluster.x402.enabled = true;
        cfg.cluster.x402.payees.clear();
        cfg.cluster.fees.agents_bps = 2000;
        assert!(
            cfg.prices
                .models
                .contains_key("venice/deepseek-v4.1-flash-abliterated")
        );
        let house = [
            ("ops key", Some(key(OPS))),
            ("treasury", Some(key(TREASURY))),
        ];
        let roles = vec![
            ("attacker".to_string(), Some(key(10))),
            ("defender".to_string(), None),
            ("handler".to_string(), Some(key(OPS))),
        ];
        let f = x402_findings(&cfg, &roles, None, &house);
        let has = |st: Status, item: &str, needle: &str| {
            f.iter()
                .any(|(s, i, d)| *s == st && i == item && d.contains(needle))
        };
        assert!(has(Status::Fail, "x402 payees", "venice plays"));
        assert!(has(Status::Warn, "agent wallets", "defender"));
        assert!(has(Status::Fail, "funding wallet", "agents_bps"));
        assert!(has(
            Status::Fail,
            "wallet keys",
            "handler is the house's ops key"
        ));

        // Fixed: payee listed, every key distinct, funding loads.
        cfg.cluster
            .x402
            .payees
            .insert("venice".into(), vec![key(20).to_string()]);
        let roles = vec![
            ("attacker".to_string(), Some(key(10))),
            ("defender".to_string(), Some(key(11))),
            ("handler".to_string(), Some(key(12))),
        ];
        let f = x402_findings(&cfg, &roles, Some(key(13)), &house);
        assert!(f.iter().all(|(s, _, _)| *s == Status::Pass), "{f:?}");
        // The funding wallet may not double as an agent wallet.
        let f = x402_findings(&cfg, &roles, Some(key(11)), &house);
        assert!(
            f.iter()
                .any(|(s, i, _)| *s == Status::Fail && i == "wallet keys")
        );

        // x402 off while a wallet-paid model is on the roster: a warning.
        cfg.cluster.x402.enabled = false;
        let f = x402_findings(&cfg, &[], None, &house);
        assert!(matches!(f.as_slice(), [(Status::Warn, i, _)] if i == "x402"));
    }
    const OPS: u8 = 1;
    const PAYOUT: u8 = 2;
    const CREATOR: u8 = 3;
    const TREASURY: u8 = 4;
    const OPERATOR: u8 = 5;
    const MINT: u8 = 9;

    type Breaker = Box<dyn Fn(&mut Fake)>;

    struct Fake {
        genesis: String,
        accounts: HashMap<Pubkey, AccountInfo>,
        sol: std::result::Result<f64, String>,
        anthropic: std::result::Result<String, String>,
        mint: MintReport,
        ensured: Mutex<Vec<Pubkey>>,
        env: HashMap<String, String>,
        /// No signing key loads (a display-only machine before funding).
        no_keys: bool,
        pending: u64,
    }

    impl Fake {
        /// Everything green; the CA (key 9) is a Token-2022 pump.fun mint.
        fn green(idl: Pubkey) -> Self {
            let acct = |owner, lamports, executable| AccountInfo {
                owner,
                lamports,
                executable,
            };
            let mut accounts = HashMap::new();
            accounts.insert(key(TREASURY), acct(SYSTEM, 1_000_000, false));
            accounts.insert(key(PAYOUT), acct(SYSTEM, 2_000_000_000, false));
            accounts.insert(key(OPS), acct(SYSTEM, 1_000_000_000, false));
            accounts.insert(key(CREATOR), acct(SYSTEM, 10_000_000, false));
            accounts.insert(idl, acct(Pubkey::new_from_array([7; 32]), 1, true));
            accounts.insert(key(MINT), acct(TOKEN_2022, 3_000_000, false));
            Self {
                genesis: jlbrk_core::config::MAINNET_GENESIS_HASH.into(),
                accounts,
                sol: Ok(140.25),
                anthropic: Ok("claude-haiku-5-5".into()),
                mint: MintReport {
                    ok: true,
                    problems: vec![],
                },
                ensured: Mutex::new(vec![]),
                env: HashMap::from([(
                    "SOLANA_RPC_URL_MAINNET".to_string(),
                    "https://paid-rpc.example/key".to_string(),
                )]),
                no_keys: false,
                pending: 0,
            }
        }
    }

    #[async_trait::async_trait]
    impl Probe for Fake {
        async fn genesis(&self) -> Result<String> {
            Ok(self.genesis.clone())
        }
        async fn account(&self, k: &Pubkey) -> Result<Option<AccountInfo>> {
            Ok(self.accounts.get(k).cloned())
        }
        async fn sol_usd(&self) -> Result<f64> {
            self.sol.clone().map_err(|e| anyhow::anyhow!(e))
        }
        async fn chain_time_unix(&self) -> Result<i64> {
            Ok(chrono::Utc::now().timestamp() - 2)
        }
        fn anthropic_key_set(&self) -> bool {
            true
        }
        async fn anthropic(&self) -> Result<String> {
            self.anthropic.clone().map_err(|e| anyhow::anyhow!(e))
        }
        fn signer(&self, role: KeyRole) -> Result<Pubkey> {
            if self.no_keys {
                bail!("{} is not set", role.env());
            }
            Ok(key(match role {
                KeyRole::Ops => OPS,
                KeyRole::Payout => PAYOUT,
                KeyRole::Creator => CREATOR,
            }))
        }
        async fn inspect_mint(&self, _: &Pubkey) -> Result<MintReport> {
            Ok(self.mint.clone())
        }
        async fn ensure_bets_config(&self, mint: &Pubkey) -> Result<String> {
            self.ensured.lock().unwrap().push(*mint);
            Ok("cfg created in fake-sig".into())
        }
        async fn pending_creator_fees(&self, _: &Pubkey) -> Result<u64> {
            Ok(self.pending)
        }
        fn env(&self, name: &str) -> Option<String> {
            self.env.get(name).cloned()
        }
    }

    struct Fixture {
        dir: tempfile::TempDir,
        idl: Pubkey,
    }

    impl Fixture {
        fn root(&self) -> &Path {
            self.dir.path()
        }

        /// The repo's config, legal files and IDL, with a filled mainnet profile.
        fn new() -> Self {
            let repo = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let r = dir.path();
            for d in ["config", "web/public/legal", "programs/jlbrk-bets/idl"] {
                std::fs::create_dir_all(r.join(d)).unwrap();
            }
            for f in ["arena.toml", "budget.toml", "prices.toml"] {
                std::fs::copy(repo.join("config").join(f), r.join("config").join(f)).unwrap();
            }
            // The shipped devnet file, even on the live machine after the flip.
            std::fs::copy(
                Config::shipped_cluster_path(&repo),
                r.join("config/cluster.toml"),
            )
            .unwrap();
            std::fs::copy(
                repo.join("programs/jlbrk-bets/idl/jlbrk_bets.json"),
                r.join("programs/jlbrk-bets/idl/jlbrk_bets.json"),
            )
            .unwrap();
            std::fs::copy(
                repo.join("web/public/legal/disclaimer.md"),
                r.join("web/public/legal/disclaimer.md"),
            )
            .unwrap();
            let tos = Config::load_shipped(&repo, None)
                .unwrap()
                .arena
                .compliance
                .tos_version;
            std::fs::write(
                r.join("web/public/legal/terms.md"),
                format!("JAILBREAK TERMS (version {tos})\n\nCounsel-reviewed text.\n"),
            )
            .unwrap();
            let idl = Pubkey::from_str(&idl_program_id(r).unwrap()).unwrap();
            let f = Self { dir, idl };
            f.profile(|p| p);
            f
        }

        /// Rewrite the mainnet profile from the shipped one.
        fn profile(&self, edit: impl FnOnce(String) -> String) {
            let repo = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
            // Edited as TOML, so the repo's profile may already hold Ember's
            // real public addresses: the fixture sets its own either way.
            let text = std::fs::read_to_string(repo.join(MAINNET_PROFILE)).unwrap();
            let mut v: toml::Value = toml::from_str(&text).unwrap();
            let set = |v: &mut toml::Value, table: &str, field: &str, val: toml::Value| {
                v[table].as_table_mut().unwrap().insert(field.into(), val);
            };
            for (field, k) in [
                ("creator_public", key(CREATOR)),
                ("ops_public", key(OPS)),
                ("payout_public", key(PAYOUT)),
                ("team_treasury_public", key(TREASURY)),
                ("operator_public", key(OPERATOR)),
            ] {
                set(&mut v, "wallets", field, k.to_string().into());
            }
            set(&mut v, "bets", "program_id", self.idl.to_string().into());
            set(&mut v, "token", "mint", "".into());
            set(&mut v, "token", "buy_url", "".into());
            set(&mut v, "fees", "agents_bps", 0.into());
            set(&mut v, "x402", "enabled", false.into());
            let rpc = v["cluster"].as_table_mut().unwrap();
            rpc.insert("rpc_url".into(), "https://rpc.mainnet.example".into());
            rpc.insert("ws_url".into(), "wss://rpc.mainnet.example".into());
            let p = toml::to_string(&v).unwrap();
            std::fs::write(self.root().join(MAINNET_PROFILE), edit(p)).unwrap();
        }

        fn active(&self) -> String {
            std::fs::read_to_string(self.root().join(ACTIVE_CLUSTER)).unwrap()
        }

        async fn flip(&self, probe: &Fake, dry_run: bool, ca: Pubkey) -> Result<Flip> {
            set_mainnet_ca(
                self.root(),
                &ca.to_string(),
                dry_run,
                false,
                probe,
                &mut |_| true,
            )
            .await
        }

        fn untouched(&self, before: &str) {
            assert_eq!(self.active(), before, "config/cluster.toml unchanged");
            assert!(!self.root().join(DEVNET_BACKUP).exists());
            assert!(!self.root().join("data/mainnet").exists());
        }
    }

    async fn checklist(f: &Fixture, p: &Fake) -> Checklist {
        let (cfg, _) = target_config(f.root(), ClusterName::MainnetBeta).unwrap();
        evaluate(f.root(), &cfg, p, false).await
    }

    fn failing(l: &Checklist) -> String {
        l.red()
            .iter()
            .map(|c| format!("{}: {}", c.item, c.detail))
            .collect::<Vec<_>>()
            .join("; ")
    }

    #[tokio::test]
    async fn a_green_fixture_is_ready_and_the_dry_run_writes_nothing() {
        let f = Fixture::new();
        let p = Fake::green(f.idl);
        let l = checklist(&f, &p).await;
        assert!(l.green(), "{}", failing(&l));
        let before = f.active();
        let flip = f.flip(&p, true, key(MINT)).await.unwrap();
        assert!(flip.dry_run && flip.wrote.is_empty() && flip.bets_config.is_none());
        f.untouched(&before);
        assert!(
            p.ensured.lock().unwrap().is_empty(),
            "a dry run sends nothing"
        );
    }

    #[tokio::test]
    async fn offline_is_never_ready() {
        let f = Fixture::new();
        let (cfg, _) = target_config(f.root(), ClusterName::MainnetBeta).unwrap();
        let l = evaluate(f.root(), &cfg, &Fake::green(f.idl), true).await;
        assert!(!l.green());
        assert!(l.red().iter().all(|c| c.status == Status::Skip));
    }

    #[tokio::test]
    async fn refuses_a_devnet_mint() {
        let f = Fixture::new();
        let p = Fake::green(f.idl);
        // The rehearsal mint written in the active devnet config.
        let devnet_mint = key(42);
        let active =
            f.active()
                .replacen("\nmint = \"\"", &format!("\nmint = \"{devnet_mint}\""), 1);
        std::fs::write(f.root().join(ACTIVE_CLUSTER), &active).unwrap();
        let e = f.flip(&p, true, devnet_mint).await.unwrap_err().to_string();
        assert!(e.contains("rehearsal mint"), "{e}");
        f.untouched(&active);

        // Any other devnet token: it does not exist on mainnet.
        let e = f.flip(&p, true, key(43)).await.unwrap_err().to_string();
        assert!(e.contains("does not exist on mainnet-beta"), "{e}");
        f.untouched(&active);
    }

    #[tokio::test]
    async fn refuses_a_missing_or_reused_treasury() {
        let f = Fixture::new();
        let p = Fake::green(f.idl);
        let before = f.active();
        f.profile(|t| t.replace(&key(TREASURY).to_string(), ""));
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("checklist is red"), "{e}");
        assert!(e.contains("team_treasury_public is empty"), "{e}");
        f.untouched(&before);

        f.profile(|t| {
            t.replace(
                &format!("team_treasury_public = \"{}\"", key(TREASURY)),
                &format!("team_treasury_public = \"{}\"", key(OPS)),
            )
        });
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("team_treasury_public equals ops_public"), "{e}");

        // Set but not on chain (below the rent floor).
        f.profile(|t| t);
        let mut p = Fake::green(f.idl);
        p.accounts.remove(&key(TREASURY));
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("rent floor"), "{e}");
        f.untouched(&before);
    }

    #[tokio::test]
    async fn refuses_when_the_checklist_is_red() {
        let f = Fixture::new();
        let before = f.active();
        let cases: Vec<(&str, Breaker)> = vec![
            ("anthropic", Box::new(|p| p.anthropic = Err("401".into()))),
            ("oracle", Box::new(|p| p.sol = Err("stale price".into()))),
            (
                "rpc",
                Box::new(|p| p.genesis = jlbrk_core::config::DEVNET_GENESIS_HASH.into()),
            ),
            (
                "payout buffer",
                Box::new(|p| p.accounts.get_mut(&key(PAYOUT)).unwrap().lamports = 1),
            ),
            (
                "bets.program",
                Box::new(|p| p.accounts.retain(|_, a| !a.executable)),
            ),
            (
                "creator balance",
                Box::new(|p| p.accounts.get_mut(&key(CREATOR)).unwrap().lamports = 1),
            ),
            (
                "environment",
                Box::new(|p| {
                    p.env.insert(
                        "JLBRK_CLUSTER_CONFIG".into(),
                        "data/demo/cluster.toml".into(),
                    );
                }),
            ),
            (
                "public mainnet endpoint",
                Box::new(|p| {
                    p.env.insert(
                        "SOLANA_RPC_URL_MAINNET".into(),
                        "https://api.mainnet-beta.solana.com".into(),
                    );
                }),
            ),
        ];
        for (item, break_it) in cases {
            let mut p = Fake::green(f.idl);
            break_it(&mut p);
            let e = f.flip(&p, false, key(MINT)).await.unwrap_err().to_string();
            assert!(
                e.contains("checklist is red") && e.contains(item),
                "{item}: {e}"
            );
            assert!(p.ensured.lock().unwrap().is_empty());
            f.untouched(&before);
        }
        // Placeholder Terms block a launch (the stub's own markers, with the
        // current version so only the placeholder check can fire).
        let tos = Config::load_with_cluster_override(f.root(), None)
            .unwrap()
            .arena
            .compliance
            .tos_version;
        std::fs::write(
            f.root().join("web/public/legal/terms.md"),
            format!("TERMS (STUB, version {tos})\n\nTHIS IS A PLACEHOLDER.\n"),
        )
        .unwrap();
        let e = f
            .flip(&Fake::green(f.idl), true, key(MINT))
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("placeholder"), "{e}");
    }

    #[tokio::test]
    async fn refuses_a_data_dir_clash() {
        let f = Fixture::new();
        let p = Fake::green(f.idl);
        let before = f.active();
        // A devnet save copied into data/mainnet.
        let dir = f.root().join("data/mainnet");
        std::fs::create_dir_all(&dir).unwrap();
        drop(
            Store::open(
                &dir.join("arena.sqlite"),
                &StoreIdentity {
                    cluster: "devnet".into(),
                    mint: String::new(),
                },
            )
            .unwrap(),
        );
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(
            e.contains("data-dir clash") && e.contains("devnet database"),
            "{e}"
        );
        assert_eq!(f.active(), before);

        // Stray files are a clash too.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::create_dir_all(dir.join("reports")).unwrap();
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("not empty (reports)"), "{e}");

        // A profile pointing at the devnet data dir fails the config check.
        std::fs::remove_dir_all(&dir).unwrap();
        f.profile(|t| t.replace("data_dir = \"data/mainnet\"", "data_dir = \"data/devnet\""));
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("cluster.paths.data_dir"), "{e}");
    }

    #[tokio::test]
    async fn refuses_a_ca_that_is_not_a_pump_fun_mint() {
        let f = Fixture::new();
        let before = f.active();
        let ca = key(MINT);
        for (owner, want) in [
            (SYSTEM, "is a wallet"),
            (PUMP_AMM, "curve or pool"),
            (PUMP, "curve or pool"),
            (key(77), "not a token mint"),
        ] {
            let mut p = Fake::green(f.idl);
            p.accounts.get_mut(&ca).unwrap().owner = owner;
            let e = f.flip(&p, true, ca).await.unwrap_err().to_string();
            assert!(e.contains(want), "{want}: {e}");
        }
        let mut p = Fake::green(f.idl);
        p.mint = MintReport {
            ok: false,
            problems: vec!["holder-rewards coin: creator fees go to holders".into()],
        };
        let e = f.flip(&p, true, ca).await.unwrap_err().to_string();
        assert!(e.contains("holder-rewards"), "{e}");
        assert!(
            set_mainnet_ca(f.root(), "not-a-key", true, false, &p, &mut |_| true)
                .await
                .unwrap_err()
                .to_string()
                .contains("not a valid Solana address")
        );
        f.untouched(&before);
    }

    /// The write path, in a throwaway fixture with a fake chain: never the
    /// repo's config and never a network.
    #[tokio::test]
    async fn the_flip_promotes_the_profile_only_after_the_bets_config() {
        let f = Fixture::new();
        let p = Fake::green(f.idl);
        let devnet = f.active();

        // Not confirmed: nothing sent or written.
        let r = set_mainnet_ca(
            f.root(),
            &key(MINT).to_string(),
            false,
            false,
            &p,
            &mut |_| false,
        )
        .await;
        assert!(r.unwrap_err().to_string().contains("not confirmed"));
        assert!(p.ensured.lock().unwrap().is_empty());
        f.untouched(&devnet);

        let flip = f.flip(&p, false, key(MINT)).await.unwrap();
        assert_eq!(*p.ensured.lock().unwrap(), vec![key(MINT)]);
        assert_eq!(flip.bets_config.as_deref(), Some("cfg created in fake-sig"));
        assert_eq!(
            std::fs::read_to_string(f.root().join(DEVNET_BACKUP)).unwrap(),
            devnet,
            "the devnet config is kept"
        );
        assert!(f.root().join("data/mainnet").is_dir());
        let live =
            Config::load_with_cluster_file(f.root(), &f.root().join(ACTIVE_CLUSTER)).unwrap();
        assert!(live.cluster_name().is_mainnet());
        assert_eq!(live.cluster.token.mint, key(MINT).to_string());
        assert!(live.data_dir().ends_with("data/mainnet"));

        // Once live, the command refuses to run again.
        let e = f.flip(&p, true, key(MINT)).await.unwrap_err().to_string();
        assert!(e.contains("already mainnet-beta"), "{e}");
    }

    #[tokio::test]
    async fn a_display_only_flip_needs_no_keys_or_sol_and_sends_nothing() {
        let f = Fixture::new();
        // Nothing funded, no keys, no bets program yet.
        let mut p = Fake::green(f.idl);
        p.no_keys = true;
        p.accounts.retain(|k, _| *k == key(MINT));
        let flip = set_mainnet_ca(
            f.root(),
            &key(MINT).to_string(),
            false,
            true,
            &p,
            &mut |_| true,
        )
        .await
        .unwrap();
        assert!(flip.bets_config.is_none());
        assert!(p.ensured.lock().unwrap().is_empty(), "nothing on chain");
        let live =
            Config::load_with_cluster_file(f.root(), &f.root().join(ACTIVE_CLUSTER)).unwrap();
        assert!(live.cluster_name().is_mainnet());
        assert_eq!(live.cluster.token.mint, key(MINT).to_string());

        // What the matches need is still required: a red Claude check refuses.
        let g = Fixture::new();
        let mut q = Fake::green(g.idl);
        q.no_keys = true;
        q.anthropic = Err("401".into());
        let e = set_mainnet_ca(
            g.root(),
            &key(MINT).to_string(),
            false,
            true,
            &q,
            &mut |_| true,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(e.contains("anthropic"), "{e}");
        assert!(q.ensured.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn open_betting_needs_the_full_checklist_then_creates_the_config() {
        let f = Fixture::new();
        // Not on mainnet yet.
        let e = open_betting(f.root(), true, &Fake::green(f.idl), &mut |_| true)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("set-mainnet-ca"), "{e}");

        let mut bare = Fake::green(f.idl);
        bare.no_keys = true;
        set_mainnet_ca(
            f.root(),
            &key(MINT).to_string(),
            false,
            true,
            &bare,
            &mut |_| true,
        )
        .await
        .unwrap();

        // Still unfunded and keyless: refused, nothing sent.
        let e = open_betting(f.root(), false, &bare, &mut |_| true)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("checklist is red") && e.contains("ops key"),
            "{e}"
        );
        assert!(bare.ensured.lock().unwrap().is_empty());

        // Funded and deployed: the dry run sends nothing and reports the
        // unclaimed fees; the real run creates the bets config.
        let mut p = Fake::green(f.idl);
        p.pending = 5_000;
        let dry = open_betting(f.root(), true, &p, &mut |_| true)
            .await
            .unwrap();
        assert_eq!(dry.pending_lamports, 5_000);
        assert!(dry.bets_config.is_none() && p.ensured.lock().unwrap().is_empty());
        let e = open_betting(f.root(), false, &p, &mut |_| false)
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("not confirmed"), "{e}");
        let done = open_betting(f.root(), false, &p, &mut |_| true)
            .await
            .unwrap();
        assert_eq!(*p.ensured.lock().unwrap(), vec![key(MINT)]);
        assert_eq!(done.bets_config.as_deref(), Some("cfg created in fake-sig"));
    }

    #[test]
    fn the_mint_line_is_written_exactly_once() {
        let repo = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let profile = std::fs::read_to_string(repo.join(MAINNET_PROFILE)).unwrap();
        let out = profile_with_mint(&profile, &key(MINT)).unwrap();
        assert!(out.contains(&format!("mint = \"{}\"", key(MINT))));
        let v: toml::Value = toml::from_str(&out).unwrap();
        assert_eq!(
            v["token"]["buy_url"].as_str(),
            Some(format!("https://pump.fun/coin/{}", key(MINT)).as_str()),
            "an empty buy_url becomes the coin's pump.fun page"
        );
        assert!(
            profile_with_mint(&out, &key(MINT)).is_err(),
            "a set mint is not overwritten"
        );
        // A buy_url already set is kept.
        let custom = profile.replace("buy_url = \"\"", "buy_url = \"https://example.com/buy\"");
        let out = profile_with_mint(&custom, &key(MINT)).unwrap();
        assert!(out.contains("buy_url = \"https://example.com/buy\""));
    }

    #[test]
    fn url_host_never_carries_the_key() {
        assert_eq!(
            url_host("https://edge.example.com/k3y?api-key=s3cret").as_deref(),
            Some("edge.example.com")
        );
        assert_eq!(
            url_host("https://user:pw@RPC.Example.com:8443/x").as_deref(),
            Some("rpc.example.com")
        );
        assert_eq!(
            url_host("http://127.0.0.1:8899").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(url_host("not a url"), None);
    }

    #[test]
    fn env_overrides_block_mainnet() {
        assert!(matches!(
            env_findings(None, None).as_slice(),
            [(Status::Pass, _)]
        ));
        assert!(matches!(
            env_findings(Some("mainnet-beta"), None).as_slice(),
            [(Status::Pass, _)]
        ));
        let f = env_findings(Some("devnet"), Some("data/demo/cluster.toml"));
        assert_eq!(f.len(), 2);
        assert!(f.iter().all(|(s, _)| *s == Status::Fail));
        assert!(
            f[0].1.contains("JLBRK_CLUSTER_CONFIG") && f[1].1.contains("JLBRK_CLUSTER is devnet")
        );
    }

    #[test]
    fn roster_findings_name_models_that_will_not_play() {
        let repo = Config::find_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut cfg = Config::load_shipped(&repo, None).unwrap();
        cfg.root = tempfile::tempdir().unwrap().keep();
        cfg.cluster.x402.enabled = false;
        cfg.arena.roster.require_check = true;
        let warn = |f: &[(Status, String)], needle: &str| {
            f.iter()
                .any(|(s, d)| *s == Status::Warn && d.contains(needle))
        };
        // No keys at all: every open model is named with its missing key.
        let f = roster_findings(&cfg, &|_| None);
        assert!(
            warn(
                &f,
                "opencode/qwen3.8-max will not play: OPENCODE_API_KEY is not set"
            ),
            "{f:?}"
        );
        // Keys set but no check passed (empty data dir): told to run the check.
        let f = roster_findings(&cfg, &|_| Some("k".into()));
        assert!(
            warn(&f, "run jlbrk-ctl check --model opencode/qwen3.8-max"),
            "{f:?}"
        );
        // Checks not required: every keyed model plays.
        cfg.arena.roster.require_check = false;
        cfg.arena
            .roster
            .attackers
            .retain(|m| !m.starts_with("venice/"));
        let f = roster_findings(&cfg, &|_| Some("k".into()));
        assert!(
            matches!(f.as_slice(), [(Status::Pass, d)] if !d.starts_with("0 ")),
            "{f:?}"
        );
    }
}
