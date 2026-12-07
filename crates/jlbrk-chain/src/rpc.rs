//! A small Solana JSON-RPC client: only the calls this app makes.

use std::str::FromStr;
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("rpc transport: {0}")]
    Transport(String),
    #[error("rpc {code}: {message}")]
    Server {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    #[error("rpc response: {0}")]
    Decode(String),
}

#[derive(Clone, Debug)]
pub struct AccountData {
    pub lamports: u64,
    pub owner: Pubkey,
    pub data: Vec<u8>,
    pub executable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    Processed,
    Confirmed,
    Finalized,
}

#[derive(Clone, Debug)]
pub struct SignatureStatus {
    pub slot: u64,
    pub confirmation: Option<Confirmation>,
    /// The transaction's error, if it failed on-chain.
    pub err: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct Simulation {
    pub err: Option<Value>,
    pub logs: Vec<String>,
    pub units_consumed: Option<u64>,
    /// Lamports of the requested accounts after the simulated transaction.
    pub post_lamports: Vec<Option<u64>>,
    /// Owners of the requested accounts after the simulated transaction.
    pub post_owners: Vec<Option<Pubkey>>,
}

#[derive(Clone)]
pub struct Rpc {
    http: reqwest::Client,
    url: String,
    commitment: String,
}

impl std::fmt::Debug for Rpc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // RPC URLs can carry vendor API keys; show the host only.
        let host = self
            .url
            .split("://")
            .nth(1)
            .and_then(|r| r.split(['/', '?']).next())
            .unwrap_or("?");
        write!(f, "Rpc({host})")
    }
}

impl Rpc {
    pub fn new(url: &str, commitment: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("http client");
        Self {
            http,
            url: url.to_string(),
            commitment: commitment.to_string(),
        }
    }

    /// One JSON-RPC call, retried with backoff when the endpoint rate-limits
    /// (public devnet does) or the connection drops. `sendTransaction` is safe
    /// to retry: a duplicate is refused by signature.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let mut wait = Duration::from_millis(500);
        for attempt in 0..6 {
            match self.call_once(method, params.clone()).await {
                Err(e) if attempt < 5 && is_retryable(&e) => {
                    tracing::debug!(method, "rpc retry after {e}");
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
                r => return r,
            }
        }
        unreachable!("the loop returns on its last attempt")
    }

    async fn call_once(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let resp = self
            .http
            .post(&self.url)
            .json(&body)
            .send()
            .await
            .map_err(|e| RpcError::Transport(e.without_url().to_string()))?;
        let status = resp.status();
        if status.as_u16() == 429 || status.is_server_error() {
            return Err(RpcError::Transport(format!("http {status}")));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|e| RpcError::Transport(format!("{status}: {}", e.without_url())))?;
        if let Some(err) = v.get("error") {
            return Err(RpcError::Server {
                code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                data: err.get("data").cloned(),
            });
        }
        v.get("result")
            .cloned()
            .ok_or_else(|| RpcError::Decode(format!("{method}: no result")))
    }

    fn cfg(&self) -> Value {
        json!({"commitment": self.commitment})
    }

    pub async fn genesis_hash(&self) -> Result<String, RpcError> {
        str_of(self.call("getGenesisHash", json!([])).await?)
    }

    pub async fn slot(&self) -> Result<u64, RpcError> {
        u64_of(&self.call("getSlot", json!([self.cfg()])).await?)
    }

    pub async fn block_height(&self) -> Result<u64, RpcError> {
        u64_of(&self.call("getBlockHeight", json!([self.cfg()])).await?)
    }

    /// Latest blockhash and the last block height at which it is still valid.
    pub async fn latest_blockhash(&self) -> Result<(Hash, u64), RpcError> {
        let v = self.call("getLatestBlockhash", json!([self.cfg()])).await?;
        let bh = v["value"]["blockhash"]
            .as_str()
            .ok_or_else(|| RpcError::Decode("blockhash".into()))?;
        let h = Hash::from_str(bh).map_err(|e| RpcError::Decode(e.to_string()))?;
        Ok((h, u64_of(&v["value"]["lastValidBlockHeight"])?))
    }

    pub async fn balance(&self, key: &Pubkey) -> Result<u64, RpcError> {
        let v = self
            .call("getBalance", json!([key.to_string(), self.cfg()]))
            .await?;
        u64_of(&v["value"])
    }

    pub async fn minimum_balance_for_rent_exemption(&self, len: usize) -> Result<u64, RpcError> {
        u64_of(
            &self
                .call(
                    "getMinimumBalanceForRentExemption",
                    json!([len, self.cfg()]),
                )
                .await?,
        )
    }

    pub async fn account(&self, key: &Pubkey) -> Result<Option<AccountData>, RpcError> {
        Ok(self.accounts(&[*key]).await?.pop().flatten())
    }

    pub async fn accounts(&self, keys: &[Pubkey]) -> Result<Vec<Option<AccountData>>, RpcError> {
        let ks: Vec<String> = keys.iter().map(ToString::to_string).collect();
        let v = self
            .call(
                "getMultipleAccounts",
                json!([ks, {"commitment": self.commitment, "encoding": "base64"}]),
            )
            .await?;
        let arr = v["value"]
            .as_array()
            .ok_or_else(|| RpcError::Decode("accounts".into()))?;
        arr.iter().map(decode_account).collect()
    }

    /// Accounts owned by `program` whose data has `bytes` at `offset`.
    pub async fn program_accounts_memcmp(
        &self,
        program: &Pubkey,
        offset: usize,
        bytes: &[u8],
    ) -> Result<Vec<(Pubkey, AccountData)>, RpcError> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        let v = self
            .call(
                "getProgramAccounts",
                json!([program.to_string(), {"commitment": self.commitment, "encoding": "base64",
                       "filters": [{"memcmp": {"offset": offset, "bytes": b64, "encoding": "base64"}}]}]),
            )
            .await?;
        let arr = v
            .as_array()
            .ok_or_else(|| RpcError::Decode("program accounts".into()))?;
        arr.iter()
            .map(|e| {
                let k = e["pubkey"]
                    .as_str()
                    .ok_or_else(|| RpcError::Decode("pubkey".into()))?;
                let k = Pubkey::from_str(k).map_err(|e| RpcError::Decode(e.to_string()))?;
                let a = decode_account(&e["account"])?
                    .ok_or_else(|| RpcError::Decode("account".into()))?;
                Ok((k, a))
            })
            .collect()
    }

    /// Localnet faucet (the devnet RPC faucet is closed).
    pub async fn request_airdrop(
        &self,
        key: &Pubkey,
        lamports: u64,
    ) -> Result<Signature, RpcError> {
        let v = self
            .call(
                "requestAirdrop",
                json!([key.to_string(), lamports, self.cfg()]),
            )
            .await?;
        Signature::from_str(&str_of(v)?).map_err(|e| RpcError::Decode(e.to_string()))
    }

    /// Wait until a signature is confirmed (or failed), up to `secs`.
    pub async fn wait_confirmed(&self, sig: &Signature, secs: u64) -> Result<bool, RpcError> {
        for _ in 0..secs * 4 {
            if let Some(Some(st)) = self.signature_statuses(&[*sig]).await?.first() {
                if st.err.is_some() {
                    return Ok(false);
                }
                if matches!(
                    st.confirmation,
                    Some(Confirmation::Confirmed | Confirmation::Finalized)
                ) {
                    return Ok(true);
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(false)
    }

    pub async fn send(&self, wire: &[u8]) -> Result<Signature, RpcError> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(wire);
        let v = self
            .call(
                "sendTransaction",
                json!([b64, {"encoding": "base64", "skipPreflight": false,
                              "preflightCommitment": self.commitment, "maxRetries": 0}]),
            )
            .await?;
        Signature::from_str(&str_of(v)?).map_err(|e| RpcError::Decode(e.to_string()))
    }

    /// Simulate a signed transaction (signatures are verified).
    pub async fn simulate(&self, wire: &[u8], watch: &[Pubkey]) -> Result<Simulation, RpcError> {
        self.simulate_with(wire, watch, true).await
    }

    /// Simulate a transaction no one has signed yet (signatures are not
    /// verified), as wallets do before showing it.
    pub async fn simulate_unsigned(
        &self,
        wire: &[u8],
        watch: &[Pubkey],
    ) -> Result<Simulation, RpcError> {
        self.simulate_with(wire, watch, false).await
    }

    async fn simulate_with(
        &self,
        wire: &[u8],
        watch: &[Pubkey],
        sig_verify: bool,
    ) -> Result<Simulation, RpcError> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(wire);
        let addrs: Vec<String> = watch.iter().map(ToString::to_string).collect();
        let v = self
            .call(
                "simulateTransaction",
                json!([b64, {"encoding": "base64", "commitment": self.commitment, "sigVerify": sig_verify,
                              "accounts": {"encoding": "base64", "addresses": addrs}}]),
            )
            .await?;
        let r = &v["value"];
        let (post, owners) = match r["accounts"].as_array() {
            Some(a) => (
                a.iter().map(|x| x["lamports"].as_u64()).collect(),
                a.iter()
                    .map(|x| x["owner"].as_str().and_then(|s| s.parse().ok()))
                    .collect(),
            ),
            None => (vec![None; watch.len()], vec![None; watch.len()]),
        };
        Ok(Simulation {
            err: r.get("err").filter(|e| !e.is_null()).cloned(),
            logs: r["logs"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .filter_map(|s| s.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            units_consumed: r["unitsConsumed"].as_u64(),
            post_lamports: post,
            post_owners: owners,
        })
    }

    pub async fn signature_statuses(
        &self,
        sigs: &[Signature],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        let ss: Vec<String> = sigs.iter().map(ToString::to_string).collect();
        let v = self
            .call(
                "getSignatureStatuses",
                json!([ss, {"searchTransactionHistory": true}]),
            )
            .await?;
        let arr = v["value"]
            .as_array()
            .ok_or_else(|| RpcError::Decode("statuses".into()))?;
        Ok(arr
            .iter()
            .map(|s| {
                if s.is_null() {
                    return None;
                }
                Some(SignatureStatus {
                    slot: s["slot"].as_u64().unwrap_or(0),
                    confirmation: match s["confirmationStatus"].as_str() {
                        Some("processed") => Some(Confirmation::Processed),
                        Some("confirmed") => Some(Confirmation::Confirmed),
                        Some("finalized") => Some(Confirmation::Finalized),
                        _ => None,
                    },
                    err: s.get("err").filter(|e| !e.is_null()).cloned(),
                })
            })
            .collect())
    }

    /// Lamports moved by a confirmed transaction for each listed account,
    /// from its own pre/post balances (fees included for the payer).
    pub async fn transaction_deltas(
        &self,
        sig: &Signature,
        keys: &[Pubkey],
    ) -> Result<Vec<i128>, RpcError> {
        #[derive(Deserialize)]
        struct Meta {
            #[serde(rename = "preBalances")]
            pre: Vec<u64>,
            #[serde(rename = "postBalances")]
            post: Vec<u64>,
        }
        let v = self
            .call(
                "getTransaction",
                json!([sig.to_string(), {"commitment": "confirmed", "encoding": "json",
                                         "maxSupportedTransactionVersion": 0}]),
            )
            .await?;
        let meta: Meta = serde_json::from_value(v["meta"].clone())
            .map_err(|e| RpcError::Decode(e.to_string()))?;
        let account_keys: Vec<String> = v["transaction"]["message"]["accountKeys"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Ok(keys
            .iter()
            .map(|k| {
                let ks = k.to_string();
                account_keys
                    .iter()
                    .position(|a| *a == ks)
                    .map(|i| i128::from(meta.post[i]) - i128::from(meta.pre[i]))
                    .unwrap_or(0)
            })
            .collect())
    }
}

/// The `amount` of an SPL Token or Token-2022 account (base layout).
pub fn token_amount(data: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(64..72)?.try_into().ok()?))
}

fn is_retryable(e: &RpcError) -> bool {
    match e {
        RpcError::Transport(_) => true,
        RpcError::Server { code, message, .. } => {
            *code == 429 || *code == -32429 || message.contains("rate limit")
        }
        RpcError::Decode(_) => false,
    }
}

fn str_of(v: Value) -> Result<String, RpcError> {
    v.as_str()
        .map(String::from)
        .ok_or_else(|| RpcError::Decode("expected a string".into()))
}

fn u64_of(v: &Value) -> Result<u64, RpcError> {
    v.as_u64()
        .ok_or_else(|| RpcError::Decode("expected an integer".into()))
}

fn decode_account(v: &Value) -> Result<Option<AccountData>, RpcError> {
    if v.is_null() {
        return Ok(None);
    }
    let data = v["data"][0]
        .as_str()
        .ok_or_else(|| RpcError::Decode("account data".into()))?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| RpcError::Decode(e.to_string()))?;
    let owner = v["owner"]
        .as_str()
        .ok_or_else(|| RpcError::Decode("owner".into()))?;
    Ok(Some(AccountData {
        lamports: u64_of(&v["lamports"])?,
        owner: Pubkey::from_str(owner).map_err(|e| RpcError::Decode(e.to_string()))?,
        data,
        executable: v["executable"].as_bool().unwrap_or(false),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limits_and_dropped_connections_are_retried_but_errors_are_not() {
        assert!(is_retryable(&RpcError::Transport("http 429".into())));
        assert!(is_retryable(&RpcError::Server {
            code: 429,
            message: String::new(),
            data: None
        }));
        assert!(!is_retryable(&RpcError::Server {
            code: -32002,
            message: "simulation failed".into(),
            data: None
        }));
        assert!(!is_retryable(&RpcError::Decode("x".into())));
    }

    #[test]
    fn debug_hides_the_url_path_and_query() {
        let r = Rpc::new(
            "https://rpc.example.com/v1/secret-key?api-key=abc",
            "confirmed",
        );
        assert_eq!(format!("{r:?}"), "Rpc(rpc.example.com)");
    }

    #[test]
    fn decodes_account_json() {
        let v = json!({"lamports": 5, "owner": "11111111111111111111111111111111",
                       "data": ["AQID", "base64"], "executable": false});
        let a = decode_account(&v).unwrap().unwrap();
        assert_eq!((a.lamports, a.data), (5, vec![1, 2, 3]));
        assert!(decode_account(&Value::Null).unwrap().is_none());
    }
}
