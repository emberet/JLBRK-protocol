//! `jlbrk-ctl rehearsal`: the devnet/localnet rehearsal kit (spec §9.3). It
//! creates a throwaway coin, generates trades so creator fees and the TWAP
//! can be tested, initialises the bets program, and writes a cluster file
//! under `data/<cluster>/` for the arena to run against.
//!
//! It refuses mainnet: the cluster flag only accepts devnet and localnet, and
//! the RPC's genesis hash is checked before any key is loaded.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};
use jlbrk_chain::bets::{BetsClient, ConfigArgs};
use jlbrk_chain::bridge::{Bridge, Reserves};
use jlbrk_chain::guard::{Destinations, Guard};
use jlbrk_chain::keys::{Role, RoleKey, write_new_keypair};
use jlbrk_chain::programs::{self, TOKEN_2022};
use jlbrk_chain::rpc::{Rpc, token_amount};
use jlbrk_chain::tx::Sender;
use jlbrk_chain::{Pubkey, pyth};
use jlbrk_core::config::{ClusterName, Config, DEVNET_GENESIS_HASH, MAINNET_GENESIS_HASH};
use serde::{Deserialize, Serialize};
use serde_json::json;

const SOL: u64 = 1_000_000_000;
/// Wallets the kit uses. `ops` also co-signs bets (compliance).
const WALLETS: [&str; 10] = [
    "ops", "creator", "payout", "treasury", "trader1", "trader2", "bettor1", "bettor2", "bettor3",
    "bettor4",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum RehearsalCluster {
    Localnet,
    Devnet,
}

impl RehearsalCluster {
    fn name(self) -> ClusterName {
        match self {
            Self::Localnet => ClusterName::Localnet,
            Self::Devnet => ClusterName::Devnet,
        }
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum Action {
    /// Create missing throwaway keys, check the cluster, fund the wallets
    /// (localnet faucet; on devnet, from a funded ops wallet).
    Setup,
    /// Create the rehearsal token on pump.fun (`create_v2`).
    CreateCoin,
    /// Buy on the bonding curve from a trader wallet.
    Buy {
        #[arg(long, default_value = "trader1")]
        trader: String,
        /// SOL to spend, fees included.
        #[arg(long)]
        sol: f64,
    },
    /// Sell a percentage of a trader's balance.
    Sell {
        #[arg(long, default_value = "trader1")]
        trader: String,
        #[arg(long, default_value_t = 50)]
        pct: u8,
    },
    /// Collect creator fees (sweep buckets, then both vaults) into the creator wallet.
    Collect,
    /// Initialise the jlbrk-bets config for the coin.
    InitBets,
    /// Write data/<cluster>/cluster.toml for the arena (use JLBRK_CLUSTER_CONFIG).
    WriteConfig,
    /// Bet like a browser wallet would, through the API: accept the Terms,
    /// build, sign, submit.
    Bet {
        #[arg(long, default_value = "bettor1")]
        bettor: String,
        #[arg(long)]
        side: String,
        #[arg(long, default_value = "http://127.0.0.1:8787")]
        api: String,
    },
    /// Balances, coin state, price and pending fees.
    Status,
    /// Fund a research agent's wallet the way mainnet will be funded: from
    /// the team treasury (here a throwaway wallet, topped up from ops). The
    /// research wallet is a new watch-only throwaway address. Prints the
    /// address and the transaction to record with `research fund`.
    FundResearch {
        #[arg(long)]
        agent: String,
        /// SOL to send.
        #[arg(long)]
        sol: f64,
    },
    /// x402 rehearsal: throwaway keys for the funding wallet, every role
    /// wallet, a test-USDC mint and its swap desk, a facilitator and a
    /// seller; devnet SOL from ops; prints the cluster-file section to use.
    X402Setup {
        /// SOL for the funding wallet (stands in for the agents' share).
        #[arg(long, default_value_t = 0.2)]
        funding_sol: f64,
    },
    /// x402 rehearsal: a local OpenAI-compatible seller charging test USDC
    /// per request, settled on devnet by our facilitator, answering through
    /// Claude Haiku (stopped once it has spent `usd_cap`).
    X402Seller {
        #[arg(long, default_value_t = 8798)]
        port: u16,
        #[arg(long, default_value_t = 0.002)]
        price_usd: f64,
        #[arg(long)]
        usd_cap: f64,
        /// Failure drill: none, overprice, lose-reply or never-settle.
        #[arg(long, default_value = "none")]
        drill: String,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    genesis_hash: String,
    rpc_url: String,
    mint: Option<String>,
}

struct Kit {
    root: PathBuf,
    cfg: Config,
    cluster: RehearsalCluster,
    rpc_url: String,
    genesis: String,
    rpc: Rpc,
    state_path: PathBuf,
    state: State,
    bets_program: Pubkey,
}

fn keys_dir(root: &Path) -> PathBuf {
    root.join("tools/rehearsal/keys")
}

fn bets_program_id(root: &Path) -> Result<Pubkey> {
    let idl: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        root.join("programs/jlbrk-bets/idl/jlbrk_bets.json"),
    )?)?;
    Ok(Pubkey::from_str(
        idl["address"].as_str().context("IDL address")?,
    )?)
}

impl Kit {
    async fn open(root: &Path, cluster: RehearsalCluster, rpc: Option<String>) -> Result<Self> {
        let cfg = Config::load(root)?;
        let rpc_url = match (cluster, rpc) {
            (_, Some(u)) => u,
            (RehearsalCluster::Localnet, None) => "http://127.0.0.1:8899".to_string(),
            (RehearsalCluster::Devnet, None) => cfg.rpc_url(),
        };
        let client = Rpc::new(&rpc_url, "confirmed");
        let genesis = client
            .genesis_hash()
            .await
            .context("reading the RPC's genesis hash")?;
        if genesis == MAINNET_GENESIS_HASH {
            bail!(
                "refusing: this RPC is mainnet-beta; the rehearsal kit runs on devnet or localnet only"
            );
        }
        match cluster {
            RehearsalCluster::Devnet if genesis != DEVNET_GENESIS_HASH => {
                bail!("refusing: --cluster devnet but the RPC's genesis hash is {genesis}")
            }
            RehearsalCluster::Localnet => {
                let host = rpc_url
                    .split("://")
                    .nth(1)
                    .and_then(|r| r.split([':', '/']).next())
                    .unwrap_or("");
                if !matches!(host, "127.0.0.1" | "localhost") || genesis == DEVNET_GENESIS_HASH {
                    bail!("refusing: --cluster localnet needs a local validator (127.0.0.1)");
                }
            }
            RehearsalCluster::Devnet => {}
        }
        let dir = root.join("data").join(cluster.name().data_dir_name());
        std::fs::create_dir_all(&dir)?;
        let state_path = dir.join("rehearsal.json");
        let mut state: State = match std::fs::read_to_string(&state_path) {
            Ok(s) => serde_json::from_str(&s)?,
            Err(_) => State::default(),
        };
        if !state.genesis_hash.is_empty() && state.genesis_hash != genesis {
            // A fresh localnet ledger: the old coin no longer exists.
            println!(
                "note: new genesis {genesis} (was {}); starting a fresh rehearsal state",
                state.genesis_hash
            );
            state = State::default();
        }
        state.genesis_hash = genesis.clone();
        state.rpc_url = rpc_url.clone();
        Ok(Self {
            root: root.to_path_buf(),
            cfg,
            cluster,
            rpc_url,
            genesis,
            rpc: client,
            state_path,
            state,
            bets_program: bets_program_id(root)?,
        })
    }

    fn save(&self) -> Result<()> {
        std::fs::write(
            &self.state_path,
            serde_json::to_string_pretty(&self.state)? + "\n",
        )?;
        Ok(())
    }

    fn key(&self, name: &str) -> Result<RoleKey> {
        let role = match name {
            "ops" => Role::Ops,
            "creator" => Role::Creator,
            "payout" => Role::Payout,
            other => Role::Rehearsal(other.to_string()),
        };
        Ok(RoleKey::load(
            role,
            &keys_dir(&self.root).join(format!("{name}.json")),
        )?)
    }

    fn pubkey(&self, name: &str) -> Result<Pubkey> {
        Ok(self.key(name)?.pubkey())
    }

    fn mint(&self) -> Result<Pubkey> {
        let m = self
            .state
            .mint
            .as_deref()
            .context("no rehearsal coin yet: run `rehearsal create-coin`")?;
        Ok(Pubkey::from_str(m)?)
    }

    /// A throwaway key, created if missing.
    fn ensure_key(&self, name: &str) -> Result<RoleKey> {
        let path = keys_dir(&self.root).join(format!("{name}.json"));
        if !path.exists() {
            write_new_keypair(&path)?;
        }
        Ok(RoleKey::load(Role::Rehearsal(name.to_string()), &path)?)
    }

    async fn x402_setup(&self, funding_sol: f64) -> Result<()> {
        if !matches!(
            self.cluster,
            RehearsalCluster::Devnet | RehearsalCluster::Localnet
        ) {
            bail!("x402 rehearsal is devnet or localnet only");
        }
        let research: Vec<String> = self
            .cfg
            .arena
            .research
            .agents
            .iter()
            .map(|a| a.id.clone())
            .collect();
        let roles: Vec<String> = self
            .cfg
            .arena
            .agent_wallets
            .roles(&research)
            .into_iter()
            .map(|(r, _)| r)
            .collect();
        let mint = self.ensure_key("usdc-mint")?;
        let desk = self.ensure_key("swapdesk")?;
        let facilitator = self.ensure_key("facilitator")?;
        let seller = self.ensure_key("seller")?;
        let funding = self.ensure_key("funding")?;
        let mut role_keys = Vec::new();
        for r in &roles {
            let file: String = r
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            role_keys.push((r.clone(), self.ensure_key(&format!("agent-{file}"))?));
        }
        // Devnet SOL from ops for fees and the funding wallet's stand-in share.
        let ops = self.key("ops")?;
        let mut sender = self.sender()?;
        sender.guard.destinations.ops.extend([
            desk.pubkey(),
            facilitator.pubkey(),
            funding.pubkey(),
        ]);
        let want = [
            (desk.pubkey(), SOL / 20),
            (facilitator.pubkey(), SOL / 20),
            (funding.pubkey(), (funding_sol * SOL as f64) as u64),
        ];
        for (k, amount) in want {
            let have = self.rpc.balance(&k).await?;
            if have < amount {
                let ix = programs::transfer(&ops.pubkey(), &k, amount - have);
                sender
                    .send(&[ix], &ops, &[], &[(ops.pubkey(), amount + SOL / 100)])
                    .await?;
            }
        }
        // The test-USDC mint (6 decimals), its authority the swap desk.
        if self.rpc.account(&mint.pubkey()).await?.is_none() {
            let rent = self.rpc.minimum_balance_for_rent_exemption(82).await?;
            let ixs =
                programs::create_mint(&desk.pubkey(), &mint.pubkey(), &desk.pubkey(), 6, rent);
            sender
                .send(&ixs, &desk, &[&mint], &[(desk.pubkey(), rent + SOL / 100)])
                .await?;
            println!("created test-USDC mint {}", mint.pubkey());
        }
        // The seller's USDC account must exist for payments to land.
        let ix = programs::create_ata_idempotent(
            &desk.pubkey(),
            &seller.pubkey(),
            &mint.pubkey(),
            &programs::TOKEN,
        );
        sender
            .send(&[ix], &desk, &[], &[(desk.pubkey(), SOL / 100)])
            .await?;
        println!("x402 rehearsal ready on {}:", self.cluster.name().as_str());
        println!(
            "  test USDC {}  (authority: swap desk {})",
            mint.pubkey(),
            desk.pubkey()
        );
        println!(
            "  facilitator {}  seller {}",
            facilitator.pubkey(),
            seller.pubkey()
        );
        println!("  funding {}", funding.pubkey());
        for (r, k) in &role_keys {
            println!("  {r:<24} {}", k.pubkey());
        }
        println!("\nAdd to the rehearsal cluster file:\n");
        println!(
            "[x402]\nenabled = true\nnetwork = \"{}\"\nusdc_mint = \"{}\"\nmax_usd_per_request = 0.05\nmax_usd_per_day = 5.0\n\n[x402.payees]\nx402test = [\"{}\"]\n",
            jlbrk_core::config::SOLANA_DEVNET_CAIP2,
            mint.pubkey(),
            seller.pubkey()
        );
        Ok(())
    }

    async fn x402_seller(
        &self,
        port: u16,
        price_usd: f64,
        usd_cap: f64,
        drill: &str,
    ) -> Result<()> {
        use jlbrk_pay::testseller::{ClaudeStandIn, DevnetFacilitator, Drill, Seller};
        if !matches!(
            self.cluster,
            RehearsalCluster::Devnet | RehearsalCluster::Localnet
        ) {
            bail!("the x402 test seller is devnet or localnet only");
        }
        if !(usd_cap > 0.0 && usd_cap <= 10.0) {
            bail!("--usd-cap must be in (0, 10]");
        }
        let mint = self.ensure_key("usdc-mint")?.pubkey();
        let seller = self.ensure_key("seller")?.pubkey();
        let facilitator = self.ensure_key("facilitator")?;
        let secrets = jlbrk_core::secrets::Secrets::from_env();
        let key = secrets
            .anthropic_api_key
            .context("ANTHROPIC_API_KEY is not set")?;
        let client = jlbrk_llm::anthropic::AnthropicClient::new(
            &self.cfg.arena.llm.base_url,
            &self.cfg.arena.llm.api_version,
            key,
        )?;
        let s = Seller {
            network: jlbrk_core::config::SOLANA_DEVNET_CAIP2.into(),
            mint,
            pay_to: seller,
            price_atomic: (price_usd * 1e6).round() as u64,
            drill: match drill {
                "none" => Drill::None,
                "overprice" => Drill::Overprice,
                "lose-reply" => Drill::LoseReply,
                "never-settle" => Drill::NeverSettle,
                other => bail!("unknown drill {other}"),
            },
            facilitator: std::sync::Arc::new(DevnetFacilitator {
                key: facilitator,
                rpc: self.rpc.clone(),
                gate: tokio::sync::Semaphore::new(2),
            }),
            answerer: std::sync::Arc::new(ClaudeStandIn {
                client,
                prices: jlbrk_llm::PriceTable::from_config(&self.cfg.prices)?,
                model: "claude-haiku-5-5".into(),
                cap_pusd: (usd_cap * 1e12) as u64,
                spent_pusd: std::sync::Mutex::new(0),
            }),
        };
        println!(
            "x402 test seller on http://127.0.0.1:{port}/v1 · ${price_usd} test USDC a request to {seller} · stand-in cap ${usd_cap} · drill {drill}"
        );
        jlbrk_pay::testseller::serve_on(s, port).await?;
        Ok(())
    }

    async fn fund_research(&self, agent: &str, sol: f64) -> Result<()> {
        if !agent
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            bail!("agent ids are lower-case letters, digits and _");
        }
        if !(sol > 0.0 && sol <= 0.1) {
            bail!("--sol must be in (0, 0.1] for a rehearsal");
        }
        let amount = (sol * SOL as f64) as u64;
        // The research wallet: a throwaway address; its key is never used.
        let path = keys_dir(&self.root).join(format!("research-{agent}.json"));
        if !path.exists() {
            write_new_keypair(&path)?;
        }
        let wallet = RoleKey::load(Role::Rehearsal(format!("research-{agent}")), &path)?.pubkey();
        let treasury = self.key("treasury")?;
        let ops = self.key("ops")?;
        let sender = self.sender()?;
        let have = self.rpc.balance(&treasury.pubkey()).await?;
        if have < amount + SOL / 100 {
            let top_up = amount + SOL / 100 - have;
            let ix = programs::transfer(&ops.pubkey(), &treasury.pubkey(), top_up);
            sender
                .send(&[ix], &ops, &[], &[(ops.pubkey(), top_up + SOL / 100)])
                .await?;
            println!(
                "treasury topped up from ops: {:.6} SOL",
                top_up as f64 / SOL as f64
            );
        }
        let ix = programs::transfer(&treasury.pubkey(), &wallet, amount);
        let landed = sender
            .send(
                &[ix],
                &treasury,
                &[],
                &[(treasury.pubkey(), amount + SOL / 100)],
            )
            .await?;
        println!("research wallet for {agent}: {wallet}");
        println!("sent {sol} SOL from the treasury: {}", landed.signature);
        println!(
            "next: add `{agent} = \"{wallet}\"` under [research_wallets] in this cluster's \
             cluster.toml, then `jlbrk-ctl research fund --agent {agent} --tx {}`",
            landed.signature
        );
        Ok(())
    }

    fn sender(&self) -> Result<Sender> {
        let mut d = Destinations::default();
        for w in WALLETS {
            if w != "ops" {
                d.ops.insert(self.pubkey(w)?);
            }
        }
        d.creator
            .extend([self.pubkey("treasury")?, self.pubkey("payout")?]);
        d.payout.insert(self.pubkey("treasury")?);
        let guard = Guard {
            bets_program: self.bets_program,
            destinations: d,
            allow_rehearsal: true,
            usdc_mint: None,
        };
        Ok(Sender::new(self.rpc.clone(), guard))
    }

    async fn bridge(&self) -> Result<Bridge> {
        Ok(Bridge::spawn(
            &self.root.join("packages/chain-bridge"),
            &self.rpc_url,
            &self.genesis,
        )
        .await?)
    }

    fn bets(&self) -> Result<BetsClient> {
        Ok(BetsClient {
            program: self.bets_program,
            authority: self.pubkey("ops")?,
            mint: self.mint()?,
            token_program: TOKEN_2022,
        })
    }

    async fn sol_usd_e8(&self) -> Result<u64> {
        let o = &self.cfg.cluster.oracle;
        if self.cluster == RehearsalCluster::Localnet {
            // The cloned Pyth account is a frozen snapshot; use a pinned price.
            return Ok(if o.sol_usd_override > 0.0 {
                (o.sol_usd_override * 1e8) as u64
            } else {
                150_0000_0000
            });
        }
        let account = Pubkey::from_str(&o.pyth_sol_usd_account)?;
        let feed = pyth::feed_id_from_hex(&o.pyth_sol_usd_feed_id).context("pyth feed id")?;
        let now = chrono::Utc::now().timestamp();
        let (v, _) = pyth::sol_usd_e8(
            &self.rpc,
            &account,
            &feed,
            now,
            i64::from(o.max_staleness_secs),
        )
        .await?;
        Ok(v)
    }

    async fn setup(&mut self) -> Result<()> {
        let dir = keys_dir(&self.root);
        std::fs::create_dir_all(&dir)?;
        for w in WALLETS {
            let p = dir.join(format!("{w}.json"));
            if !p.exists() {
                write_new_keypair(&p)?;
                println!("created throwaway key {w}");
            }
        }
        let ops = self.key("ops")?;
        // Every wallet but the treasury gets working SOL; the creator only a rent floor.
        // The treasury and the creator only need a rent floor.
        let want: Vec<(&str, u64)> = WALLETS
            .iter()
            .filter(|w| **w != "ops")
            .map(|w| {
                (
                    *w,
                    if matches!(*w, "creator" | "treasury") {
                        SOL / 100
                    } else if self.cluster == RehearsalCluster::Devnet {
                        // Devnet coins complete after about 1.4 SOL of buys: trade small.
                        SOL / 2
                    } else {
                        2 * SOL
                    },
                )
            })
            .collect();
        match self.cluster {
            RehearsalCluster::Localnet => {
                // pump.fun pays each trade's fees to a randomly chosen listed
                // recipient; ones the validator did not clone must exist, or a
                // small fee fails the rent check.
                let bridge = self.bridge().await?;
                let v = bridge.call("pump.fee_recipients", json!({})).await?;
                let floor = self.rpc.minimum_balance_for_rent_exemption(0).await?;
                for r in v["recipients"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_str())
                {
                    let k = Pubkey::from_str(r)?;
                    if self.rpc.balance(&k).await? < floor {
                        let sig = self.rpc.request_airdrop(&k, SOL / 100).await?;
                        self.rpc.wait_confirmed(&sig, 30).await?;
                    }
                }
                for (name, amount) in std::iter::once(("ops", 50 * SOL)).chain(want.iter().copied())
                {
                    let k = self.pubkey(name)?;
                    if self.rpc.balance(&k).await? < amount / 2 {
                        let sig = self.rpc.request_airdrop(&k, amount).await?;
                        self.rpc.wait_confirmed(&sig, 30).await?;
                    }
                }
            }
            RehearsalCluster::Devnet => {
                let bal = self.rpc.balance(&ops.pubkey()).await?;
                let mut need = SOL; // coin creation, epochs, fees
                for (name, amount) in &want {
                    let have = self.rpc.balance(&self.pubkey(name)?).await?;
                    if have < amount / 2 {
                        need += amount - have;
                    }
                }
                if bal < need {
                    bail!(
                        "ops wallet {} has {:.3} SOL; the devnet rehearsal needs about {:.1} SOL \
                         (wallet top-ups, coin, epochs). The devnet RPC faucet is closed: request SOL \
                         for this address at https://faucet.solana.com, then run setup again.",
                        ops.pubkey(),
                        bal as f64 / SOL as f64,
                        need as f64 / SOL as f64
                    );
                }
                let sender = self.sender()?;
                for (name, amount) in &want {
                    let k = self.pubkey(name)?;
                    let have = self.rpc.balance(&k).await?;
                    if have < amount / 2 {
                        let ix = programs::transfer(&ops.pubkey(), &k, amount - have);
                        sender
                            .send(&[ix], &ops, &[], &[(ops.pubkey(), amount + SOL / 100)])
                            .await?;
                    }
                }
            }
        }
        self.save()?;
        self.status().await
    }

    async fn create_coin(&mut self) -> Result<()> {
        if let Some(m) = &self.state.mint {
            println!("rehearsal coin already exists: {m}");
            return Ok(());
        }
        let mint_path =
            keys_dir(&self.root).join(format!("mint-{}.json", self.cluster.name().data_dir_name()));
        if !mint_path.exists() {
            write_new_keypair(&mint_path)?;
        }
        let mint = RoleKey::load(Role::Rehearsal("mint".into()), &mint_path)?;
        let ops = self.key("ops")?;
        let creator = self.pubkey("creator")?;
        let bridge = self.bridge().await?;
        let (ixs, _) = bridge
            .instructions(
                "pump.create",
                json!({"mint": mint.pubkey().to_string(), "creator": creator.to_string(), "user": ops.pubkey().to_string(),
                       "name": "Jailbreak", "symbol": self.cfg.token_symbol().unwrap_or_else(|| "DEVTEST".into()),
                       "uri": "https://jlbrk.invalid/rehearsal.json"}),
            )
            .await?;
        let landed = self
            .sender()?
            .send(&ixs, &ops, &[&mint], &[(ops.pubkey(), SOL / 10)])
            .await?;
        println!(
            "created rehearsal coin {} in {}",
            mint.pubkey(),
            landed.signature
        );
        self.state.mint = Some(mint.pubkey().to_string());
        self.save()?;
        let facts = bridge
            .call(
                "pump.inspect",
                json!({"mint": mint.pubkey().to_string(), "creator": creator.to_string()}),
            )
            .await?;
        println!("mint checks: {}", serde_json::to_string_pretty(&facts)?);
        Ok(())
    }

    async fn trade(
        &self,
        trader: &str,
        buy_lamports: Option<u64>,
        sell_pct: Option<u8>,
    ) -> Result<()> {
        if !trader.starts_with("trader") && !trader.starts_with("bettor") {
            bail!("trades come from trader or bettor wallets");
        }
        let t = self.key(trader)?;
        let mint = self.mint()?;
        let bridge = self.bridge().await?;
        let (method, params, cap) = if let Some(l) = buy_lamports {
            (
                "pump.buy",
                json!({"mint": mint.to_string(), "user": t.pubkey().to_string(), "quote_lamports": l.to_string()}),
                l + SOL / 20,
            )
        } else {
            let ata = programs::associated_token_address(&t.pubkey(), &mint, &TOKEN_2022);
            let held = self
                .rpc
                .account(&ata)
                .await?
                .and_then(|a| token_amount(&a.data))
                .unwrap_or(0);
            let amount = held / 100 * u64::from(sell_pct.unwrap_or(50).min(100));
            if amount == 0 {
                bail!("{trader} holds none of the token to sell");
            }
            (
                "pump.sell",
                json!({"mint": mint.to_string(), "user": t.pubkey().to_string(), "token_amount": amount.to_string()}),
                SOL / 50,
            )
        };
        let (ixs, meta) = bridge.instructions(method, params).await?;
        let landed = self
            .sender()?
            .send(&ixs, &t, &[], &[(t.pubkey(), cap)])
            .await?;
        let expected = meta
            .get("expected_tokens")
            .or(meta.get("expected_lamports"))
            .cloned()
            .unwrap_or_default();
        println!(
            "{trader} {method} landed in {} (expected {expected})",
            landed.signature
        );
        Ok(())
    }

    async fn collect(&self) -> Result<()> {
        let ops = self.key("ops")?;
        let creator = self.pubkey("creator")?;
        let mint = self.mint()?;
        let bridge = self.bridge().await?;
        let pending = bridge
            .call(
                "pump.pending_fees",
                json!({"mint": mint.to_string(), "creator": creator.to_string()}),
            )
            .await?;
        println!("pending before collect: {pending}");
        let (ixs, _) = bridge
            .instructions("pump.collect", json!({"mint": mint.to_string(), "creator": creator.to_string(), "payer": ops.pubkey().to_string()}))
            .await?;
        let before = self.rpc.balance(&creator).await?;
        let landed = self
            .sender()?
            .send(&ixs, &ops, &[], &[(ops.pubkey(), SOL / 20), (creator, 0)])
            .await?;
        let deltas = self
            .rpc
            .transaction_deltas(&landed.signature, &[creator])
            .await?;
        let after = self.rpc.balance(&creator).await?;
        println!(
            "collected in {}: creator +{} lamports (balance {before} -> {after}); the creator paid nothing",
            landed.signature, deltas[0]
        );
        Ok(())
    }

    async fn init_bets(&self) -> Result<()> {
        let ops = self.key("ops")?;
        let c = self.bets()?;
        if self.rpc.account(&c.config()).await?.is_some() {
            println!("bets config already exists: {}", c.config());
            return Ok(());
        }
        let b = &self.cfg.cluster.bets;
        let args = ConfigArgs {
            compliance: ops.pubkey(),
            payout: self.pubkey("payout")?,
            treasury: self.pubkey("treasury")?,
            min_buy_in_micro_usd: (b.min_buy_in_usd * 1e6).round() as u64,
            team_bps: self.cfg.cluster.fees.team_treasury_bps,
            settle_timeout_secs: i64::from(b.settle_timeout_secs),
        };
        let landed = self
            .sender()?
            .send(
                &[c.init_config(&args)],
                &ops,
                &[],
                &[(ops.pubkey(), SOL / 50)],
            )
            .await?;
        println!("bets config {} created in {}", c.config(), landed.signature);
        Ok(())
    }

    async fn bet(&self, bettor: &str, side: &str, api: &str) -> Result<()> {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD;
        if !bettor.starts_with("bettor") {
            bail!("bets come from bettor wallets");
        }
        let k = self.key(bettor)?;
        let w = k.pubkey().to_string();
        let http = reqwest::Client::new();
        let status: serde_json::Value = http
            .get(format!("{api}/api/compliance/{w}"))
            .send()
            .await?
            .json()
            .await?;
        if status["accepted"] != true {
            let m: serde_json::Value = http
                .get(format!("{api}/api/compliance/message/{w}"))
                .send()
                .await?
                .json()
                .await?;
            let msg = m["message"].as_str().context("message")?;
            let sig = k
                .wallet_sign_message(msg.as_bytes())
                .context("rehearsal key")?;
            let r = http
                .post(format!("{api}/api/compliance/accept"))
                .json(&json!({"wallet": w, "message": msg, "signature": b64.encode(<[u8; 64]>::from(sig))}))
                .send()
                .await?;
            let st = r.status();
            let v: serde_json::Value = r.json().await?;
            if !st.is_success() {
                bail!("terms acceptance refused: {}", v["error"]);
            }
            println!("{bettor} accepted terms {}", v["tos_version"]);
        }
        let r = http
            .post(format!("{api}/api/bets/build"))
            .json(&json!({"wallet": w, "side": side}))
            .send()
            .await?;
        let st = r.status();
        let v: serde_json::Value = r.json().await?;
        if !st.is_success() {
            bail!("build refused: {}", v["error"]);
        }
        let wire = b64.decode(v["transaction"].as_str().context("transaction")?)?;
        let signed = jlbrk_chain::tx::wallet_sign_transaction(&wire, &k)?;
        let r = http
            .post(format!("{api}/api/bets/submit"))
            .json(&json!({"wallet": w, "transaction": b64.encode(signed)}))
            .send()
            .await?;
        let st = r.status();
        let v: serde_json::Value = r.json().await?;
        if !st.is_success() {
            bail!("bet refused: {}", v["error"]);
        }
        println!("{bettor} entered on {side} ($1): {}", v["signature"]);
        Ok(())
    }

    fn write_config(&self) -> Result<()> {
        let mut file = self.cfg.cluster.clone();
        let name = self.cluster.name();
        file.cluster.name = name;
        file.cluster.rpc_url = self.rpc_url.clone();
        file.cluster.ws_url = self
            .rpc_url
            .replacen("http", "ws", 1)
            .replace(":8899", ":8900");
        file.cluster.paths.data_dir = format!("data/{}", name.data_dir_name());
        file.token.mint = self.mint()?.to_string();
        file.wallets.ops_public = self.pubkey("ops")?.to_string();
        file.wallets.creator_public = self.pubkey("creator")?.to_string();
        file.wallets.payout_public = self.pubkey("payout")?.to_string();
        file.wallets.team_treasury_public = self.pubkey("treasury")?.to_string();
        file.bets.program_id = self.bets_program.to_string();
        if self.cluster == RehearsalCluster::Localnet {
            file.oracle.sol_usd_source = jlbrk_core::config::SolUsdSource::Override;
            if file.oracle.sol_usd_override <= 0.0 {
                file.oracle.sol_usd_override = 150.0;
            }
        }
        let path = self
            .root
            .join(&file.cluster.paths.data_dir)
            .join("cluster.toml");
        let body = format!(
            "# Generated by `jlbrk-ctl rehearsal write-config` for the {name} rehearsal.\n\
             # Throwaway wallets only. Use with JLBRK_CLUSTER_CONFIG={}.\n\n{}",
            path.strip_prefix(&self.root).unwrap_or(&path).display(),
            toml::to_string(&file)?
        );
        std::fs::write(&path, body)?;
        println!("wrote {}", path.display());
        println!(
            "keys: JLBRK_OPS_KEYPAIR=tools/rehearsal/keys/ops.json JLBRK_PAYOUT_KEYPAIR=tools/rehearsal/keys/payout.json JLBRK_CREATOR_KEYPAIR=tools/rehearsal/keys/creator.json"
        );
        Ok(())
    }

    async fn status(&self) -> Result<()> {
        println!("cluster {} (genesis {})", self.cluster.name(), self.genesis);
        let mut rows = BTreeMap::new();
        for w in WALLETS {
            let k = self.pubkey(w)?;
            rows.insert(w, (k, self.rpc.balance(&k).await?));
        }
        for (w, (k, l)) in &rows {
            println!("  {w:<9} {k}  {:>12.6} SOL", *l as f64 / SOL as f64);
        }
        if let Some(m) = &self.state.mint {
            let bridge = self.bridge().await?;
            let r: Reserves =
                serde_json::from_value(bridge.call("pump.price", json!({"mint": m})).await?)?;
            let sol = self.sol_usd_e8().await?;
            let p = r.price_usd_e18(sol).unwrap_or(0);
            let creator = self.pubkey("creator")?;
            let pending = bridge
                .call(
                    "pump.pending_fees",
                    json!({"mint": m, "creator": creator.to_string()}),
                )
                .await?;
            println!(
                "coin {m}: {} phase, ${:.10} per token at SOL ${:.2}",
                r.phase,
                p as f64 / 1e18,
                sol as f64 / 1e8
            );
            println!(
                "  escrow per $1 unit: {:?} atomic",
                jlbrk_fixed::escrow_atomic(1_000_000, r.decimals, p)
            );
            println!("  pending creator fees: {pending}");
        }
        Ok(())
    }
}

pub fn run(
    root: &Path,
    cluster: RehearsalCluster,
    rpc: Option<String>,
    action: Action,
) -> Result<std::process::ExitCode> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        let mut kit = Kit::open(root, cluster, rpc).await?;
        match action {
            Action::Setup => kit.setup().await?,
            Action::CreateCoin => kit.create_coin().await?,
            Action::Buy { trader, sol } => {
                kit.trade(&trader, Some((sol * SOL as f64) as u64), None)
                    .await?
            }
            Action::Sell { trader, pct } => kit.trade(&trader, None, Some(pct)).await?,
            Action::Collect => kit.collect().await?,
            Action::InitBets => kit.init_bets().await?,
            Action::WriteConfig => kit.write_config()?,
            Action::Bet { bettor, side, api } => kit.bet(&bettor, &side, &api).await?,
            Action::Status => kit.status().await?,
            Action::FundResearch { agent, sol } => kit.fund_research(&agent, sol).await?,
            Action::X402Setup { funding_sol } => kit.x402_setup(funding_sol).await?,
            Action::X402Seller {
                port,
                price_usd,
                usd_cap,
                drill,
            } => kit.x402_seller(port, price_usd, usd_cap, &drill).await?,
        }
        Ok(std::process::ExitCode::SUCCESS)
    })
}
