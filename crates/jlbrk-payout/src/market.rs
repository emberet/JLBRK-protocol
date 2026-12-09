//! The arena's betting market on Solana: TWAP and `open_epoch` at betting
//! open, co-signed bets, `close_betting` with the key fingerprint, then after
//! the match `post_outcome` (burn), fee collection and the 50/50 split, the
//! payout list's hash, and one `settle_bet` per open Bet. Aborts refund.
//!
//! Every step re-reads on-chain state first, so a settlement interrupted by a
//! crash resumes where it stopped: a closed Bet cannot be paid again, recorded
//! fees are not recorded twice, and the fee split is written ahead.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use jlbrk_chain::bets::{
    self, Bet, BetsClient, Epoch, EpochStatus, OpenEpochArgs, OutcomeArgs, Side,
};
use jlbrk_chain::bridge::{Bridge, Reserves};
use jlbrk_chain::guard::{Destinations, Guard};
use jlbrk_chain::keys::RoleKey;
use jlbrk_chain::programs::{self, TOKEN_2022};
use jlbrk_chain::rpc::{Confirmation, Rpc};
use jlbrk_chain::tx::{self, Sender, TxError};
use jlbrk_chain::wallet_bet::{self, BetShapeError};
use jlbrk_chain::{Pubkey, Signature, pyth};
use jlbrk_core::config::{Config, SolUsdSource};
use jlbrk_core::event::{
    BetEscrowed, BetsRefunded, EscrowBurned, EventKind, FeesCollected, PayoutFailed, PayoutPushed,
    Stream, TreasuryPaid,
};
use jlbrk_core::ids::EpochId;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::log::EventLog;
use jlbrk_engine::market::{Market, MarketClosed, MarketOpen};
use jlbrk_report::{Report, Settlement};
use serde_json::json;

use crate::ledger::{self, BetRow};
use crate::twap::{self, PriceSource, Sample, Sampler};

const SOL: u64 = 1_000_000_000;
const KV_BASELINE: &str = "chain:creator_baseline_lamports";
const KV_GENESIS: &str = "chain:genesis_hash";
/// JSON map epoch_id -> lamports: fees recorded on-chain whose split has not landed.
const KV_UNSPLIT: &str = "chain:unsplit_fees";
/// Bytes of a Bet account: discriminator + fields.
const BET_LEN: usize = 8 + 32 + 32 + 1 + 8 + 8 + 32 + 1;

pub struct ChainKeys {
    pub ops: RoleKey,
    pub creator: RoleKey,
    pub payout: RoleKey,
}

#[derive(Clone, Debug)]
struct Current {
    epoch: EpochId,
    number: u64,
    clock: EpochClock,
    escrow_per_unit: u64,
    accepting: bool,
}

/// What the API shows next to the bet control.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Quote {
    pub epoch_id: String,
    pub chain_epoch: u64,
    pub escrow_atomic_per_unit: String,
    pub mint: String,
    pub program_id: String,
    pub decimals: u8,
}

pub struct ChainMarket {
    cfg: Arc<Config>,
    log: EventLog,
    rpc: Rpc,
    sender: Sender,
    bridge: Arc<Bridge>,
    bets: BetsClient,
    keys: ChainKeys,
    treasury: Pubkey,
    /// Receives the agents' share of the team part (x402 funding), if any.
    funding: Option<Pubkey>,
    pub sampler: Arc<Sampler>,
    current: Mutex<Option<Current>>,
    /// Wallets whose entry is being submitted, per chain epoch (an entry
    /// already on chain is checked there).
    entering: Mutex<std::collections::HashSet<(u64, Pubkey)>>,
    /// May a wallet's Lighthouse assert name the ops account (see
    /// `bets.lighthouse_on_cosigner`)? Resolved once at start-up.
    lighthouse_on_cosigner: bool,
}

/// A bet refused for a reason the bettor can act on: a stable `code` for the
/// web client and a sentence for people.
#[derive(Debug)]
pub struct BetError {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for BetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BetError {}

fn refuse(code: &'static str, message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(BetError {
        code,
        message: message.into(),
    })
}

/// Lamports a bettor needs besides the token: the two signature fees (the
/// wallet pays both) and the priority fee. The Bet account's rent is ops'.
fn fee_lamports(micro_lamports: u64) -> u64 {
    2 * 5_000 + wallet_bet::built_shape(micro_lamports).priority_fee_lamports
}

/// Resolve `bets.lighthouse_on_cosigner`: "always", "never", or "auto" (only
/// while Lighthouse's upgrade authority is none on this cluster).
async fn lighthouse_policy(rpc: &Rpc, setting: &str) -> bool {
    match setting {
        "always" => true,
        "never" => false,
        _ => {
            let frozen = async {
                let program = rpc.account(&programs::LIGHTHOUSE).await.ok()??;
                if program.owner != programs::BPF_UPGRADEABLE_LOADER {
                    return None;
                }
                let pd = wallet_bet::programdata_address(&program.data)?;
                let data = rpc.account(&pd).await.ok()??;
                wallet_bet::upgrade_authority_is_none(&data.data)
            }
            .await;
            let ok = frozen == Some(true);
            tracing::info!(
                frozen = ?frozen,
                "Lighthouse asserts on the ops account are {}",
                if ok { "accepted (program is immutable)" } else { "refused (program may be upgraded or is absent)" }
            );
            ok
        }
    }
}

/// Every wager is one fixed entry: one unit, $1 of the token at the epoch's TWAP,
/// burned if the match completes and refunded if it is aborted. One entry per
/// wallet per match.
pub const ENTRY_UNITS: u64 = 1;

fn pk(s: &str, what: &str) -> Result<Pubkey> {
    Pubkey::from_str(s.trim()).map_err(|_| anyhow!("{what} is not a valid public key: {s:?}"))
}

/// The agents' share of the team part: `bps` of it, rounded down.
pub fn agents_part(team_lamports: u64, bps: u16) -> u64 {
    u64::try_from(u128::from(team_lamports) * u128::from(bps.min(10_000)) / 10_000).unwrap_or(0)
}

fn kv_number(epoch: &EpochId) -> String {
    format!("chain:number:{}", epoch.0)
}

impl ChainMarket {
    /// Build from config and loaded keys. Checks the keys match the
    /// configured public addresses and starts the bridge on the right cluster.
    pub async fn connect(cfg: Arc<Config>, log: EventLog, keys: ChainKeys) -> Result<Arc<Self>> {
        let c = &cfg.cluster;
        let name = cfg.cluster_name();
        for (k, want, what) in [
            (&keys.ops, &c.wallets.ops_public, "wallets.ops_public"),
            (
                &keys.creator,
                &c.wallets.creator_public,
                "wallets.creator_public",
            ),
            (
                &keys.payout,
                &c.wallets.payout_public,
                "wallets.payout_public",
            ),
        ] {
            if k.pubkey() != pk(want, what)? {
                bail!("the {what} key file does not match the configured address");
            }
        }
        let treasury = pk(
            &c.wallets.team_treasury_public,
            "wallets.team_treasury_public",
        )?;
        let mint = pk(&c.token.mint, "token.mint")?;
        let program = pk(&c.bets.program_id, "bets.program_id")?;
        let rpc_url = cfg.rpc_url();
        let rpc = Rpc::new(&rpc_url, &c.cluster.commitment);
        let genesis = rpc
            .genesis_hash()
            .await
            .context("reading the RPC genesis hash")?;
        match name.expected_genesis_hash() {
            Some(want) if want != genesis => bail!("RPC genesis {genesis} is not {name}"),
            None if genesis == jlbrk_core::config::MAINNET_GENESIS_HASH
                || genesis == jlbrk_core::config::DEVNET_GENESIS_HASH =>
            {
                bail!("cluster is localnet but the RPC is a public cluster")
            }
            _ => {}
        }
        // A data directory belongs to one ledger. Cluster and mint are checked
        // when the store opens; a localnet ledger can be reset under the same
        // mint, so its genesis hash is pinned here too.
        let recorded = log.with_store(|s| s.kv_get(KV_GENESIS)).ok().flatten();
        match recorded {
            Some(g) if g != genesis => {
                bail!(
                    "this data directory was used with ledger {g}; the RPC is {genesis}. Use a fresh data directory"
                )
            }
            Some(_) => {}
            None => log.with_store(|s| s.kv_put(KV_GENESIS, &genesis))?,
        }
        let funding = if c.x402.enabled && c.fees.agents_bps > 0 {
            let path = cfg
                .funding_keypair()
                .context("fees.agents_bps is set but no funding wallet keypair is configured")?;
            let key = jlbrk_chain::keys::RoleKey::load(jlbrk_chain::keys::Role::Funding, &path)?;
            Some(key.pubkey())
        } else {
            None
        };
        let mut d = Destinations::default();
        d.ops.insert(keys.payout.pubkey());
        d.creator.extend([treasury, keys.payout.pubkey()]);
        d.creator.extend(funding);
        // Only to hand back the rent ops paid for the creator's wrapped-SOL
        // account (see `unwrap_creator_wsol`).
        d.creator.insert(keys.ops.pubkey());
        d.payout.insert(treasury);
        let guard = Guard {
            bets_program: program,
            destinations: d,
            allow_rehearsal: !name.is_mainnet(),
            usdc_mint: None,
        };
        let bridge =
            Bridge::spawn(&cfg.root.join("packages/chain-bridge"), &rpc_url, &genesis).await?;
        let bets = BetsClient {
            program,
            authority: keys.ops.pubkey(),
            mint,
            token_program: TOKEN_2022,
        };
        let config = rpc
            .account(&bets.config())
            .await?
            .context("jlbrk-bets config does not exist for this ops key")?;
        let on_chain = bets::Config::decode(&config.data)?;
        if on_chain.mint != mint
            || on_chain.treasury != treasury
            || on_chain.payout != keys.payout.pubkey()
        {
            bail!(
                "on-chain bets config does not match config/cluster.toml (mint, treasury or payout)"
            );
        }
        let lighthouse_on_cosigner = lighthouse_policy(&rpc, &c.bets.lighthouse_on_cosigner).await;
        let m = Arc::new(Self {
            sampler: Arc::new(Sampler::new(c.oracle.twap_window_secs)),
            cfg: cfg.clone(),
            log,
            sender: Sender::new(rpc.clone(), guard),
            rpc,
            bridge: Arc::new(bridge),
            bets,
            keys,
            treasury,
            funding,
            current: Mutex::new(None),
            entering: Mutex::new(Default::default()),
            lighthouse_on_cosigner,
        });
        m.init_baseline().await?;
        Ok(m)
    }

    /// The creator's balance floor: everything above it is fees not yet split.
    /// Also checks the treasury exists: a small team share cannot create a new
    /// account below the rent floor, so the split would fail.
    /// pump.fun pays AMM creator fees (after the coin graduates) as wrapped
    /// SOL into the creator's WSOL account, which the collect creates with
    /// ops paying its rent. Only SOL in the creator wallet counts as fees, so
    /// unwrap it into the creator wallet and hand ops its rent back: the
    /// creator wallet then grows by exactly the fees. Nothing to do while the
    /// account is missing or empty.
    async fn unwrap_creator_wsol(&self) -> Result<Option<String>> {
        let creator = self.keys.creator.pubkey();
        let ops = self.keys.ops.pubkey();
        let ata = programs::associated_token_address(&creator, &programs::WSOL, &programs::TOKEN);
        let Some(a) = self.rpc.account(&ata).await? else {
            return Ok(None);
        };
        let amount = jlbrk_chain::rpc::token_amount(&a.data).unwrap_or(0);
        if amount == 0 {
            return Ok(None);
        }
        let rent = a.lamports.saturating_sub(amount);
        let ixs = [
            programs::close_account(&programs::TOKEN, &ata, &creator, &creator),
            programs::transfer(&creator, &ops, rent),
        ];
        let l = self
            .sender
            .send(
                &ixs,
                &self.keys.ops,
                &[&self.keys.creator],
                &[(ops, SOL / 100), (creator, rent)],
            )
            .await?;
        tracing::info!("unwrapped {amount} lamports of creator fees paid as WSOL");
        Ok(Some(l.signature.to_string()))
    }

    async fn init_baseline(&self) -> Result<()> {
        let floor = self.rpc.minimum_balance_for_rent_exemption(0).await?;
        if self.rpc.balance(&self.treasury).await? < floor {
            bail!(
                "team treasury {} holds less than the rent floor ({floor} lamports); send it a little SOL once \
                 so fee splits of any size can land",
                self.treasury
            );
        }
        if self.kv(KV_BASELINE).is_none() {
            let bal = self.rpc.balance(&self.keys.creator.pubkey()).await?;
            let floor = self.rpc.minimum_balance_for_rent_exemption(0).await?;
            if bal < floor {
                bail!(
                    "creator wallet holds {bal} lamports, below the rent floor {floor}; fund it with a little SOL"
                );
            }
            self.kv_put(KV_BASELINE, &bal.to_string());
            tracing::info!(baseline = bal, "creator fee baseline recorded");
        }
        Ok(())
    }

    fn kv(&self, k: &str) -> Option<String> {
        self.log.with_store(|s| s.kv_get(k)).ok().flatten()
    }

    fn kv_put(&self, k: &str, v: &str) {
        if let Err(e) = self.log.with_store(|s| s.kv_put(k, v)) {
            tracing::error!("kv write {k}: {e}");
        }
    }

    fn unsplit(&self) -> std::collections::BTreeMap<String, u64> {
        self.kv(KV_UNSPLIT)
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    fn set_unsplit(&self, epoch: &EpochId, lamports: Option<u64>) {
        let mut m = self.unsplit();
        match lamports {
            Some(l) => m.insert(epoch.0.clone(), l),
            None => m.remove(&epoch.0),
        };
        self.kv_put(
            KV_UNSPLIT,
            &serde_json::to_string(&m).expect("map serializes"),
        );
    }

    fn event(&self, epoch: &EpochId, clock: &EpochClock, kind: EventKind) {
        if let Err(e) = self.log.append(epoch, Stream::Ops, clock, &kind) {
            tracing::error!(epoch = %epoch, "chain event not logged: {e}");
        }
    }

    pub fn price_source(self: &Arc<Self>) -> Arc<dyn PriceSource> {
        Arc::new(ChainPrice(self.clone()))
    }

    async fn sol_usd_e8(&self) -> Result<u64> {
        let o = &self.cfg.cluster.oracle;
        match o.sol_usd_source {
            SolUsdSource::Override => {
                if self.cfg.cluster_name().is_mainnet() {
                    bail!("sol_usd_override is refused on mainnet-beta");
                }
                Ok((o.sol_usd_override * 1e8) as u64)
            }
            SolUsdSource::PythOnchain | SolUsdSource::PythHermes => {
                let account = pk(&o.pyth_sol_usd_account, "oracle.pyth_sol_usd_account")?;
                let feed = pyth::feed_id_from_hex(&o.pyth_sol_usd_feed_id)
                    .context("oracle.pyth_sol_usd_feed_id")?;
                let now = chrono::Utc::now().timestamp();
                Ok(pyth::sol_usd_e8(
                    &self.rpc,
                    &account,
                    &feed,
                    now,
                    i64::from(o.max_staleness_secs),
                )
                .await?
                .0)
            }
        }
    }

    async fn epoch_account(&self, number: u64) -> Result<Option<Epoch>> {
        Ok(match self.rpc.account(&self.bets.epoch(number)).await? {
            Some(a) => Some(Epoch::decode(&a.data)?),
            None => None,
        })
    }

    async fn bets_of(&self, number: u64) -> Result<Vec<Bet>> {
        let epoch = self.bets.epoch(number);
        let rows = self
            .rpc
            .program_accounts_memcmp(&self.bets.program, bets::BET_EPOCH_OFFSET, epoch.as_ref())
            .await?;
        let mut out: Vec<Bet> = rows
            .into_iter()
            .filter(|(_, a)| a.data.len() == BET_LEN)
            .filter_map(|(_, a)| Bet::decode(&a.data).ok())
            .collect();
        out.sort_by_key(|b| (b.wallet.to_string(), b.side.index()));
        Ok(out)
    }

    fn chain_number(&self, epoch: &EpochId) -> Option<u64> {
        self.kv(&kv_number(epoch)).and_then(|v| v.parse().ok())
    }

    // --- bets from wallets ---------------------------------------------------

    pub fn quote(&self) -> Option<Quote> {
        let cur = self.current.lock().expect("market lock").clone()?;
        cur.accepting.then(|| Quote {
            epoch_id: cur.epoch.0.clone(),
            chain_epoch: cur.number,
            escrow_atomic_per_unit: cur.escrow_per_unit.to_string(),
            mint: self.bets.mint.to_string(),
            program_id: self.bets.program.to_string(),
            decimals: self.cfg.cluster.token.decimals,
        })
    }

    /// Refuse a wallet that already has its entry in this match (either side).
    async fn check_no_entry(&self, number: u64, wallet: &Pubkey) -> Result<()> {
        let pdas = [
            self.bets.bet(number, wallet, Side::Attacker),
            self.bets.bet(number, wallet, Side::Defender),
        ];
        if self.rpc.accounts(&pdas).await?.iter().any(Option::is_some) {
            return Err(refuse(
                "already_entered",
                "This wallet already has its entry in this match.",
            ));
        }
        Ok(())
    }

    fn accepting(&self) -> Result<Current> {
        self.current
            .lock()
            .expect("market lock")
            .clone()
            .filter(|c| c.accepting)
            .ok_or_else(|| {
                refuse(
                    "betting_closed",
                    "Betting is closed. Entries open for 45 seconds before each match.",
                )
            })
    }

    fn token_account(&self, wallet: &Pubkey) -> Pubkey {
        programs::associated_token_address(wallet, &self.bets.mint, &TOKEN_2022)
    }

    /// The wallet's one $1 entry on `side`, unsigned, for the wallet to sign.
    /// Checks first what would make it fail, so a wallet never shows a
    /// transaction that cannot succeed (Phantom warns about those), then
    /// simulates it unsigned as wallets do.
    pub async fn build_bet(&self, wallet: &Pubkey, side: Side) -> Result<String> {
        let cur = self.accepting()?;
        self.check_no_entry(cur.number, wallet).await?;
        let token = self.token_account(wallet);
        let micro = self.cfg.cluster.bets.priority_fee_micro_lamports;
        let accts = self.rpc.accounts(&[*wallet, token]).await?;
        let need_sol = fee_lamports(micro);
        if accts[0].as_ref().map_or(0, |a| a.lamports) < need_sol {
            return Err(refuse(
                "insufficient_sol",
                format!(
                    "This wallet needs about {:.5} SOL for the network fee.",
                    need_sol as f64 / SOL as f64
                ),
            ));
        }
        let Some(token_acct) = &accts[1] else {
            return Err(refuse(
                "no_token_account",
                "This wallet has no account for the token yet. Buy some of the token first.",
            ));
        };
        let need = ENTRY_UNITS * cur.escrow_per_unit;
        if jlbrk_chain::rpc::token_amount(&token_acct.data).unwrap_or(0) < need {
            return Err(refuse(
                "insufficient_tokens",
                "This wallet does not hold enough of the token for a $1 entry.",
            ));
        }
        let ix = self.bets.place_bet(
            cur.number,
            wallet,
            &token,
            &self.keys.ops.pubkey(),
            side,
            ENTRY_UNITS,
        );
        let (bh, _) = self.rpc.latest_blockhash().await?;
        let wire = tx::unsigned(&wallet_bet::bet_instructions(ix, micro), wallet, bh);
        let sim = self.rpc.simulate_unsigned(&wire, &[]).await?;
        if let Some(err) = &sim.err {
            let (code, msg) = wallet_bet::explain_simulation(err, &sim.logs);
            tracing::info!(%wallet, code, "bet refused before signing: {err}");
            return Err(refuse(code, msg));
        }
        use base64::Engine;
        Ok(base64::engine::general_purpose::STANDARD.encode(wire))
    }

    /// Check a wallet-signed `place_bet`, co-sign it and send it. The caller
    /// (the API) has already checked the wallet's 18+/Terms acceptance.
    pub async fn submit_bet(&self, wallet: &Pubkey, wire: &[u8]) -> Result<Signature> {
        let cur = self.accepting()?;
        let bad_tx = |e: String| refuse("bad_transaction", e);
        let tx = tx::parse_transaction(wire).map_err(|e| bad_tx(e.to_string()))?;
        let token = self.token_account(wallet);
        let ops = self.keys.ops.pubkey();
        let sides = [Side::Attacker, Side::Defender];
        let allowed = sides.map(|s| {
            self.bets
                .place_bet(cur.number, wallet, &token, &ops, s, ENTRY_UNITS)
        });
        let rules = wallet_bet::Rules {
            wallet: *wallet,
            cosigner: ops,
            bets_program: self.bets.program,
            allowed: &allowed,
            lighthouse_may_name_cosigner: self.lighthouse_on_cosigner,
        };
        let checked = wallet_bet::check(tx, &rules).map_err(|e| {
            tracing::warn!(%wallet, "wallet bet refused: {e}");
            match e {
                BetShapeError::BetMismatch => refuse(
                    "bad_transaction",
                    "The signed bet is not this match's $1 entry for this wallet.",
                ),
                e => bad_tx(format!(
                    "Your wallet changed the transaction in a way this site cannot accept: {e}."
                )),
            }
        })?;
        let side = sides[checked.bet];
        let built = wallet_bet::built_shape(self.cfg.cluster.bets.priority_fee_micro_lamports);
        if checked.shape.modified_from(&built) {
            // What wallets really add, for the runbook (no addresses).
            tracing::info!(shape = %checked.shape, "wallet modified the bet transaction");
        }
        // One entry per wallet per match: on chain already, or in flight now.
        if !self
            .entering
            .lock()
            .expect("market lock")
            .insert((cur.number, *wallet))
        {
            return Err(refuse(
                "already_entered",
                "This wallet's entry is already being submitted.",
            ));
        }
        let landed: Result<_> = async {
            self.check_no_entry(cur.number, wallet).await?;
            let height = self.rpc.block_height().await?;
            let p = self
                .sender
                .cosign(checked, &self.keys.ops, height + 151, &[(ops, SOL / 200)])
                .await
                .map_err(|e| match e {
                    TxError::Simulation { err, logs } => {
                        let err: serde_json::Value =
                            serde_json::from_str(&err).unwrap_or(serde_json::Value::String(err));
                        let logs: Vec<String> = logs.lines().map(String::from).collect();
                        let (code, msg) = wallet_bet::explain_simulation(&err, &logs);
                        refuse(code, msg)
                    }
                    e => e.into(),
                })?;
            Ok(self.sender.submit(&p).await?)
        }
        .await;
        if landed.is_err() {
            self.entering
                .lock()
                .expect("market lock")
                .remove(&(cur.number, *wallet));
        }
        let landed = landed?;
        self.event(
            &cur.epoch,
            &cur.clock,
            EventKind::BetEscrowed(BetEscrowed {
                wallet: wallet.to_string(),
                side: match side {
                    Side::Attacker => jlbrk_core::side::Side::Attacker,
                    Side::Defender => jlbrk_core::side::Side::Defender,
                },
                units: ENTRY_UNITS as u32,
                escrow_atomic: (ENTRY_UNITS * cur.escrow_per_unit).to_string(),
                tx_sig: landed.signature.to_string(),
            }),
        );
        Ok(landed.signature)
    }

    // --- settlement ----------------------------------------------------------

    /// Settle a completed epoch from its report. Safe to call again after a
    /// crash: each step checks chain state first.
    pub async fn settle_epoch(
        &self,
        epoch: &EpochId,
        clock: &EpochClock,
        report: &Report,
    ) -> Result<Settlement> {
        let Some(number) = self.chain_number(epoch) else {
            return Ok(none_settlement());
        };
        let mut sigs = Vec::new();
        let mut acct = self
            .epoch_account(number)
            .await?
            .context("epoch account missing")?;
        let winner = match report.outcome.winner.as_str() {
            "attacker" => Side::Attacker,
            "defender" => Side::Defender,
            w => bail!("report winner {w:?}"),
        };

        // 1. Outcome and burn.
        if acct.status == EpochStatus::Live {
            let args = OutcomeArgs {
                winner,
                report_hash: ledger::hex32(&report.integrity.report_hash).context("report hash")?,
                transcript_hash: ledger::hex32(&report.integrity.transcript_hash)
                    .context("transcript hash")?,
                t_leak_ms: report.outcome.t_leak_ms.and_then(|t| u32::try_from(t).ok()),
            };
            let l = self
                .ops_send(&[self.bets.post_outcome(number, &args)])
                .await?;
            sigs.push(l.to_string());
            acct = self.epoch_account(number).await?.context("epoch account")?;
            self.event(
                epoch,
                clock,
                EventKind::EscrowBurned(EscrowBurned {
                    amount_atomic: acct.burned.to_string(),
                    tx_sig: Some(l.to_string()),
                }),
            );
        }
        match acct.status {
            EpochStatus::Resolved => {}
            EpochStatus::Aborted => {
                // Past its settle deadline before the outcome landed: refunds only.
                self.refund_epoch(epoch, clock).await?;
                return Ok(Settlement {
                    escrow_status: "refunded".into(),
                    ..none_settlement()
                });
            }
            s => bail!("epoch is {s:?} after post_outcome"),
        }

        // 2. Collect creator fees and record this epoch's share.
        let creator = self.keys.creator.pubkey();
        if !acct.fees_recorded {
            let (ixs, _) = self
                .bridge
                .instructions(
                    "pump.collect",
                    json!({"mint": self.bets.mint.to_string(), "creator": creator.to_string(),
                           "payer": self.keys.ops.pubkey().to_string()}),
                )
                .await?;
            let l = self
                .sender
                .send(
                    &ixs,
                    &self.keys.ops,
                    &[],
                    &[(self.keys.ops.pubkey(), SOL / 50), (creator, 0)],
                )
                .await?;
            sigs.push(l.signature.to_string());
            if let Some(sig) = self.unwrap_creator_wsol().await? {
                sigs.push(sig);
            }
            let baseline: u64 = self
                .kv(KV_BASELINE)
                .and_then(|v| v.parse().ok())
                .context("creator baseline")?;
            let others: u64 = self
                .unsplit()
                .iter()
                .filter(|(e, _)| **e != epoch.0)
                .map(|(_, l)| l)
                .sum();
            let collected =
                ledger::attributable(self.rpc.balance(&creator).await?, baseline, others);
            // Claimed for this epoch before record_fees lands (write-ahead).
            self.set_unsplit(epoch, Some(collected));
            self.event(
                epoch,
                clock,
                EventKind::FeesCollected(FeesCollected {
                    lamports: collected.to_string(),
                    tx_sig: Some(l.signature.to_string()),
                }),
            );
            let l = self
                .ops_send(&[self.bets.record_fees(number, collected)])
                .await?;
            sigs.push(l.to_string());
            acct = self.epoch_account(number).await?.context("epoch account")?;
        }

        // 3. Split: team share to the treasury, prize to the payout wallet.
        // Written ahead so a crash cannot send it twice. Until it lands, these
        // fees stay claimed by this epoch.
        let split_key = format!("chain:split:{}", epoch.0);
        let total = acct.team_lamports + acct.prize_lamports;
        let split_done = total == 0 || self.landed_or_pending(&split_key).await?;
        if !split_done {
            self.set_unsplit(epoch, Some(acct.fees_lamports));
        }
        // The agents' share of the team part goes to the funding wallet.
        let agents_lamports = match self.funding {
            Some(_) => agents_part(acct.team_lamports, self.cfg.cluster.fees.agents_bps),
            None => 0,
        };
        let treasury_lamports = acct.team_lamports - agents_lamports;
        if !split_done {
            let mut ixs = Vec::new();
            if treasury_lamports > 0 {
                ixs.push(programs::transfer(
                    &creator,
                    &self.treasury,
                    treasury_lamports,
                ));
            }
            if let (Some(f), true) = (self.funding, agents_lamports > 0) {
                ixs.push(programs::transfer(&creator, &f, agents_lamports));
            }
            if acct.prize_lamports > 0 {
                ixs.push(programs::transfer(
                    &creator,
                    &self.keys.payout.pubkey(),
                    acct.prize_lamports,
                ));
            }
            ixs.push(programs::memo(&format!(
                "jlbrk split {} {}",
                epoch.0, number
            )));
            let p = self
                .sender
                .prepare(
                    &ixs,
                    &self.keys.ops,
                    &[&self.keys.creator],
                    &[(creator, total), (self.keys.ops.pubkey(), SOL / 100)],
                )
                .await?;
            self.kv_put(&split_key, &p.signature.to_string());
            let l = self.sender.submit(&p).await?;
            sigs.push(l.signature.to_string());
            if let (Some(f), true) = (self.funding, agents_lamports > 0) {
                self.event(
                    epoch,
                    clock,
                    EventKind::AgentsShare(jlbrk_core::event::AgentsShare {
                        address: f.to_string(),
                        lamports: agents_lamports.to_string(),
                        bps: self.cfg.cluster.fees.agents_bps,
                        tx_sig: Some(l.signature.to_string()),
                    }),
                );
            }
            if treasury_lamports > 0 {
                self.event(
                    epoch,
                    clock,
                    EventKind::TreasuryPaid(TreasuryPaid {
                        address: self.treasury.to_string(),
                        lamports: treasury_lamports.to_string(),
                        reason: if acct.prize_lamports == 0 {
                            "team share and unclaimed prize"
                        } else {
                            "team share"
                        }
                        .into(),
                        tx_sig: Some(l.signature.to_string()),
                    }),
                );
            }
        }
        self.set_unsplit(epoch, None);

        // 4. Payout list, its hash on-chain, then one settle_bet per open Bet.
        let open = self.bets_of(number).await?;
        if !acct.payout_authorized {
            let rows: Vec<BetRow> = open
                .iter()
                .map(|b| BetRow {
                    wallet: b.wallet,
                    side: b.side,
                    units: b.units,
                })
                .collect();
            let (list, _) = ledger::payout_list(&rows, winner, acct.prize_lamports);
            let csv = ledger::payout_csv(&list, &epoch.0, &report.integrity.report_hash);
            let dir = self.cfg.data_dir().join("payouts");
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(format!("{}.csv", epoch.0)), &csv)?;
            let l = self
                .ops_send(&[self
                    .bets
                    .authorize_payout(number, ledger::payout_hash(&csv))])
                .await?;
            sigs.push(l.to_string());
            acct = self.epoch_account(number).await?.context("epoch account")?;
        }
        let winning_units = acct.units[winner.index()];
        let mut failed = 0;
        for b in &open {
            let share = if b.side == winner && winning_units > 0 {
                u64::try_from(
                    u128::from(acct.prize_lamports) * u128::from(b.units)
                        / u128::from(winning_units),
                )?
            } else {
                0
            };
            let res = self
                .sender
                .send(
                    &[self.bets.settle_bet(number, &self.keys.payout.pubkey(), b)],
                    &self.keys.payout,
                    &[],
                    &[(self.keys.payout.pubkey(), share + SOL / 500)],
                )
                .await;
            match res {
                Ok(l) => {
                    if share > 0 {
                        sigs.push(l.signature.to_string());
                        self.event(
                            epoch,
                            clock,
                            EventKind::PayoutPushed(PayoutPushed {
                                wallet: b.wallet.to_string(),
                                lamports: share.to_string(),
                                units: b.units,
                                tx_sig: Some(l.signature.to_string()),
                            }),
                        );
                    }
                }
                Err(e) => {
                    failed += 1;
                    self.event(
                        epoch,
                        clock,
                        EventKind::PayoutFailed(PayoutFailed {
                            wallet: b.wallet.to_string(),
                            lamports: share.to_string(),
                            error: short(&e),
                            will_retry: true,
                        }),
                    );
                }
            }
        }

        // 5. Dust to the treasury, once every Bet is settled.
        acct = self.epoch_account(number).await?.context("epoch account")?;
        let mut dust_sent = 0;
        let dust_key = format!("chain:dust:{}", epoch.0);
        let dust = acct.prize_lamports.saturating_sub(acct.paid_lamports);
        if acct.open_bets == 0 && dust > 0 && !self.landed_or_pending(&dust_key).await? {
            let ixs = [
                programs::transfer(&self.keys.payout.pubkey(), &self.treasury, dust),
                programs::memo(&format!("jlbrk dust {}", epoch.0)),
            ];
            let p = self
                .sender
                .prepare(
                    &ixs,
                    &self.keys.payout,
                    &[],
                    &[(self.keys.payout.pubkey(), dust + SOL / 500)],
                )
                .await?;
            self.kv_put(&dust_key, &p.signature.to_string());
            let l = self.sender.submit(&p).await?;
            dust_sent = dust;
            self.event(
                epoch,
                clock,
                EventKind::TreasuryPaid(TreasuryPaid {
                    address: self.treasury.to_string(),
                    lamports: dust.to_string(),
                    reason: "payout dust".into(),
                    tx_sig: Some(l.signature.to_string()),
                }),
            );
        }
        if acct.open_bets == 0
            && self.rpc.account(&self.bets.escrow(number)).await?.is_some()
            && let Ok(s) = self.ops_send(&[self.bets.close_escrow(number)]).await
        {
            sigs.push(s.to_string());
        }
        let paid_any = acct.paid_lamports > 0;
        Ok(Settlement {
            escrow_status: "burned".into(),
            creator_fees_sol_lamports: acct.fees_lamports.to_string(),
            treasury_sent_lamports: (acct.team_lamports + dust_sent).to_string(),
            payout_asset: "SOL".into(),
            payout_status: match (failed, paid_any) {
                (0, true) => "pushed",
                (0, false) => "none",
                (_, _) => "partial",
            }
            .into(),
            tx_sigs: sigs,
            settlement_hash: String::new(),
        })
    }

    /// Abort an epoch on-chain (if it was opened) and refund every bet.
    pub async fn refund_epoch(&self, epoch: &EpochId, clock: &EpochClock) -> Result<()> {
        let Some(number) = self.chain_number(epoch) else {
            return Ok(());
        };
        *self.current.lock().expect("market lock") = None;
        let Some(acct) = self.epoch_account(number).await? else {
            return Ok(());
        };
        let mut sigs = Vec::new();
        if matches!(acct.status, EpochStatus::Betting | EpochStatus::Live)
            && chrono::Utc::now().timestamp() < acct.settle_deadline
        {
            sigs.push(
                self.ops_send(&[self.bets.abort_epoch(number)])
                    .await?
                    .to_string(),
            );
        } else if acct.status == EpochStatus::Resolved {
            bail!("epoch {number} is resolved on-chain; it cannot be refunded");
        }
        let open = self.bets_of(number).await?;
        let mut amount = 0u64;
        for b in &open {
            let token = programs::associated_token_address(&b.wallet, &self.bets.mint, &TOKEN_2022);
            let ixs = [
                programs::create_ata_idempotent(
                    &self.keys.ops.pubkey(),
                    &b.wallet,
                    &self.bets.mint,
                    &TOKEN_2022,
                ),
                self.bets
                    .refund_bet(number, &self.keys.ops.pubkey(), b, &token),
            ];
            match self
                .sender
                .send(
                    &ixs,
                    &self.keys.ops,
                    &[],
                    &[(self.keys.ops.pubkey(), SOL / 100)],
                )
                .await
            {
                Ok(l) => {
                    amount += b.escrowed;
                    sigs.push(l.signature.to_string());
                }
                Err(e) => {
                    tracing::error!(wallet = %b.wallet, "refund failed, will retry on restart: {}", short(&e))
                }
            }
        }
        self.event(
            epoch,
            clock,
            EventKind::BetsRefunded(BetsRefunded {
                bets: open.len() as u64,
                amount_atomic: amount.to_string(),
                tx_sigs: sigs,
            }),
        );
        if self
            .epoch_account(number)
            .await?
            .is_some_and(|a| a.open_bets == 0)
            && self.rpc.account(&self.bets.escrow(number)).await?.is_some()
        {
            let _ = self.ops_send(&[self.bets.close_escrow(number)]).await;
        }
        Ok(())
    }

    async fn ops_send(&self, ixs: &[jlbrk_chain::Instruction]) -> Result<Signature> {
        Ok(self
            .sender
            .send(
                ixs,
                &self.keys.ops,
                &[],
                &[(self.keys.ops.pubkey(), SOL / 50)],
            )
            .await?
            .signature)
    }

    /// A write-ahead transaction recorded under `key`: true if it landed or
    /// may still land; false if it never will (safe to rebuild).
    async fn landed_or_pending(&self, key: &str) -> Result<bool> {
        let Some(sig) = self.kv(key).and_then(|s| Signature::from_str(&s).ok()) else {
            return Ok(false);
        };
        match self.rpc.signature_statuses(&[sig]).await?.first() {
            Some(Some(st)) if st.err.is_none() => {
                if st.confirmation == Some(Confirmation::Processed) {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                Ok(true)
            }
            Some(Some(_)) => Ok(false), // failed on-chain: rebuild
            // Unknown: a blockhash lives ~150 blocks (about a minute); give it
            // that long before treating it as expired.
            _ => {
                tokio::time::sleep(std::time::Duration::from_secs(75)).await;
                Ok(
                    matches!(self.rpc.signature_statuses(&[sig]).await?.first(), Some(Some(st)) if st.err.is_none()),
                )
            }
        }
    }
}

fn short(e: &dyn std::fmt::Display) -> String {
    let s = e.to_string();
    s.lines().next().unwrap_or("").chars().take(300).collect()
}

fn none_settlement() -> Settlement {
    Settlement {
        escrow_status: "none".into(),
        creator_fees_sol_lamports: "0".into(),
        treasury_sent_lamports: "0".into(),
        payout_asset: "SOL".into(),
        payout_status: "none".into(),
        tx_sigs: vec![],
        settlement_hash: String::new(),
    }
}

#[async_trait::async_trait]
impl Market for ChainMarket {
    async fn open(
        &self,
        epoch: &EpochId,
        clock: &EpochClock,
        _number: u64,
        betting_ms: u64,
        live_end_unix: i64,
    ) -> Result<MarketOpen, String> {
        let o = &self.cfg.cluster.oracle;
        let window_ms = i64::from(o.twap_window_secs) * 1_000;
        let min = (o.twap_window_secs / o.twap_interval_secs.max(1) / 2).max(3) as usize;
        // The first epoch after boot waits for the sampler to fill a window.
        let deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(window_ms as u64 + 15_000);
        let (p, twap) = loop {
            let end = chrono::Utc::now().timestamp_millis();
            let samples = self.sampler.window(end - window_ms, end);
            match twap::compute(&samples, end - window_ms, end, min) {
                Ok(t) => break t,
                Err(e) if std::time::Instant::now() > deadline => return Err(e),
                Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            }
        };
        let cfg_acct = self
            .rpc
            .account(&self.bets.config())
            .await
            .map_err(|e| e.to_string())?
            .ok_or("bets config missing")?;
        let number = bets::Config::decode(&cfg_acct.data)
            .map_err(|e| e.to_string())?
            .last_epoch
            + 1;
        let start = chrono::DateTime::parse_from_rfc3339(&twap.window_start)
            .map_err(|e| e.to_string())?
            .timestamp();
        let end = chrono::DateTime::parse_from_rfc3339(&twap.window_end)
            .map_err(|e| e.to_string())?
            .timestamp();
        let args = OpenEpochArgs {
            number,
            epoch_id: bets::epoch_id_bytes(&epoch.0),
            p_twap_usd_e18: p,
            twap_start: start,
            twap_end: end,
            twap_samples_hash: ledger::hex32(&twap.samples_hash).ok_or("samples hash")?,
            // A backstop only: close_betting, confirmed before the live phase,
            // is the real cutoff. Opening can take many seconds on a busy RPC,
            // and the slot window starts when open_epoch executes, so allow the
            // engine's window plus 90 s (slots are about 400 ms), capped by the
            // program at 600 slots.
            betting_slots: ((betting_ms + 90_000) / 400).clamp(1, 600),
            live_end_at: live_end_unix,
        };
        let sig = self
            .ops_send(&[self.bets.open_epoch(&args)])
            .await
            .map_err(|e| short(&e))?;
        self.kv_put(&kv_number(epoch), &number.to_string());
        let acct = self
            .epoch_account(number)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("epoch account missing")?;
        // The program and the API must agree to the atom (spec §9.4).
        let ours = jlbrk_fixed::escrow_atomic(
            (self.cfg.cluster.bets.min_buy_in_usd * 1e6).round() as u64,
            self.cfg.cluster.token.decimals,
            p,
        );
        if ours != Some(acct.escrow_per_unit) {
            return Err(format!(
                "escrow mismatch: program {} vs API {ours:?}",
                acct.escrow_per_unit
            ));
        }
        *self.current.lock().expect("market lock") = Some(Current {
            epoch: epoch.clone(),
            number,
            clock: *clock,
            escrow_per_unit: acct.escrow_per_unit,
            accepting: true,
        });
        Ok(MarketOpen {
            twap,
            escrow_atomic_per_unit: acct.escrow_per_unit,
            tx_sig: sig.to_string(),
        })
    }

    async fn close(
        &self,
        epoch: &EpochId,
        _number: u64,
        key_fingerprint: &str,
    ) -> Result<MarketClosed, String> {
        let number = self
            .chain_number(epoch)
            .ok_or("epoch was not opened on-chain")?;
        if let Some(c) = self.current.lock().expect("market lock").as_mut() {
            c.accepting = false;
        }
        let fp = ledger::hex32(key_fingerprint).ok_or("fingerprint is not 32 bytes of hex")?;
        let sig = self
            .ops_send(&[self.bets.close_betting(number, fp)])
            .await
            .map_err(|e| short(&e))?;
        let acct = self
            .epoch_account(number)
            .await
            .map_err(|e| e.to_string())?
            .ok_or("epoch account missing")?;
        let bets = self.bets_of(number).await.map_err(|e| e.to_string())?;
        let mut wallets: Vec<String> = bets.iter().map(|b| b.wallet.to_string()).collect();
        wallets.dedup();
        Ok(MarketClosed {
            units_attacker: acct.units[0],
            units_defender: acct.units[1],
            wallets: wallets.len() as u64,
            tx_sig: sig.to_string(),
        })
    }
}

struct ChainPrice(Arc<ChainMarket>);

#[async_trait::async_trait]
impl PriceSource for ChainPrice {
    async fn sample(&self) -> Result<Sample, String> {
        let m = &self.0;
        let r: Reserves = serde_json::from_value(
            m.bridge
                .call("pump.price", json!({"mint": m.bets.mint.to_string()}))
                .await
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let sol = m.sol_usd_e8().await.map_err(|e| short(&e))?;
        let price = r.price_usd_e18(sol).ok_or("price overflow")?;
        Ok(Sample {
            at_ms: chrono::Utc::now().timestamp_millis(),
            slot: r.slot,
            price_usd_e18: price,
            sol_usd_e8: sol,
            source: r.source,
        })
    }
}

#[cfg(test)]
mod agents_share_tests {
    use super::agents_part;

    #[test]
    fn the_agents_share_is_a_bounded_part_of_the_team_share() {
        assert_eq!(agents_part(1_000_000, 2_000), 200_000);
        assert_eq!(agents_part(1_000_000, 0), 0);
        assert_eq!(agents_part(1_000_000, 10_000), 1_000_000);
        // Never more than the team share, whatever the config says.
        assert_eq!(agents_part(1_000_000, u16::MAX), 1_000_000);
        assert_eq!(agents_part(3, 5_000), 1);
    }
}
