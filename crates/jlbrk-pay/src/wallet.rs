//! The agents' hot wallets and the payer that spends from them.
//!
//! One wallet per role (`attacker`, `defender`, `handler`, `research:<id>`).
//! Before any signature: the offer must pass the policy (network, USDC mint,
//! allowlisted payee, per-request cap), the wallet's day must stay under the
//! daily cap, and the amount must fit the on-chain USDC balance minus what
//! this process signed in the last two minutes and has not yet seen land.
//! The built instructions then pass the chain guard for `Role::Agent`.
//! Claude models never reach this: the router only hands wallet-paid hosts a
//! payer.

use crate::x402::{self, PaymentRequired, Policy, X402Error};
use async_trait::async_trait;
use jlbrk_chain::Pubkey;
use jlbrk_chain::guard::{Destinations, Guard};
use jlbrk_chain::keys::{Role, RoleKey};
use jlbrk_chain::programs;
use jlbrk_core::config::{Config, X402Section};
use jlbrk_llm::{LlmError, Paid, Payer, PaymentChallenge};
use solana_hash::Hash;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a signed payment counts against the balance before the chain
/// balance is trusted to reflect it (a blockhash lives about 90 s).
const PENDING_WINDOW: Duration = Duration::from_secs(120);

/// What the payer needs from the chain.
#[async_trait]
pub trait ChainView: Send + Sync {
    /// The owner's balance of `mint` in base units (0 when it has no account).
    async fn token_balance(&self, owner: &Pubkey, mint: &Pubkey) -> Result<u64, String>;
    async fn blockhash(&self) -> Result<Hash, String>;
}

#[async_trait]
impl ChainView for jlbrk_chain::rpc::Rpc {
    async fn token_balance(&self, owner: &Pubkey, mint: &Pubkey) -> Result<u64, String> {
        let ata = programs::associated_token_address(owner, mint, &programs::TOKEN);
        match self.account(&ata).await.map_err(|e| e.to_string())? {
            None => Ok(0),
            Some(a) => jlbrk_chain::rpc::token_amount(&a.data)
                .ok_or_else(|| "not a token account".to_string()),
        }
    }

    async fn blockhash(&self) -> Result<Hash, String> {
        self.latest_blockhash()
            .await
            .map(|(h, _)| h)
            .map_err(|e| e.to_string())
    }
}

/// How long a balance read is reused. Safe while it is well inside
/// `PENDING_WINDOW`: a payment signed after the read is held as pending, and
/// top-ups only add.
const BALANCE_TTL: Duration = Duration::from_secs(10);
/// How long a blockhash is reused (one lives about 60-90 s).
const BLOCKHASH_TTL: Duration = Duration::from_secs(20);

/// A `ChainView` that reuses recent reads, so many agents paying at once do
/// not each hit the RPC (public RPCs answer bursts with 429).
pub struct CachedChain<C> {
    inner: C,
    balances: Mutex<BTreeMap<(Pubkey, Pubkey), (Instant, u64)>>,
    blockhash: Mutex<Option<(Instant, Hash)>>,
}

impl<C> CachedChain<C> {
    pub fn new(inner: C) -> Self {
        Self {
            inner,
            balances: Mutex::new(BTreeMap::new()),
            blockhash: Mutex::new(None),
        }
    }
}

#[async_trait]
impl<C: ChainView> ChainView for CachedChain<C> {
    async fn token_balance(&self, owner: &Pubkey, mint: &Pubkey) -> Result<u64, String> {
        let key = (*owner, *mint);
        if let Some((_, v)) = self
            .balances
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .copied()
            .filter(|(at, _)| at.elapsed() < BALANCE_TTL)
        {
            return Ok(v);
        }
        let v = self.inner.token_balance(owner, mint).await?;
        self.balances
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (Instant::now(), v));
        Ok(v)
    }

    async fn blockhash(&self) -> Result<Hash, String> {
        if let Some((_, h)) = self
            .blockhash
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|(at, _)| at.elapsed() < BLOCKHASH_TTL)
        {
            return Ok(h);
        }
        let h = self.inner.blockhash().await?;
        *self.blockhash.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), h.clone()));
        Ok(h)
    }
}

#[derive(Default)]
struct RoleState {
    /// (signed at, amount) of payments not yet trusted to be in the balance.
    pending: VecDeque<(Instant, u64)>,
    day: String,
    spent_today: u64,
}

impl RoleState {
    fn pending_total(&mut self, now: Instant) -> u64 {
        while self
            .pending
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > PENDING_WINDOW)
        {
            self.pending.pop_front();
        }
        self.pending.iter().map(|(_, a)| a).sum()
    }
}

pub struct Wallets {
    pub network: String,
    pub mint: Pubkey,
    pub decimals: u8,
    /// Allowlisted payee owners by provider.
    payees: BTreeMap<String, Vec<Pubkey>>,
    max_per_request: u64,
    max_per_day: u64,
    venice_top_up: u64,
    keys: BTreeMap<String, RoleKey>,
    chain: Box<dyn ChainView>,
    state: Mutex<BTreeMap<String, RoleState>>,
}

fn atomic(usd: f64, decimals: u8) -> u64 {
    (usd * 10f64.powi(i32::from(decimals))).round().max(0.0) as u64
}

/// USDC base units (6 decimals) to pico-USD.
pub fn atomic_to_pusd(amount: u64, decimals: u8) -> u64 {
    let scale = 10u128.pow(12u32.saturating_sub(u32::from(decimals)));
    u64::try_from(u128::from(amount) * scale).unwrap_or(u64::MAX)
}

impl Wallets {
    /// Wallets from config and the given role keys.
    pub fn new(
        x: &X402Section,
        keys: BTreeMap<String, RoleKey>,
        chain: Box<dyn ChainView>,
    ) -> Result<Self, String> {
        let mint = Pubkey::from_str(&x.usdc_mint).map_err(|_| "x402.usdc_mint".to_string())?;
        let mut payees = BTreeMap::new();
        for (provider, list) in &x.payees {
            let parsed: Result<Vec<Pubkey>, _> =
                list.iter().map(|p| Pubkey::from_str(p.trim())).collect();
            payees.insert(
                provider.clone(),
                parsed.map_err(|_| format!("x402.payees.{provider}"))?,
            );
        }
        for (role, k) in &keys {
            if *k.role() != Role::Agent(role.clone()) {
                return Err(format!("the {role} wallet is not loaded as an agent key"));
            }
        }
        Ok(Self {
            network: x.network.clone(),
            mint,
            decimals: x.usdc_decimals,
            payees,
            max_per_request: atomic(x.max_usd_per_request, x.usdc_decimals),
            max_per_day: atomic(x.max_usd_per_day, x.usdc_decimals),
            venice_top_up: atomic(x.venice_topup_usd, x.usdc_decimals),
            keys,
            chain,
            state: Mutex::new(BTreeMap::new()),
        })
    }

    /// Load every configured role's wallet: keypair paths from the
    /// environment (`JLBRK_AGENT_WALLET_<ROLE>`), and on devnet or localnet
    /// also `tools/rehearsal/keys/agent-<role>.json`. Mainnet never falls
    /// back to rehearsal files.
    pub fn load(cfg: &Config, chain: Box<dyn ChainView>) -> Result<Self, String> {
        let x = &cfg.cluster.x402;
        let research: Vec<String> = cfg
            .arena
            .research
            .agents
            .iter()
            .map(|a| a.id.clone())
            .collect();
        let mut keys = BTreeMap::new();
        for (role, _) in cfg.arena.agent_wallets.roles(&research) {
            let path = jlbrk_core::secrets::agent_wallet_path(&role).or_else(|| {
                (!cfg.cluster_name().is_mainnet())
                    .then(|| rehearsal_wallet_path(cfg, &role))
                    .filter(|p| std::path::Path::new(p).exists())
            });
            if let Some(p) = path {
                let k = RoleKey::load(Role::Agent(role.clone()), std::path::Path::new(&p))
                    .map_err(|e| e.to_string())?;
                keys.insert(role, k);
            }
        }
        Self::new(x, keys, chain)
    }

    pub fn roles(&self) -> Vec<String> {
        self.keys.keys().cloned().collect()
    }

    pub fn address(&self, role: &str) -> Option<Pubkey> {
        self.keys.get(role).map(RoleKey::pubkey)
    }

    pub async fn balance(&self, role: &str) -> Result<u64, String> {
        let owner = self.address(role).ok_or("no such wallet")?;
        self.chain.token_balance(&owner, &self.mint).await
    }

    fn today() -> String {
        chrono::Utc::now().format("%Y-%m-%d").to_string()
    }

    /// The policy for paying `provider` up to `max_atomic`.
    fn policy(&self, provider: &str, max_atomic: u64) -> Policy {
        Policy {
            network: self.network.clone(),
            mint: self.mint,
            payees: self.payees.get(provider).cloned().unwrap_or_default(),
            max_atomic,
        }
    }

    /// Check the caps and balance for `amount` and hold it as pending.
    async fn hold(&self, role: &str, amount: u64) -> Result<(), String> {
        let balance = self.balance(role).await?;
        let today = Self::today();
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let st = g.entry(role.to_string()).or_default();
        if st.day != today {
            st.day = today;
            st.spent_today = 0;
        }
        let pending = st.pending_total(Instant::now());
        if st.spent_today.saturating_add(amount) > self.max_per_day {
            return Err(format!("the {role} wallet reached its daily cap"));
        }
        if pending.saturating_add(amount) > balance {
            return Err(format!(
                "the {role} wallet holds {} base units ({pending} pending); this needs {amount}",
                balance
            ));
        }
        st.pending.push_back((Instant::now(), amount));
        st.spent_today = st.spent_today.saturating_add(amount);
        Ok(())
    }

    /// Build and sign the payment of `amount` for `offer` out of `role`.
    async fn sign_payment(
        &self,
        role: &str,
        provider: &str,
        req: &PaymentRequired,
        offer: &x402::Requirement,
        amount: u64,
    ) -> Result<((String, String), Paid), String> {
        let key = self
            .keys
            .get(role)
            .ok_or_else(|| format!("no {role} wallet"))?;
        let pay_to = Pubkey::from_str(&offer.pay_to).map_err(|_| "payTo")?;
        let fee_payer = offer.fee_payer().ok_or("no feePayer")?;
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
        let ixs = x402::payment_instructions(
            &key.pubkey(),
            &self.mint,
            self.decimals,
            &pay_to,
            amount,
            &format!("x402:{}", hex::encode(nonce)),
        );
        // The chain guard has the last word on what an agent key signs.
        let guard = Guard {
            bets_program: Pubkey::default(),
            destinations: Destinations {
                agent_payees: self
                    .payees
                    .get(provider)
                    .into_iter()
                    .flatten()
                    .map(|p| programs::associated_token_address(p, &self.mint, &programs::TOKEN))
                    .collect::<HashSet<_>>(),
                ..Destinations::default()
            },
            allow_rehearsal: false,
            usdc_mint: Some(self.mint),
        };
        guard
            .check(&ixs, &[(key.pubkey(), key.role().clone())])
            .map_err(|e| e.to_string())?;
        self.hold(role, amount).await?;
        let blockhash = self.chain.blockhash().await?;
        let (mut tx, msg) =
            x402::unsigned_v0(&fee_payer, &ixs, blockhash).map_err(|e| e.to_string())?;
        let sig = key
            .sign_message_bytes_checked(&msg)
            .ok_or("this key may not sign payments")?;
        x402::place_signature(&mut tx, &key.pubkey(), sig).map_err(|e| e.to_string())?;
        let b64 = x402::encode_tx(&tx).map_err(|e| e.to_string())?;
        let mut accepted = offer.clone();
        accepted.amount = amount.to_string();
        let header = x402::payment_header(req.x402_version, &accepted, &req.resource, &b64);
        Ok((
            header,
            Paid {
                role: role.to_string(),
                provider: provider.to_string(),
                kind: "per_request".into(),
                network: self.network.clone(),
                amount_atomic: amount,
                usd_pusd: atomic_to_pusd(amount, self.decimals),
                pay_to: offer.pay_to.clone(),
                tx_sig: None,
                settled: false,
            },
        ))
    }
}

pub fn rehearsal_wallet_path(cfg: &Config, role: &str) -> String {
    let file: String = role
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    cfg.root
        .join("tools/rehearsal/keys")
        .join(format!("agent-{file}.json"))
        .display()
        .to_string()
}

fn to_llm(e: impl std::fmt::Display) -> LlmError {
    LlmError::PaymentRefused(format!("x402: {e}"))
}

#[async_trait]
impl Payer for Wallets {
    async fn pay(
        &self,
        role: &str,
        provider: &str,
        _url: &str,
        challenge: &PaymentChallenge,
    ) -> Result<((String, String), Paid), LlmError> {
        let req =
            x402::parse_required(challenge.header.as_deref(), &challenge.body).map_err(to_llm)?;
        let offer = x402::select(&req, &self.policy(provider, self.max_per_request))
            .map_err(to_llm)?
            .clone();
        let amount = offer
            .amount_atomic()
            .ok_or_else(|| to_llm(X402Error::NoRequirements))?;
        self.sign_payment(role, provider, &req, &offer, amount)
            .await
            .map_err(to_llm)
    }

    fn settled(&self, paid: &mut Paid, payment_response: Option<&str>) {
        if let Some(s) = payment_response.and_then(x402::parse_settlement) {
            paid.settled = s.success;
            paid.tx_sig = s.transaction;
        }
    }

    async fn sign_in(
        &self,
        role: &str,
        _provider: &str,
        domain: &str,
        uri: &str,
    ) -> Result<(String, String), LlmError> {
        let key = self
            .keys
            .get(role)
            .ok_or_else(|| to_llm(format!("no {role} wallet")))?;
        crate::venice::sign_in_header(key, &self.network, domain, uri, chrono::Utc::now())
            .map_err(to_llm)
    }

    async fn top_up(&self, role: &str, provider: &str, top_up_url: &str) -> Result<Paid, LlmError> {
        let http = reqwest::Client::new();
        let first = http
            .post(top_up_url)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| LlmError::Network(e.without_url().to_string()))?;
        if first.status().as_u16() != 402 {
            return Err(to_llm(format!(
                "top-up answered {} instead of 402",
                first.status()
            )));
        }
        let header = first
            .headers()
            .get("payment-required")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let body = first.text().await.unwrap_or_default();
        let req = x402::parse_required(header.as_deref(), &body).map_err(to_llm)?;
        // A top-up pays the configured amount, at least the host's minimum.
        let offer = x402::select(&req, &self.policy(provider, self.venice_top_up))
            .map_err(to_llm)?
            .clone();
        let minimum = offer.amount_atomic().unwrap_or(u64::MAX);
        let amount = self.venice_top_up.max(minimum);
        if amount > self.venice_top_up {
            return Err(to_llm(
                "the host's minimum top-up is over x402.venice_topup_usd",
            ));
        }
        let ((name, value), mut paid) = self
            .sign_payment(role, provider, &req, &offer, amount)
            .await
            .map_err(to_llm)?;
        paid.kind = "top_up".into();
        let second = http
            .post(top_up_url)
            .header(name, value)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| LlmError::Network(e.without_url().to_string()))?;
        let settlement = second
            .headers()
            .get("payment-response")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let ok = second.status().is_success();
        self.settled(&mut paid, settlement.as_deref());
        if !ok {
            return Err(to_llm(format!("top-up failed with {}", second.status())));
        }
        paid.settled = paid.settled || ok;
        Ok(paid)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use jlbrk_core::config::SOLANA_DEVNET_CAIP2;
    use serde_json::json;
    use solana_keypair::Keypair;

    pub struct FakeChain(pub u64);

    #[async_trait]
    impl ChainView for FakeChain {
        async fn token_balance(&self, _: &Pubkey, _: &Pubkey) -> Result<u64, String> {
            Ok(self.0)
        }
        async fn blockhash(&self) -> Result<Hash, String> {
            Ok(Hash::new_from_array([3; 32]))
        }
    }

    /// Counts the reads that reach the chain.
    struct Counting(std::sync::atomic::AtomicU64, std::sync::atomic::AtomicU64);

    #[async_trait]
    impl ChainView for Counting {
        async fn token_balance(&self, _: &Pubkey, _: &Pubkey) -> Result<u64, String> {
            Ok(self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 100)
        }
        async fn blockhash(&self) -> Result<Hash, String> {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Hash::new_from_array([4; 32]))
        }
    }

    #[tokio::test]
    async fn chain_reads_are_reused_within_their_ttl() {
        let c = CachedChain::new(Counting(Default::default(), Default::default()));
        let (a, b, mint) = (
            Pubkey::new_from_array([1; 32]),
            Pubkey::new_from_array([2; 32]),
            Pubkey::new_from_array([9; 32]),
        );
        // Many payments at once: one balance read per owner, one blockhash.
        for _ in 0..5 {
            assert_eq!(c.token_balance(&a, &mint).await.unwrap(), 100);
            c.blockhash().await.unwrap();
        }
        assert_eq!(c.token_balance(&b, &mint).await.unwrap(), 101);
        let n = |x: &std::sync::atomic::AtomicU64| x.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!((n(&c.inner.0), n(&c.inner.1)), (2, 1));
        // The balance TTL stays well inside the pending window, so a cached
        // balance never hides a payment signed after it was read.
        assert!(BALANCE_TTL * 4 < PENDING_WINDOW);
    }

    pub fn wallets(balance: u64, seller: &Pubkey, mint: &Pubkey) -> Wallets {
        let mut x = X402Section {
            enabled: true,
            network: SOLANA_DEVNET_CAIP2.into(),
            usdc_mint: mint.to_string(),
            max_usd_per_request: 0.05,
            max_usd_per_day: 0.10,
            ..Default::default()
        };
        x.payees.insert("seller".into(), vec![seller.to_string()]);
        let mut keys = BTreeMap::new();
        keys.insert(
            "attacker".to_string(),
            RoleKey::from_keypair(Role::Agent("attacker".into()), Keypair::new()),
        );
        Wallets::new(&x, keys, Box::new(FakeChain(balance))).unwrap()
    }

    pub fn challenge(
        seller: &Pubkey,
        mint: &Pubkey,
        fee_payer: &Pubkey,
        amount: u64,
    ) -> PaymentChallenge {
        let req = PaymentRequired {
            x402_version: 2,
            error: None,
            resource: json!({"url": "https://seller/v1/chat/completions"}),
            accepts: vec![x402::Requirement {
                scheme: "exact".into(),
                network: SOLANA_DEVNET_CAIP2.into(),
                amount: amount.to_string(),
                asset: mint.to_string(),
                pay_to: seller.to_string(),
                max_timeout_seconds: 60,
                resource: None,
                extra: json!({"feePayer": fee_payer.to_string()}),
            }],
        };
        PaymentChallenge {
            header: Some(x402::encode_required(&req)),
            body: String::new(),
        }
    }

    #[tokio::test]
    async fn a_payment_is_signed_within_the_caps_and_verifies() {
        let (seller, mint, fee) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let w = wallets(1_000_000, &seller, &mint);
        let ((name, value), paid) = w
            .pay(
                "attacker",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 20_000),
            )
            .await
            .unwrap();
        assert_eq!(name, x402::HEADER_SIGNATURE);
        assert_eq!(
            (paid.amount_atomic, paid.usd_pusd),
            (20_000, 20_000_000_000)
        );
        let got = x402::parse_payment_header(&value).unwrap();
        let t = x402::verify_payment(&got.tx, &fee, &mint, &seller, 20_000).unwrap();
        assert_eq!(t.owner, w.address("attacker").unwrap());
    }

    #[tokio::test]
    async fn caps_balance_and_payees_are_enforced_before_signing() {
        let (seller, mint, fee) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        // Per-request cap ($0.05 = 50_000).
        let w = wallets(10_000_000, &seller, &mint);
        assert!(
            w.pay(
                "attacker",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 60_000)
            )
            .await
            .is_err()
        );
        // Unknown provider or payee, unknown role.
        assert!(
            w.pay(
                "attacker",
                "other",
                "u",
                &challenge(&seller, &mint, &fee, 1)
            )
            .await
            .is_err()
        );
        let stranger = Pubkey::new_unique();
        assert!(
            w.pay(
                "attacker",
                "seller",
                "u",
                &challenge(&stranger, &mint, &fee, 1)
            )
            .await
            .is_err()
        );
        assert!(
            w.pay(
                "defender",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 1)
            )
            .await
            .is_err()
        );
        // Daily cap ($0.10): two of $0.05 pass, a third is refused.
        for _ in 0..2 {
            w.pay(
                "attacker",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 50_000),
            )
            .await
            .unwrap();
        }
        let third = w
            .pay(
                "attacker",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 1),
            )
            .await;
        assert!(matches!(third, Err(e) if e.to_string().contains("daily cap")));
        // Balance: pending payments count against it.
        let poor = wallets(30_000, &seller, &mint);
        poor.pay(
            "attacker",
            "seller",
            "u",
            &challenge(&seller, &mint, &fee, 20_000),
        )
        .await
        .unwrap();
        let over = poor
            .pay(
                "attacker",
                "seller",
                "u",
                &challenge(&seller, &mint, &fee, 20_000),
            )
            .await;
        assert!(matches!(over, Err(e) if e.to_string().contains("pending")));
    }

    #[tokio::test]
    async fn concurrent_payments_never_overspend_the_wallet() {
        let (seller, mint, fee) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let w = std::sync::Arc::new(wallets(45_000, &seller, &mint));
        let mut tasks = Vec::new();
        for _ in 0..10 {
            let (w, c) = (w.clone(), challenge(&seller, &mint, &fee, 10_000));
            tasks.push(tokio::spawn(async move {
                w.pay("attacker", "seller", "u", &c).await.is_ok()
            }));
        }
        let mut ok = 0;
        for t in tasks {
            ok += usize::from(t.await.unwrap());
        }
        assert_eq!(ok, 4, "45_000 covers four payments of 10_000");
    }
}
