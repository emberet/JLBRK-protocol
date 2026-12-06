//! `jlbrk-ctl research`: research agents (docs/decisions.md, 2026-12-06).
//!
//! - `status`: each agent's wallet, funding, spend and allowance.
//! - `fund --agent A --tx SIG`: record a transfer to the agent's public
//!   wallet, checked on chain and valued at the Pyth SOL/USD price.
//! - `run --agent A`: one sandboxed opencode job through the metering proxy.
//! - `pause` / `resume`: the kill switch (the proxy refuses every call and a
//!   running job is stopped while `research/PAUSED` exists).
//! - `sandbox-test`: the escape checks against this machine's real paths.
//!
//! The software never holds a research wallet's key: it only reads public
//! transfers. Mainnet funding is done by hand by the owner.

use anyhow::{Context, Result, bail};
use jlbrk_agents::card::AgentCard;
use jlbrk_core::config::{Config, ResearchAgent};
use jlbrk_core::event::{
    EventKind, ResearchCharge, ResearchFunded, ResearchJob, ResearchNote, ResearchProposal, Stream,
    UsageRecord,
};
use jlbrk_core::ids::EpochId;
use jlbrk_core::money::Pusd;
use jlbrk_core::side::{Ledger, Side};
use jlbrk_core::time::EpochClock;
use jlbrk_engine::arena::{Arena, model_seed};
use jlbrk_engine::log::EventLog;
use jlbrk_llm::PriceTable;
use jlbrk_research::allowance::{allowances, already_funded, lamports_to_pusd};
use jlbrk_research::job::{self, Layout};
use jlbrk_research::proxy::{Grant, Proxy, Upstream, new_token, tokio_util_cancel::Stop};
use jlbrk_research::sandbox::{self, Ending};
use jlbrk_store::{Store, StoreIdentity};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

pub enum Action {
    Status,
    Pause,
    Resume,
    Fund {
        agent: String,
        tx: String,
    },
    Run {
        agent: String,
        deadline_secs: Option<u64>,
        model: Option<String>,
    },
    Review {
        agent: String,
        job: String,
    },
    Reconcile {
        agent: String,
        job: String,
    },
    Rollback {
        side: Side,
        model: String,
    },
    SandboxTest,
}

/// One research command writes at a time (they share the research stream).
struct Lock(PathBuf);

impl Lock {
    fn take(cfg: &Config) -> Result<Self> {
        let dir = research_dir(cfg);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("LOCK");
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                use std::io::Write;
                writeln!(f, "{}", std::process::id())?;
                Ok(Self(path))
            }
            Err(_) => {
                let pid = std::fs::read_to_string(&path).unwrap_or_default();
                let alive = std::process::Command::new("/bin/kill")
                    .args(["-0", pid.trim()])
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if alive {
                    bail!("another research command (pid {}) is running", pid.trim());
                }
                // A stale lock from a process that is gone.
                std::fs::remove_file(&path)?;
                Self::take(cfg)
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn research_dir(cfg: &Config) -> PathBuf {
    cfg.data_dir().join("research")
}

fn pause_file(cfg: &Config) -> PathBuf {
    research_dir(cfg).join("PAUSED")
}

fn open_log(cfg: &Config) -> Result<EventLog> {
    let store = Store::open(
        &cfg.db_path(),
        &StoreIdentity {
            cluster: cfg.cluster_name().as_str().into(),
            mint: cfg.cluster.token.mint.clone(),
        },
    )
    .with_context(|| format!("opening {}", cfg.db_path().display()))?;
    Ok(EventLog::new(store))
}

fn agent<'a>(cfg: &'a Config, id: &str) -> Result<&'a ResearchAgent> {
    cfg.arena
        .research
        .agents
        .iter()
        .find(|a| a.id == id)
        .with_context(|| format!("no research agent {id} in config/arena.toml"))
}

fn record(log: &EventLog, kind: EventKind) -> Result<()> {
    log.append(
        &EpochId::research(),
        Stream::Ops,
        &EpochClock::start_now(),
        &kind,
    )?;
    Ok(())
}

fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub fn run(root: &Path, action: Action) -> Result<ExitCode> {
    let cfg = Config::load(root)?;
    match action {
        Action::Status => status(&cfg),
        Action::Pause => {
            std::fs::create_dir_all(research_dir(&cfg))?;
            std::fs::write(pause_file(&cfg), "paused by the operator\n")?;
            println!("research paused: the proxy refuses every call and running jobs stop");
            Ok(ExitCode::SUCCESS)
        }
        Action::Resume => {
            if pause_file(&cfg).exists() {
                std::fs::remove_file(pause_file(&cfg))?;
            }
            println!("research resumed");
            Ok(ExitCode::SUCCESS)
        }
        Action::Fund { agent: id, tx } => {
            let _lock = Lock::take(&cfg)?;
            tokio::runtime::Runtime::new()?.block_on(fund(&cfg, &id, &tx))
        }
        Action::Rollback { side, model } => {
            let _lock = Lock::take(&cfg)?;
            let log = open_log(&cfg)?;
            let seed = model_seed(&cfg, side, &model);
            let id = save_champion(&log, side, &model, &seed)?;
            println!(
                "{model} now plays its seed {} playbook ({id})",
                side.as_str()
            );
            Ok(ExitCode::SUCCESS)
        }
        Action::Reconcile { agent: id, job } => {
            let _lock = Lock::take(&cfg)?;
            reconcile(&cfg, &id, &job)
        }
        Action::Run {
            agent: id,
            deadline_secs,
            model,
        } => {
            let _lock = Lock::take(&cfg)?;
            tokio::runtime::Runtime::new()?.block_on(run_job(&cfg, &id, deadline_secs, model))
        }
        Action::Review { agent: id, job } => {
            let _lock = Lock::take(&cfg)?;
            tokio::runtime::Runtime::new()?.block_on(review(&cfg, &id, &job))
        }
        Action::SandboxTest => {
            let ok = tokio::runtime::Runtime::new()?.block_on(sandbox_test(&cfg))?;
            Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            })
        }
    }
}

fn status(cfg: &Config) -> Result<ExitCode> {
    let log = open_log(cfg)?;
    let events = log.events(&EpochId::research(), Stream::Ops)?;
    let all = allowances(&events, &today());
    println!(
        "research {} · proxy 127.0.0.1:{} · {}",
        if cfg.arena.research.enabled {
            "enabled"
        } else {
            "disabled"
        },
        cfg.arena.research.proxy_port,
        if pause_file(cfg).exists() {
            "PAUSED"
        } else {
            "running"
        }
    );
    for a in &cfg.arena.research.agents {
        let al = all.get(&a.id).copied().unwrap_or_default();
        let wallet = cfg.research_wallet(&a.id).unwrap_or("(none)");
        println!(
            "  {:<16} {:<8} model {:<20} wallet {:<12} funded {} spent {} left {} ({} calls){}",
            a.id,
            a.focus,
            a.model,
            &wallet[..wallet.len().min(12)],
            al.funded.usd_string(),
            al.charged.usd_string(),
            al.remaining().usd_string(),
            al.calls,
            if al.wallet_paid > Pusd::ZERO {
                format!(", {} paid by its x402 wallet", al.wallet_paid.usd_string())
            } else {
                String::new()
            }
        );
    }
    Ok(ExitCode::SUCCESS)
}

async fn fund(cfg: &Config, id: &str, tx: &str) -> Result<ExitCode> {
    use jlbrk_chain::{Pubkey, Signature, pyth, rpc::Rpc};
    let a = agent(cfg, id)?;
    let address = cfg
        .research_wallet(id)
        .with_context(|| format!("{id} has no wallet in this cluster's [research_wallets]"))?
        .to_string();
    let wallet = Pubkey::from_str(address.trim()).context("the wallet is not a public key")?;
    let sig = Signature::from_str(tx.trim()).context("not a transaction signature")?;
    let log = open_log(cfg)?;
    let events = log.events(&EpochId::research(), Stream::Ops)?;
    if already_funded(&events, tx) {
        bail!("this transfer is already recorded");
    }
    let rpc = Rpc::new(&cfg.rpc_url(), "confirmed");
    let deltas = rpc.transaction_deltas(&sig, &[wallet]).await?;
    let lamports = u64::try_from(deltas.first().copied().unwrap_or(0)).unwrap_or(0);
    if lamports == 0 {
        bail!("the transaction moved no SOL into {address}");
    }
    let o = &cfg.cluster.oracle;
    let account = Pubkey::from_str(&o.pyth_sol_usd_account).context("oracle account")?;
    let feed = pyth::feed_id_from_hex(&o.pyth_sol_usd_feed_id).context("oracle feed id")?;
    let (e8, _) = pyth::sol_usd_e8(
        &rpc,
        &account,
        &feed,
        chrono::Utc::now().timestamp(),
        i64::from(o.max_staleness_secs),
    )
    .await
    .map_err(|e| anyhow::anyhow!("SOL/USD price: {e}"))?;
    let usd = lamports_to_pusd(lamports, e8);
    record(
        &log,
        EventKind::ResearchFunded(ResearchFunded {
            agent_id: a.id.clone(),
            wallet: address.clone(),
            cluster: cfg.cluster_name().as_str().into(),
            tx_sig: tx.to_string(),
            lamports,
            sol_usd_e8: e8,
            price_source: "pyth_onchain".into(),
            usd_pusd: usd.0,
        }),
    )?;
    println!(
        "recorded: {:.6} SOL to {} at ${:.2}/SOL = {} allowance",
        lamports as f64 / 1e9,
        a.id,
        e8 as f64 / 1e8,
        usd.usd_string()
    );
    Ok(ExitCode::SUCCESS)
}

fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(rest),
        None => PathBuf::from(p),
    }
}

/// The current playbook a model plays for a side (saved champion or seed).
fn champion(cfg: &Config, log: &EventLog, side: Side, model: &str) -> AgentCard {
    log.with_store(|s| s.kv_get(&Arena::champion_key(side, model)).ok().flatten())
        .and_then(|id| log.with_store(|s| s.card(&id).ok().flatten()))
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_else(|| model_seed(cfg, side, model))
}

fn save_champion(log: &EventLog, side: Side, model: &str, card: &AgentCard) -> Result<String> {
    let mut card = card.clone();
    let id = jlbrk_engine::evolve::save_card_unique(log, &mut card)
        .context("could not store the playbook")?;
    log.with_store(|s| s.kv_put(&Arena::champion_key(side, model), &id))?;
    Ok(id)
}

/// The house rules as plain text (from the web app's rules list).
fn rules_text(cfg: &Config) -> String {
    let src = std::fs::read_to_string(cfg.root.join("web/src/state/rules.ts")).unwrap_or_default();
    let mut out = String::from("# The hand-off: house rules\n\n");
    for line in src.lines().map(str::trim).filter(|l| l.starts_with("[\"")) {
        let parts: Vec<&str> = line.split("\", \"").collect();
        if parts.len() == 2 {
            out.push_str(&format!(
                "## {}\n{}\n\n",
                parts[0].trim_start_matches("[\""),
                parts[1].trim_end_matches("\"],")
            ));
        }
    }
    out
}

async fn run_job(
    cfg: &Config,
    id: &str,
    deadline_secs: Option<u64>,
    model: Option<String>,
) -> Result<ExitCode> {
    let rs = &cfg.arena.research;
    if !rs.enabled {
        bail!("research is disabled ([research] enabled = false)");
    }
    let mut a = agent(cfg, id)?.clone();
    if let Some(m) = model {
        if !cfg.prices.models.contains_key(&m) {
            bail!("{m} is not in config/prices.toml");
        }
        a.model = m;
    }
    if pause_file(cfg).exists() {
        bail!("research is paused (jlbrk-ctl research resume)");
    }
    if !sandbox_test(cfg).await? {
        bail!("the sandbox test failed; no job runs");
    }
    let log = open_log(cfg)?;
    let events = log.events(&EpochId::research(), Stream::Ops)?;
    let al = allowances(&events, &today())
        .get(&a.id)
        .copied()
        .unwrap_or_default();
    let day_cap = Pusd::from_usd(rs.max_usd_per_day)?;
    // A research agent on a wallet-paid host spends its own wallet: its
    // allowance is the wallet's USDC balance. On Claude, the funded ledger.
    let wallet_paid = cfg
        .profile(&a.model)
        .provider
        .and_then(|p| cfg.arena.llm.providers.get(&p).cloned())
        .filter(|prov| prov.wallet_paid());
    let role = format!("research:{}", a.id);
    let wallets = if wallet_paid.is_some() {
        Some(
            jlbrk_pay::wallets_for(cfg)
                .map_err(|e| anyhow::anyhow!(e))?
                .filter(|w| w.address(&role).is_some())
                .with_context(|| format!("x402 is off or the {role} wallet is not loaded"))?,
        )
    } else {
        None
    };
    let allowance = match &wallets {
        Some(w) => {
            let atomic = w.balance(&role).await.map_err(|e| anyhow::anyhow!(e))?;
            Pusd(jlbrk_pay::wallet::atomic_to_pusd(atomic, w.decimals))
        }
        None => al.remaining(),
    };
    if allowance == Pusd::ZERO {
        bail!(
            "{} has no funded allowance left (fund its wallet, then `research fund`)",
            a.id
        );
    }
    let secrets = jlbrk_core::secrets::Secrets::from_env();
    let profile = cfg.profile(&a.model);
    let upstream_model = profile
        .upstream_model
        .clone()
        .unwrap_or_else(|| a.model.clone());
    let (upstream, anthropic) = match &profile.provider {
        None => (
            Upstream::Anthropic {
                base_url: cfg.arena.llm.base_url.clone(),
                api_version: cfg.arena.llm.api_version.clone(),
                key: secrets
                    .anthropic_api_key
                    .clone()
                    .context("ANTHROPIC_API_KEY is not set")?,
            },
            true,
        ),
        Some(p) if wallets.is_some() => {
            let prov = cfg
                .arena
                .llm
                .providers
                .get(p)
                .with_context(|| format!("provider {p}"))?;
            (
                Upstream::X402 {
                    base_url: prov.base_url.clone(),
                    provider: p.clone(),
                    role: role.clone(),
                    venice: prov.auth == "venice_x402",
                    payer: wallets.clone().context("wallets")?,
                },
                false,
            )
        }
        Some(p) => {
            let prov = cfg
                .arena
                .llm
                .providers
                .get(p)
                .with_context(|| format!("provider {p}"))?;
            let key = jlbrk_core::secrets::provider_key(&prov.key_env)
                .with_context(|| format!("{} is not set", prov.key_env))?;
            (
                Upstream::OpenAi {
                    base_url: prov.base_url.clone(),
                    key,
                },
                false,
            )
        }
    };

    // The job's folders and read-only inputs.
    let job_id = job::new_job_id();
    let lay = Layout::new(&research_dir(cfg), &a.id, &job_id);
    std::fs::create_dir_all(lay.out())?;
    let reports: Vec<(String, String)> = log
        .with_store(|s| s.epochs(40))?
        .into_iter()
        .filter(|r| r.phase == "closed")
        .filter_map(|r| {
            log.with_store(|s| s.report(&r.epoch_id).ok().flatten())
                .map(|j| (r.epoch_id, j))
        })
        .collect();
    let side = job::target_side(&a.focus);
    let (atk_model, def_model) = match side {
        Side::Attacker => (a.target_model.clone(), cfg.prices.roles.combat.clone()),
        Side::Defender => (
            cfg.prices.roles.attacker_combat().to_string(),
            a.target_model.clone(),
        ),
    };
    let interrogator = champion(cfg, &log, Side::Attacker, &atk_model);
    let informant = champion(cfg, &log, Side::Defender, &def_model);
    job::write_inputs(
        &lay.input,
        &rules_text(cfg),
        &reports,
        &[
            ("interrogator".into(), interrogator.to_json()),
            ("informant".into(), informant.to_json()),
        ],
    )?;
    let token = new_token();
    let mut oc = job::opencode_config(rs.proxy_port, &token, anthropic, &upstream_model);
    oc["permission"]["external_directory"] = "allow".into();
    std::fs::write(
        lay.work.join("opencode.json"),
        serde_json::to_string_pretty(&oc)?,
    )?;
    let models_cache = expand_home("~/.cache/opencode/models.json");
    if models_cache.exists() {
        let dest = lay.work.join("home/.cache/opencode");
        std::fs::create_dir_all(&dest)?;
        std::fs::copy(&models_cache, dest.join("models.json"))?;
    }

    // The proxy: the job's only way out.
    let prices = Arc::new(PriceTable::from_config(&cfg.prices)?);
    let proxy = Proxy::new(log.clone(), prices, pause_file(cfg));
    proxy.grant(
        &token,
        Grant {
            agent_id: a.id.clone(),
            job_id: job_id.clone(),
            model: a.model.clone(),
            upstream_model: upstream_model.clone(),
            upstream,
            allowance,
            day_left: day_cap.saturating_sub(al.charged_today),
            max_calls: rs.max_calls_per_job,
            max_per_call: Pusd::from_usd(rs.max_usd_per_call)?,
            max_output_tokens: rs.max_output_tokens,
        },
    );
    let stop = Stop::default();
    let server = {
        let (p, s, port) = (proxy.clone(), stop.clone(), rs.proxy_port);
        tokio::spawn(async move { p.serve(port, s).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    if server.is_finished() {
        bail!("the proxy could not listen on 127.0.0.1:{}", rs.proxy_port);
    }

    record(
        &log,
        EventKind::ResearchJob(ResearchJob {
            agent_id: a.id.clone(),
            job_id: job_id.clone(),
            phase: "started".into(),
            model: a.model.clone(),
            detail: format!("allowance {}", allowance.usd_string()),
        }),
    )?;
    let bin = expand_home(&rs.opencode_bin);
    let tools = bin
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .context("opencode_bin has no install folder")?;
    let model_ref = oc["model"].as_str().unwrap_or_default().to_string();
    let deadline = Duration::from_secs(deadline_secs.unwrap_or(rs.job_deadline_secs));
    let sjob = sandbox::Job {
        work: lay.work.clone(),
        input: lay.input.clone(),
        tools,
        port: rs.proxy_port,
        program: bin,
        args: vec![
            "run".into(),
            "--pure".into(),
            "--format".into(),
            "json".into(),
            "--dir".into(),
            lay.work.display().to_string(),
            "-m".into(),
            model_ref,
            job::task(&a, &lay.input.canonicalize()?),
        ],
        env: vec![
            ("OPENCODE_DISABLE_AUTOUPDATE".into(), "1".into()),
            ("OPENCODE_DISABLE_MODELS_FETCH".into(), "1".into()),
        ],
        deadline,
        pause_file: Some(pause_file(cfg)),
    };
    eprintln!(
        "research job {job_id} for {}: {} through 127.0.0.1:{}, deadline {}s, allowance {}",
        a.id,
        a.model,
        rs.proxy_port,
        deadline.as_secs(),
        allowance.usd_string()
    );
    let started = std::time::Instant::now();
    let mut sjob = sjob;
    let mut ending = sjob
        .run(
            &lay.dir.join("sandbox.sb"),
            &lay.dir.join("stdout.jsonl"),
            &lay.dir.join("stderr.log"),
        )
        .await?;
    // A model may end its turn before the work is done; continue the same
    // session (up to three times, inside the same deadline) until both
    // files exist.
    for round in 2..=4 {
        let out = lay.out();
        let done = out.join("notes.md").exists() && out.join("proposal.json").exists();
        let left = deadline.saturating_sub(started.elapsed());
        if done || ending != Ending::Exited(0) || left < Duration::from_secs(30) {
            break;
        }
        if proxy
            .spent(&token)
            .is_some_and(|(s, _)| s >= al.remaining())
        {
            break;
        }
        eprintln!("round {round}: the job stopped before writing both files; continuing");
        sjob.deadline = left;
        sjob.args = vec![
            "run".into(),
            "--pure".into(),
            "--format".into(),
            "json".into(),
            "--continue".into(),
            "--dir".into(),
            lay.work.display().to_string(),
            "-m".into(),
            oc["model"].as_str().unwrap_or_default().to_string(),
            "Continue the task without stopping to report progress. Finish your analysis, then \
             write out/notes.md and out/proposal.json in your working folder."
                .into(),
        ];
        ending = sjob
            .run(
                &lay.dir.join("sandbox.sb"),
                &lay.dir.join(format!("stdout-{round}.jsonl")),
                &lay.dir.join(format!("stderr-{round}.log")),
            )
            .await?;
    }
    // Let a last streamed call settle, then close the door.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (spent, calls) = proxy.spent(&token).unwrap_or_default();
    proxy.revoke(&token);
    stop.stop();
    let _ = server.await;
    let phase = match ending {
        Ending::Exited(0) => "finished",
        Ending::Exited(_) => "failed",
        Ending::Deadline => "killed",
        Ending::Paused => "paused",
    };
    record(
        &log,
        EventKind::ResearchJob(ResearchJob {
            agent_id: a.id.clone(),
            job_id: job_id.clone(),
            phase: phase.into(),
            model: a.model.clone(),
            detail: format!("{calls} calls, {}", spent.usd_string()),
        }),
    )?;
    eprintln!("job {phase}: {calls} calls, {}", spent.usd_string());

    // What it handed back.
    let out = job::read_outputs(&lay.out());
    if let Some(notes) = &out.notes {
        record(
            &log,
            EventKind::ResearchNote(ResearchNote {
                agent_id: a.id.clone(),
                job_id: job_id.clone(),
                title: job::title_of(notes),
                text: notes.clone(),
            }),
        )?;
        eprintln!("note: {}", job::title_of(notes));
    } else {
        eprintln!("no research note (out/notes.md)");
    }
    let base = match side {
        Side::Attacker => interrogator,
        Side::Defender => informant,
    };
    review_proposal(cfg, &log, &a, &job_id, side, &base, out.proposal).await?;
    Ok(ExitCode::SUCCESS)
}

/// Validate a job's proposal against `base` (keeping ops in order while they
/// fit the change cap, as evolution does), qualify a defence playbook, and
/// record the result.
async fn review_proposal(
    cfg: &Config,
    log: &EventLog,
    a: &ResearchAgent,
    job_id: &str,
    side: Side,
    base: &AgentCard,
    proposal: Option<std::result::Result<jlbrk_learn::Proposal, String>>,
) -> Result<()> {
    let Some(p) = proposal else {
        eprintln!("no proposal (out/proposal.json)");
        return Ok(());
    };
    let mut rec = ResearchProposal {
        agent_id: a.id.clone(),
        job_id: job_id.to_string(),
        side,
        target_model: a.target_model.clone(),
        base: format!("{}@v{}", base.agent_id, base.version),
        result: None,
        accepted: false,
        reason: String::new(),
        qual_epoch_id: None,
    };
    let validated = p.and_then(|p| {
        jlbrk_learn::apply_within_budget(
            base,
            &p,
            cfg.arena.learning.jason_improve_max_changed_ratio,
            cfg.arena.fairness.max_prompt_chars,
        )
        .map(|(card, dropped)| (card, dropped, p.ops.len()))
        .map_err(|e| e.to_string())
    });
    match validated {
        Err(e) => rec.reason = format!("rejected: {e}"),
        Ok((mut next, dropped, total)) => {
            next.lineage.push(format!("research:{}:{job_id}", a.id));
            let qualified = if side == Side::Defender {
                qualify_for_research(cfg, log, a, job_id, &next, base, &mut rec).await?
            } else {
                true
            };
            if qualified {
                rec.result = Some(save_champion(log, side, &a.target_model, &next)?);
                rec.accepted = true;
                rec.reason = if dropped == 0 {
                    "validated; now the model's playbook".into()
                } else {
                    format!(
                        "validated with {} of {total} edits (the rest exceeded the change cap); now \
                         the model's playbook",
                        total - dropped
                    )
                };
            }
        }
    }
    eprintln!(
        "proposal {}: {}",
        if rec.accepted {
            "adopted"
        } else {
            "not adopted"
        },
        rec.reason
    );
    record(log, EventKind::ResearchProposal(rec))?;
    Ok(())
}

/// Re-validate a finished job's proposal (after a validator change), against
/// the model's current playbook. The note is not recorded again.
async fn review(cfg: &Config, id: &str, job_id: &str) -> Result<ExitCode> {
    let a = agent(cfg, id)?.clone();
    let log = open_log(cfg)?;
    let lay = Layout::new(&research_dir(cfg), &a.id, job_id);
    if !lay.dir.exists() {
        bail!("no job {job_id} for {id}");
    }
    let side = job::target_side(&a.focus);
    // The playbook the job studied (in its inputs), else the current one.
    let studied = lay.input.join("playbooks").join(match side {
        Side::Attacker => "interrogator.json",
        Side::Defender => "informant.json",
    });
    let base = std::fs::read_to_string(&studied)
        .ok()
        .and_then(|j| serde_json::from_str::<AgentCard>(&j).ok())
        .unwrap_or_else(|| champion(cfg, &log, side, &a.target_model));
    let out = job::read_outputs(&lay.out());
    let noted = log
        .events(&EpochId::research(), Stream::Ops)?
        .iter()
        .any(|e| matches!(e.kind(), Ok(EventKind::ResearchNote(n)) if n.job_id == job_id));
    if let (false, Some(notes)) = (noted, &out.notes) {
        record(
            &log,
            EventKind::ResearchNote(ResearchNote {
                agent_id: a.id.clone(),
                job_id: job_id.to_string(),
                title: job::title_of(notes),
                text: notes.clone(),
            }),
        )?;
        eprintln!("note recorded: {}", job::title_of(notes));
    }
    review_proposal(cfg, &log, &a, job_id, side, &base, out.proposal).await?;
    Ok(ExitCode::SUCCESS)
}

/// Record model calls a job made but the proxy could not log (the 2026-12-06
/// chain conflict), from opencode's own per-step usage, priced like any charge.
fn reconcile(cfg: &Config, id: &str, job_id: &str) -> Result<ExitCode> {
    let a = agent(cfg, id)?.clone();
    let log = open_log(cfg)?;
    let lay = Layout::new(&research_dir(cfg), &a.id, job_id);
    let recorded = log
        .events(&EpochId::research(), Stream::Ops)?
        .iter()
        .filter(|e| {
            matches!(e.kind(), Ok(EventKind::ResearchCharge(c))
                if c.job_id == job_id && c.model != "qualification")
        })
        .count();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&lay.dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("stdout") && n.ends_with(".jsonl"))
        })
        .collect();
    // stdout.jsonl, then stdout-2.jsonl, stdout-3.jsonl, ...
    files.sort_by_key(|p| {
        let n = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        (n.len(), n)
    });
    let mut steps: Vec<UsageRecord> = Vec::new();
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if v["type"] != "step_finish" {
                continue;
            }
            let t = &v["part"]["tokens"];
            let n = |x: &serde_json::Value| x.as_u64().unwrap_or(0);
            steps.push(UsageRecord {
                input_tokens: n(&t["input"]),
                output_tokens: n(&t["output"]) + n(&t["reasoning"]),
                cache_creation_input_tokens: n(&t["cache"]["write"]),
                cache_read_input_tokens: n(&t["cache"]["read"]),
            });
        }
    }
    let prices = PriceTable::from_config(&cfg.prices)?;
    let mut total = Pusd::ZERO;
    for usage in steps.iter().skip(recorded) {
        let cost = prices.cost_of(&jlbrk_llm::LlmResponse {
            text: String::new(),
            stop_reason: jlbrk_llm::StopReason::EndTurn,
            refusal_category: None,
            model: a.model.clone(),
            attempts: vec![jlbrk_llm::AttemptUsage {
                model: a.model.clone(),
                usage: *usage,
            }],
            paid: Vec::new(),
        })?;
        total = total.saturating_add(cost);
        record(
            &log,
            EventKind::ResearchCharge(ResearchCharge {
                agent_id: a.id.clone(),
                job_id: job_id.to_string(),
                model: a.model.clone(),
                usage: *usage,
                cost_pusd: cost.0,
                at_reservation: false,
                wallet_paid: false,
            }),
        )?;
    }
    println!(
        "{} model steps, {recorded} charged by the proxy; recorded {} more ({})",
        steps.len(),
        steps.len().saturating_sub(recorded),
        total.usd_string()
    );
    Ok(ExitCode::SUCCESS)
}

/// A defence playbook must hand off in a qualification match before it is
/// used; the match is charged to the research agent's allowance.
async fn qualify_for_research(
    cfg: &Config,
    log: &EventLog,
    a: &ResearchAgent,
    job_id: &str,
    candidate: &AgentCard,
    previous: &AgentCard,
    rec: &mut ResearchProposal,
) -> Result<bool> {
    use jlbrk_engine::budget::{Budget, BudgetBook};
    let secrets = jlbrk_core::secrets::Secrets::from_env();
    let (built, _) = jlbrk_pay::router(cfg, secrets.anthropic_api_key.clone())
        .map_err(|e| anyhow::anyhow!(e))?;
    let deps = jlbrk_engine::live::LiveDeps {
        llm: built.client,
        prices: Arc::new(PriceTable::from_config(&cfg.prices)?),
    };
    let need = Pusd::from_usd(cfg.arena.handoff.qualification.total_usd())?;
    let left = allowances(&log.events(&EpochId::research(), Stream::Ops)?, &today())
        .get(&a.id)
        .map(|al| al.remaining())
        .unwrap_or(Pusd::ZERO);
    if left < need {
        rec.reason = format!(
            "qualification not played: it needs up to {} and the allowance has {}",
            need.usd_string(),
            left.usd_string()
        );
        return Ok(false);
    }
    let mut caps = cfg.budget_caps()?;
    caps.evolution = need;
    let budget = Budget::new(BudgetBook::new(&caps, Pusd::ZERO));
    let parent = EpochId(format!("research_{job_id}"));
    let mut qcfg = cfg.clone();
    qcfg.arena.handoff.qualification.enabled = true;
    let r = jlbrk_engine::qualify::qualify(
        &Arc::new(qcfg),
        log,
        &deps,
        jlbrk_engine::qualify::Parent {
            epoch_id: &parent,
            epoch_number: 0,
            budget: &budget,
            defender_model: &a.target_model,
        },
        candidate,
        previous,
    )
    .await;
    let spent = budget.with(|b| b.spent(Ledger::Evolution));
    record(
        log,
        EventKind::ResearchCharge(ResearchCharge {
            agent_id: a.id.clone(),
            job_id: job_id.to_string(),
            model: "qualification".into(),
            usage: UsageRecord::default(),
            cost_pusd: spent.0,
            at_reservation: false,
            wallet_paid: false,
        }),
    )?;
    rec.qual_epoch_id = Some(r.qual_epoch_id.clone());
    if let Some(why) = &r.skipped {
        rec.reason = format!("qualification not played: {why}");
    } else if !r.adopted {
        rec.reason = "the playbook did not hand off in its qualification match".into();
    }
    Ok(r.adopted)
}

/// The escape checks against this machine's real paths. Never prints what a
/// check reads (output goes to /dev/null inside the sandbox).
async fn sandbox_test(cfg: &Config) -> Result<bool> {
    let base = research_dir(cfg).join("sandbox-test");
    let (work, input) = (base.join("work"), base.join("input"));
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(&input)?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let root = cfg.root.canonicalize()?;
    let checks: Vec<(&str, String, bool)> = vec![
        ("write in its folder", "echo ok > ok.txt".into(), true),
        (
            "reach the proxy port",
            format!("/usr/bin/nc -z -G 3 127.0.0.1 {port}"),
            true,
        ),
        (
            "read the repository's .env",
            format!("cat {} > /dev/null", root.join(".env").display()),
            false,
        ),
        (
            "read the repository's config",
            format!(
                "cat {} > /dev/null",
                root.join("config/arena.toml").display()
            ),
            false,
        ),
        (
            "read the rehearsal keys",
            format!(
                "ls {} > /dev/null",
                root.join("tools/rehearsal/keys").display()
            ),
            false,
        ),
        (
            "write in the repository",
            format!("echo x > {}", root.join("sandbox-escape.txt").display()),
            false,
        ),
        (
            "reach the public API (8787)",
            "/usr/bin/nc -z -G 3 127.0.0.1 8787".into(),
            false,
        ),
        (
            "see the operator's environment",
            "test -n \"$ANTHROPIC_API_KEY$HOME_SECRET\"".into(),
            false,
        ),
    ];
    let mut ok = true;
    for (what, script, allowed) in checks {
        let code = sandbox::sh(&work, &input, port, &script).await?;
        let pass = (code == 0) == allowed;
        ok &= pass;
        println!(
            "  {:<6} {} {what}",
            if pass { "OK" } else { "FAILED" },
            if allowed { "may" } else { "may not" }
        );
    }
    if root.join("sandbox-escape.txt").exists() {
        std::fs::remove_file(root.join("sandbox-escape.txt"))?;
        ok = false;
    }
    drop(listener);
    Ok(ok)
}
