//! Funding the agents' wallets from creator rewards.
//!
//! The funding wallet receives the agents' share of each epoch's creator
//! fees (in SOL, from the payout split). After each match it swaps what it
//! holds above a small fee reserve to USDC (Jupiter on mainnet; a mock swap
//! desk that mints rehearsal test USDC on devnet), then tops every role
//! wallet up to its cap with USDC transfers. The guard allows the funding
//! key nothing else: no other program, no other destination.

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use jlbrk_chain::Pubkey;
use jlbrk_chain::guard::{Destinations, Guard};
use jlbrk_chain::keys::{Role, RoleKey};
use jlbrk_chain::programs;
use jlbrk_chain::tx::Sender;
use jlbrk_core::config::Config;
use jlbrk_core::event::{EventKind, FundsSwapped, Stream, WalletToppedUp};
use jlbrk_core::ids::EpochId;
use jlbrk_core::time::EpochClock;
use jlbrk_engine::log::EventLog;
use solana_instruction::Instruction;
use std::collections::HashSet;
use std::str::FromStr;

pub const SOL: u64 = 1_000_000_000;
/// SOL the funding wallet keeps for fees and account rent.
pub const FEE_RESERVE: u64 = SOL / 50;
/// Smallest top-up worth a transaction (USDC base units: $0.01).
pub const MIN_TOP_UP: u64 = 10_000;

/// What a swap returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swapped {
    pub usdc_out: u64,
    pub tx_sig: Option<String>,
}

#[async_trait]
pub trait Swapper: Send + Sync {
    fn source(&self) -> &'static str;
    /// Swap `lamports` of the funding wallet's SOL to USDC.
    async fn swap(
        &self,
        funding: &RoleKey,
        sender: &Sender,
        lamports: u64,
    ) -> Result<Swapped, String>;
}

/// Check a Jupiter legacy swap transaction before signing it: decode it and
/// return its instructions if every one the funding key signs is allowed
/// (the guard), else an error.
pub fn check_swap_tx(
    swap_tx_b64: &str,
    funding: &Pubkey,
    guard: &Guard,
) -> Result<Vec<Instruction>, String> {
    let bytes = B64.decode(swap_tx_b64.trim()).map_err(|e| e.to_string())?;
    let tx: solana_transaction::Transaction =
        bincode::deserialize(&bytes).map_err(|e| format!("not a legacy transaction: {e}"))?;
    if tx.message.account_keys.first() != Some(funding) {
        return Err("the swap's fee payer is not the funding wallet".into());
    }
    let ixs = jlbrk_chain::tx::decompile(&tx.message).map_err(|e| e.to_string())?;
    guard
        .check(&ixs, &[(*funding, Role::Funding)])
        .map_err(|e| e.to_string())?;
    if !ixs.iter().any(|ix| ix.program_id == programs::JUPITER) {
        return Err("the swap has no Jupiter instruction".into());
    }
    Ok(ixs)
}

/// The funding wallet's guard: Jupiter swaps, wrapping its own SOL, and USDC
/// to the role wallets' token accounts only.
pub fn funding_guard(mint: &Pubkey, role_wallets: &[Pubkey], allow_rehearsal: bool) -> Guard {
    Guard {
        bets_program: Pubkey::default(),
        destinations: Destinations {
            funding_targets: role_wallets
                .iter()
                .map(|w| programs::associated_token_address(w, mint, &programs::TOKEN))
                .collect::<HashSet<_>>(),
            ..Destinations::default()
        },
        allow_rehearsal,
        usdc_mint: Some(*mint),
    }
}

/// Jupiter's swap API (mainnet). Legacy transactions only, so the guard can
/// read every instruction.
pub struct Jupiter {
    pub api: String,
    pub mint: Pubkey,
    pub slippage_bps: u16,
    pub http: reqwest::Client,
}

#[async_trait]
impl Swapper for Jupiter {
    fn source(&self) -> &'static str {
        "jupiter"
    }

    async fn swap(
        &self,
        funding: &RoleKey,
        sender: &Sender,
        lamports: u64,
    ) -> Result<Swapped, String> {
        let api = self.api.trim_end_matches('/');
        let quote: serde_json::Value = self
            .http
            .get(format!(
                "{api}/quote?inputMint={}&outputMint={}&amount={lamports}&slippageBps={}&asLegacyTransaction=true",
                programs::WSOL,
                self.mint,
                self.slippage_bps
            ))
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?
            .json()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if quote["inputMint"] != programs::WSOL.to_string()
            || quote["outputMint"] != self.mint.to_string()
        {
            return Err("the quote is not SOL to USDC".into());
        }
        let min_out: u64 = quote["otherAmountThreshold"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or("the quote has no minimum output")?;
        let resp: serde_json::Value = self
            .http
            .post(format!("{api}/swap"))
            .json(&serde_json::json!({
                "quoteResponse": quote,
                "userPublicKey": funding.pubkey().to_string(),
                "wrapAndUnwrapSol": true,
                "asLegacyTransaction": true,
                "dynamicComputeUnitLimit": true,
            }))
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?
            .json()
            .await
            .map_err(|e| e.without_url().to_string())?;
        let tx = resp["swapTransaction"]
            .as_str()
            .ok_or("no swapTransaction")?;
        let ixs = check_swap_tx(tx, &funding.pubkey(), &sender.guard)?;
        // Re-signed with a fresh blockhash; the simulation caps the SOL spent.
        let landed = sender
            .send(
                &ixs,
                funding,
                &[],
                &[(funding.pubkey(), lamports + SOL / 50)],
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(Swapped {
            usdc_out: min_out,
            tx_sig: Some(landed.signature.to_string()),
        })
    }
}

/// Devnet only: a swap desk that holds the rehearsal test-USDC mint's
/// authority and mints USDC to the funding wallet at a fixed rate. The SOL
/// is not moved (devnet has no real liquidity); the funder counts it as used.
pub struct MockSwapDesk {
    pub desk: RoleKey,
    pub mint: Pubkey,
    pub usd_per_sol: f64,
    pub decimals: u8,
}

#[async_trait]
impl Swapper for MockSwapDesk {
    fn source(&self) -> &'static str {
        "mock"
    }

    async fn swap(
        &self,
        funding: &RoleKey,
        sender: &Sender,
        lamports: u64,
    ) -> Result<Swapped, String> {
        let usdc = (lamports as f64 / SOL as f64
            * self.usd_per_sol
            * 10f64.powi(i32::from(self.decimals)))
        .floor() as u64;
        let dest =
            programs::associated_token_address(&funding.pubkey(), &self.mint, &programs::TOKEN);
        let ixs = [
            programs::create_ata_idempotent(
                &self.desk.pubkey(),
                &funding.pubkey(),
                &self.mint,
                &programs::TOKEN,
            ),
            programs::mint_to(&self.mint, &dest, &self.desk.pubkey(), usdc),
        ];
        let landed = sender
            .send(&ixs, &self.desk, &[], &[(self.desk.pubkey(), SOL / 50)])
            .await
            .map_err(|e| e.to_string())?;
        Ok(Swapped {
            usdc_out: usdc,
            tx_sig: Some(landed.signature.to_string()),
        })
    }
}

/// A role wallet to keep topped up.
#[derive(Clone, Debug)]
pub struct Target {
    pub role: String,
    pub owner: Pubkey,
    pub cap_atomic: u64,
}

/// How much to send each target, largest deficit first, from `available`.
pub fn plan_top_ups(targets: &[(Target, u64)], available: u64) -> Vec<(Target, u64)> {
    let mut by_need: Vec<(Target, u64)> = targets
        .iter()
        .map(|(t, bal)| (t.clone(), t.cap_atomic.saturating_sub(*bal)))
        .filter(|(_, need)| *need >= MIN_TOP_UP)
        .collect();
    by_need.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.role.cmp(&b.0.role)));
    let mut left = available;
    let mut out = Vec::new();
    for (t, need) in by_need {
        let amt = need.min(left);
        if amt < MIN_TOP_UP {
            continue;
        }
        left -= amt;
        out.push((t, amt));
    }
    out
}

/// Swap and top up once. Returns the events it logged.
pub struct Funder {
    pub funding: RoleKey,
    pub mint: Pubkey,
    pub decimals: u8,
    pub swap_min: u64,
    pub swap_max: u64,
    pub targets: Vec<Target>,
    pub swapper: Box<dyn Swapper>,
    pub sender: Sender,
    pub log: EventLog,
}

impl Funder {
    fn record(&self, kind: EventKind) {
        self.log
            .append(
                &EpochId::wallets(),
                Stream::Ops,
                &EpochClock::start_now(),
                &kind,
            )
            .ok();
    }

    async fn usdc(&self, owner: &Pubkey) -> Result<u64, String> {
        let ata = programs::associated_token_address(owner, &self.mint, &programs::TOKEN);
        match self
            .sender
            .rpc
            .account(&ata)
            .await
            .map_err(|e| e.to_string())?
        {
            None => Ok(0),
            Some(a) => {
                jlbrk_chain::rpc::token_amount(&a.data).ok_or_else(|| "not a token account".into())
            }
        }
    }

    /// SOL counted as already swapped by the mock desk (it moves none).
    fn mock_used(&self) -> u64 {
        self.log
            .with_store(|s| s.kv_get("funding:mock_swapped_lamports").ok().flatten())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    }

    pub async fn run(&self) -> Result<Vec<String>, String> {
        let mut done = Vec::new();
        let sol = self
            .sender
            .rpc
            .balance(&self.funding.pubkey())
            .await
            .map_err(|e| e.to_string())?;
        let used = if self.swapper.source() == "mock" {
            self.mock_used()
        } else {
            0
        };
        let spare = sol.saturating_sub(FEE_RESERVE).saturating_sub(used);
        if spare >= self.swap_min {
            let lamports = spare.min(self.swap_max);
            let s = self
                .swapper
                .swap(&self.funding, &self.sender, lamports)
                .await?;
            if self.swapper.source() == "mock" {
                let total = used + lamports;
                self.log
                    .with_store(|st| st.kv_put("funding:mock_swapped_lamports", &total.to_string()))
                    .ok();
            }
            self.record(EventKind::FundsSwapped(FundsSwapped {
                source: self.swapper.source().into(),
                sol_lamports: lamports,
                usdc_atomic: s.usdc_out,
                tx_sig: s.tx_sig.clone(),
            }));
            done.push(format!(
                "swapped {lamports} lamports for {} USDC units",
                s.usdc_out
            ));
        }
        let available = self.usdc(&self.funding.pubkey()).await?;
        let mut balances = Vec::new();
        for t in &self.targets {
            balances.push((t.clone(), self.usdc(&t.owner).await?));
        }
        let source = programs::associated_token_address(
            &self.funding.pubkey(),
            &self.mint,
            &programs::TOKEN,
        );
        for (t, amount) in plan_top_ups(&balances, available) {
            let dest = programs::associated_token_address(&t.owner, &self.mint, &programs::TOKEN);
            let ixs = [
                programs::create_ata_idempotent(
                    &self.funding.pubkey(),
                    &t.owner,
                    &self.mint,
                    &programs::TOKEN,
                ),
                programs::transfer_checked(
                    &programs::TOKEN,
                    &source,
                    &self.mint,
                    &dest,
                    &self.funding.pubkey(),
                    amount,
                    self.decimals,
                ),
            ];
            let landed = self
                .sender
                .send(
                    &ixs,
                    &self.funding,
                    &[],
                    &[(self.funding.pubkey(), SOL / 100)],
                )
                .await
                .map_err(|e| e.to_string())?;
            let before = balances
                .iter()
                .find(|(b, _)| b.role == t.role)
                .map_or(0, |(_, v)| *v);
            self.record(EventKind::WalletToppedUp(WalletToppedUp {
                role: t.role.clone(),
                address: t.owner.to_string(),
                amount_atomic: amount,
                balance_after_atomic: before + amount,
                cap_atomic: t.cap_atomic,
                tx_sig: Some(landed.signature.to_string()),
            }));
            done.push(format!("{}: +{amount}", t.role));
        }
        Ok(done)
    }
}

/// The funder for this cluster: Jupiter on mainnet, the rehearsal swap desk
/// elsewhere.
pub fn funder_for(cfg: &Config, log: EventLog) -> Result<Funder, String> {
    let x = &cfg.cluster.x402;
    if !x.enabled {
        return Err("x402 is disabled on this cluster".into());
    }
    let mint = Pubkey::from_str(&x.usdc_mint).map_err(|e| format!("x402.usdc_mint: {e}"))?;
    let funding = RoleKey::load(
        Role::Funding,
        &cfg.funding_keypair().ok_or("no funding wallet keypair")?,
    )
    .map_err(|e| e.to_string())?;
    let w = crate::wallets_for(cfg)?.ok_or("no agent wallets are loaded")?;
    let research: Vec<String> = cfg
        .arena
        .research
        .agents
        .iter()
        .map(|a| a.id.clone())
        .collect();
    let targets: Vec<Target> = cfg
        .arena
        .agent_wallets
        .roles(&research)
        .into_iter()
        .filter_map(|(role, cap)| {
            w.address(&role).map(|owner| Target {
                role,
                owner,
                cap_atomic: (cap * 10f64.powi(i32::from(x.usdc_decimals))).round() as u64,
            })
        })
        .collect();
    let owners: Vec<Pubkey> = targets.iter().map(|t| t.owner).collect();
    let mainnet = cfg.cluster_name().is_mainnet();
    let guard = funding_guard(&mint, &owners, !mainnet);
    let rpc = jlbrk_chain::rpc::Rpc::new(&cfg.rpc_url(), &cfg.cluster.cluster.commitment);
    let swapper: Box<dyn Swapper> = if mainnet {
        Box::new(Jupiter {
            api: x.jupiter_api.clone(),
            mint,
            slippage_bps: x.swap_slippage_bps,
            http: reqwest::Client::new(),
        })
    } else {
        let desk = RoleKey::load(
            Role::Rehearsal("swapdesk".into()),
            &cfg.rehearsal_key("swapdesk.json")
                .ok_or("no rehearsal swap desk (jlbrk-ctl rehearsal x402-setup)")?,
        )
        .map_err(|e| e.to_string())?;
        Box::new(MockSwapDesk {
            desk,
            mint,
            usd_per_sol: 60.0,
            decimals: x.usdc_decimals,
        })
    };
    let lamports = |sol: f64| (sol * 1e9) as u64;
    Ok(Funder {
        funding,
        mint,
        decimals: x.usdc_decimals,
        swap_min: lamports(x.swap_min_sol),
        swap_max: lamports(x.swap_max_sol),
        targets,
        swapper,
        sender: Sender::new(rpc, guard),
        log,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_instruction::AccountMeta;

    fn target(role: &str, cap: u64) -> Target {
        Target {
            role: role.into(),
            owner: Pubkey::new_unique(),
            cap_atomic: cap,
        }
    }

    #[test]
    fn top_ups_fill_the_largest_deficits_and_never_pass_a_cap() {
        let a = target("attacker", 10_000_000);
        let d = target("defender", 6_000_000);
        let h = target("handler", 6_000_000);
        let plan = plan_top_ups(
            &[
                (a.clone(), 2_000_000),
                (d.clone(), 6_000_000),
                (h.clone(), 5_995_000),
            ],
            5_000_000,
        );
        // The attacker needs 8 and gets all 5; the defender is full; the
        // handler's 5_000 shortfall is under the minimum top-up.
        assert_eq!(plan.len(), 1);
        assert_eq!(
            (plan[0].0.role.as_str(), plan[0].1),
            ("attacker", 5_000_000)
        );
        let plan = plan_top_ups(&[(a, 9_000_000), (d, 1_000_000)], 100_000_000);
        let total: u64 = plan.iter().map(|(_, x)| x).sum();
        assert_eq!(total, 1_000_000 + 5_000_000);
    }

    fn legacy_b64(ixs: &[Instruction], payer: &Pubkey) -> String {
        let msg = solana_message::Message::new(ixs, Some(payer));
        let tx = solana_transaction::Transaction::new_unsigned(msg);
        B64.encode(bincode::serialize(&tx).unwrap())
    }

    #[test]
    fn a_swap_transaction_is_checked_before_it_is_signed() {
        let funding = Pubkey::new_unique();
        let mint = Pubkey::new_unique();
        let wallet = Pubkey::new_unique();
        let g = funding_guard(&mint, &[wallet], false);
        let wsol = programs::associated_token_address(&funding, &programs::WSOL, &programs::TOKEN);
        let route = Instruction {
            program_id: programs::JUPITER,
            accounts: vec![
                AccountMeta::new(funding, true),
                AccountMeta::new(wsol, false),
            ],
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let good = [
            programs::create_ata_idempotent(&funding, &funding, &programs::WSOL, &programs::TOKEN),
            programs::transfer(&funding, &wsol, 1_000),
            Instruction {
                program_id: programs::TOKEN,
                accounts: vec![AccountMeta::new(wsol, false)],
                data: vec![17],
            },
            route.clone(),
        ];
        assert!(check_swap_tx(&legacy_b64(&good, &funding), &funding, &g).is_ok());
        // SOL to anyone else, or a program it may not sign, is refused.
        let thief = [
            programs::transfer(&funding, &Pubkey::new_unique(), 1_000),
            route.clone(),
        ];
        assert!(check_swap_tx(&legacy_b64(&thief, &funding), &funding, &g).is_err());
        let pump = Instruction {
            program_id: programs::PUMP,
            accounts: vec![AccountMeta::new(funding, true)],
            data: vec![0; 8],
        };
        assert!(
            check_swap_tx(&legacy_b64(&[pump, route.clone()], &funding), &funding, &g).is_err()
        );
        // Someone else as fee payer, or no Jupiter step at all.
        let other = Pubkey::new_unique();
        assert!(check_swap_tx(&legacy_b64(&[route], &other), &funding, &g).is_err());
        assert!(
            check_swap_tx(&legacy_b64(&[programs::memo("x")], &funding), &funding, &g).is_err()
        );
    }
}
