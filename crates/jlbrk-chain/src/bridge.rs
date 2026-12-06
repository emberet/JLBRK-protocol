//! Client for `packages/chain-bridge`: a child Node process speaking JSON
//! lines over stdin/stdout. It holds no keys; what it returns is unsigned and
//! goes through `guard.rs` before anything signs it.

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, oneshot};

#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("could not start the chain bridge: {0}")]
    Spawn(String),
    #[error("chain bridge exited")]
    Closed,
    #[error("chain bridge timed out on {0}")]
    Timeout(String),
    #[error("chain bridge {method}: {code}: {message}")]
    Remote {
        method: String,
        code: String,
        message: String,
    },
    #[error("chain bridge returned a malformed {0}")]
    Malformed(String),
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct Bridge {
    stdin: Mutex<ChildStdin>,
    pending: Pending,
    next: AtomicU64,
    _child: Child,
}

#[derive(Deserialize)]
struct WireMeta {
    pubkey: String,
    is_signer: bool,
    is_writable: bool,
}

#[derive(Deserialize)]
struct WireIx {
    program_id: String,
    accounts: Vec<WireMeta>,
    data: String,
}

impl Bridge {
    /// Start `node <dir>/src/main.ts`. The bridge itself refuses to start if
    /// the RPC's genesis hash is not `expect_genesis`.
    pub async fn spawn(
        dir: &Path,
        rpc_url: &str,
        expect_genesis: &str,
    ) -> Result<Self, BridgeError> {
        let mut child = Command::new("node")
            .arg(dir.join("src/main.ts"))
            .arg("--rpc")
            .arg(rpc_url)
            .arg("--expect-genesis")
            .arg(expect_genesis)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("NODE_NO_WARNINGS", "1")
            .spawn()
            .map_err(|e| BridgeError::Spawn(e.to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| BridgeError::Spawn("no stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BridgeError::Spawn("no stdout".into()))?;
        let pending: Pending = Arc::default();
        let p = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let Some(id) = v["id"].as_u64() else { continue };
                if let Some(tx) = p.lock().await.remove(&id) {
                    let _ = tx.send(v);
                }
            }
            p.lock().await.clear(); // wakes waiters with Closed
        });
        let b = Self {
            stdin: Mutex::new(stdin),
            pending,
            next: AtomicU64::new(1),
            _child: child,
        };
        b.call("hello", json!({})).await?;
        Ok(b)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, BridgeError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let line = format!(
            "{}\n",
            json!({"id": id, "method": method, "params": params})
        );
        {
            let mut stdin = self.stdin.lock().await;
            stdin
                .write_all(line.as_bytes())
                .await
                .map_err(|_| BridgeError::Closed)?;
            stdin.flush().await.map_err(|_| BridgeError::Closed)?;
        }
        let v = tokio::time::timeout(Duration::from_secs(60), rx)
            .await
            .map_err(|_| BridgeError::Timeout(method.to_string()))?
            .map_err(|_| BridgeError::Closed)?;
        if let Some(e) = v.get("error") {
            return Err(BridgeError::Remote {
                method: method.to_string(),
                code: e["code"].as_str().unwrap_or("?").to_string(),
                message: e["message"].as_str().unwrap_or("").to_string(),
            });
        }
        Ok(v["result"].clone())
    }

    /// A call that returns `{"instructions": [...]}`.
    pub async fn instructions(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(Vec<Instruction>, Value), BridgeError> {
        let v = self.call(method, params).await?;
        let ixs = decode_instructions(&v["instructions"])?;
        Ok((ixs, v))
    }
}

pub fn decode_instructions(v: &Value) -> Result<Vec<Instruction>, BridgeError> {
    let wire: Vec<WireIx> = serde_json::from_value(v.clone())
        .map_err(|e| BridgeError::Malformed(format!("instruction list: {e}")))?;
    wire.into_iter()
        .map(|w| {
            let program_id = Pubkey::from_str(&w.program_id)
                .map_err(|_| BridgeError::Malformed("program id".into()))?;
            let accounts = w
                .accounts
                .into_iter()
                .map(|m| {
                    let k = Pubkey::from_str(&m.pubkey)
                        .map_err(|_| BridgeError::Malformed("account key".into()))?;
                    Ok(AccountMeta {
                        pubkey: k,
                        is_signer: m.is_signer,
                        is_writable: m.is_writable,
                    })
                })
                .collect::<Result<_, BridgeError>>()?;
            let data = base64::engine::general_purpose::STANDARD
                .decode(w.data)
                .map_err(|_| BridgeError::Malformed("instruction data".into()))?;
            Ok(Instruction {
                program_id,
                accounts,
                data,
            })
        })
        .collect()
}

/// Reserves to price the token from (`pump.price`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Reserves {
    pub phase: String,
    pub source: String,
    pub quote_reserve: String,
    pub base_reserve: String,
    pub decimals: u8,
    pub slot: u64,
}

impl Reserves {
    pub fn price_usd_e18(&self, sol_usd_e8: u64) -> Option<u128> {
        let q: u64 = self.quote_reserve.parse().ok()?;
        let b: u64 = self.base_reserve.parse().ok()?;
        jlbrk_fixed::curve_price_usd_e18(q, b, self.decimals, sol_usd_e8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_wire_instructions() {
        let v = json!([{"program_id": "11111111111111111111111111111111",
                        "accounts": [{"pubkey": "11111111111111111111111111111111", "is_signer": true, "is_writable": false}],
                        "data": "AQI="}]);
        let ixs = decode_instructions(&v).unwrap();
        assert_eq!(ixs[0].data, vec![1, 2]);
        assert!(ixs[0].accounts[0].is_signer);
        assert!(
            decode_instructions(&json!([{"program_id": "nope", "accounts": [], "data": ""}]))
                .is_err()
        );
    }

    #[test]
    fn prices_reserves_with_the_shared_math() {
        let r = Reserves {
            phase: "curve".into(),
            source: "x".into(),
            quote_reserve: "30000000000".into(),
            base_reserve: "1073000000000000".into(),
            decimals: 6,
            slot: 1,
        };
        assert_eq!(
            r.price_usd_e18(15_000_000_000).unwrap() / 1_000_000,
            4_193_849
        );
    }
}
