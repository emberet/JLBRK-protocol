//! Venice: x402 tops up a prepaid balance (Solana USDC, minimum $5 as of
//! 2026-12-06), and each request then carries a Sign-In-With-X proof signed
//! by the paying wallet.
//!
//! The header mirrors Venice's official client (`X-Sign-In-With-X`, base64
//! JSON of address, message, signature, timestamp, chain), with Solana's
//! ed25519 signature in base58 and a Sign-In-With-Solana message (CAIP-122
//! text, `Chain ID` the bare reference). Venice documents Solana sign-in but
//! its client only ships the EVM form, so the exact Solana text is checked on
//! the first live call (`jlbrk-ctl pay probe-venice`, the owner's step).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, SecondsFormat, Utc};
use jlbrk_chain::keys::RoleKey;
use serde_json::json;

pub const HEADER: &str = "SIGN-IN-WITH-X";
pub const STATEMENT: &str = "Sign in to Venice AI";
/// Validity of one proof (Venice rejects older ones).
pub const EXPIRY_SECS: i64 = 300;

/// The Sign-In-With-Solana message.
pub fn message(
    domain: &str,
    address: &str,
    uri: &str,
    chain_ref: &str,
    nonce: &str,
    issued: DateTime<Utc>,
) -> String {
    let at = |t: DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Millis, true);
    format!(
        "{domain} wants you to sign in with your Solana account:\n{address}\n\n{STATEMENT}\n\n\
         URI: {uri}\nVersion: 1\nChain ID: {chain_ref}\nNonce: {nonce}\nIssued At: {}\n\
         Expiration Time: {}",
        at(issued),
        at(issued + chrono::Duration::seconds(EXPIRY_SECS)),
    )
}

/// A fresh, single-use sign-in header for `uri` at `domain`.
pub fn sign_in_header(
    key: &RoleKey,
    network: &str,
    domain: &str,
    uri: &str,
    now: DateTime<Utc>,
) -> Result<(String, String), String> {
    let mut n = [0u8; 8];
    getrandom::fill(&mut n).map_err(|e| e.to_string())?;
    let nonce = hex::encode(n);
    let chain_ref = network.strip_prefix("solana:").unwrap_or(network);
    let address = key.pubkey().to_string();
    let text = message(domain, &address, uri, chain_ref, &nonce, now);
    let sig = key
        .sign_in_proof(&text)
        .ok_or("only agent wallets sign sign-in proofs")?;
    let value = json!({
        "address": address,
        "message": text,
        "signature": sig.to_string(),
        "timestamp": now.timestamp_millis(),
        "chainId": network,
        "type": "ed25519",
    });
    Ok((HEADER.into(), B64.encode(value.to_string())))
}

/// Does a 402 from a paid route mean the prepaid balance is too low?
pub fn is_low_balance(status: u16, body: &str) -> bool {
    status == 402 && body.to_lowercase().contains("balance")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jlbrk_chain::keys::Role;
    use solana_keypair::Keypair;
    use solana_signature::Signature;
    use std::str::FromStr;

    #[test]
    fn the_sign_in_header_carries_a_verifiable_solana_proof() {
        let key = RoleKey::from_keypair(Role::Agent("defender".into()), Keypair::new());
        let now = DateTime::parse_from_rfc3339("2026-12-06T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let (name, value) = sign_in_header(
            &key,
            jlbrk_core::config::SOLANA_MAINNET_CAIP2,
            "api.venice.ai",
            "https://api.venice.ai/api/v1/chat/completions",
            now,
        )
        .unwrap();
        assert_eq!(name, HEADER);
        let v: serde_json::Value = serde_json::from_slice(&B64.decode(value).unwrap()).unwrap();
        let text = v["message"].as_str().unwrap();
        assert!(text.starts_with("api.venice.ai wants you to sign in with your Solana account:\n"));
        assert!(text.contains("\nChain ID: 5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp\n"));
        assert!(text.contains("Issued At: 2026-12-06T12:00:00.000Z"));
        assert!(text.ends_with("Expiration Time: 2026-12-06T12:05:00.000Z"));
        let sig = Signature::from_str(v["signature"].as_str().unwrap()).unwrap();
        assert!(sig.verify(key.pubkey().as_ref(), text.as_bytes()));
        assert_eq!(v["type"], "ed25519");
        // Each proof is single use: a second header has a new nonce.
        let (_, again) = sign_in_header(&key, "solana:x", "d", "u", now).unwrap();
        assert_ne!(value_nonce(&again), value_nonce(&B64.encode(v.to_string())));
    }

    fn value_nonce(b64: &str) -> String {
        let v: serde_json::Value = serde_json::from_slice(&B64.decode(b64).unwrap()).unwrap();
        v["message"]
            .as_str()
            .unwrap()
            .lines()
            .find(|l| l.starts_with("Nonce: "))
            .unwrap()
            .to_string()
    }

    #[test]
    fn low_balance_is_told_apart_from_other_402s() {
        assert!(is_low_balance(
            402,
            r#"{"error":"Not enough spendable balance"}"#
        ));
        assert!(!is_low_balance(
            402,
            r#"{"error":"Authentication required"}"#
        ));
        assert!(!is_low_balance(401, "balance"));
    }
}
