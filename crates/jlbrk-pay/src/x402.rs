//! x402 on Solana, `exact` scheme (spec v2, with the v1 forms still read).
//!
//! A seller answers an unpaid request with 402 and its requirements (the
//! `PAYMENT-REQUIRED` header in v2, the body in v1). The payer picks an
//! acceptable offer, builds a v0 transaction whose fee payer is the seller's
//! facilitator (`extra.feePayer`) and whose only value movement is one SPL
//! `TransferChecked` of USDC to the seller, signs it as the token owner, and
//! retries with `PAYMENT-SIGNATURE` (v2) or `X-PAYMENT` (v1). The facilitator
//! adds its fee-payer signature and settles; the seller reports the result in
//! `PAYMENT-RESPONSE`.
//!
//! Everything here is pure (no network), so it is tested offline; the
//! facilitator-side checks are here too, for the devnet test seller.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use jlbrk_chain::programs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_message::{VersionedMessage, v0};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;
use std::str::FromStr;

pub const HEADER_REQUIRED: &str = "payment-required";
pub const HEADER_SIGNATURE: &str = "payment-signature";
pub const HEADER_SIGNATURE_V1: &str = "x-payment";
pub const HEADER_RESPONSE: &str = "payment-response";
pub const HEADER_RESPONSE_V1: &str = "x-payment-response";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum X402Error {
    #[error("the 402 carries no readable payment requirements")]
    NoRequirements,
    #[error("no acceptable offer: {0}")]
    NoAcceptableOffer(String),
    #[error("bad payment: {0}")]
    BadPayment(String),
}

/// One way a seller accepts payment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    pub scheme: String,
    pub network: String,
    /// Base units of `asset` (v2 `amount`; v1 `maxAmountRequired`).
    #[serde(alias = "maxAmountRequired")]
    pub amount: String,
    pub asset: String,
    pub pay_to: String,
    #[serde(default)]
    pub max_timeout_seconds: u64,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default)]
    pub extra: Value,
}

impl Requirement {
    pub fn amount_atomic(&self) -> Option<u64> {
        self.amount.parse().ok()
    }

    pub fn fee_payer(&self) -> Option<Pubkey> {
        self.extra["feePayer"]
            .as_str()
            .and_then(|s| Pubkey::from_str(s).ok())
    }
}

/// A seller's 402.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentRequired {
    pub x402_version: u8,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub resource: Value,
    pub accepts: Vec<Requirement>,
}

/// v1 network names for Solana, by CAIP-2 id.
pub fn v1_network_name(caip2: &str) -> Option<&'static str> {
    match caip2 {
        jlbrk_core::config::SOLANA_MAINNET_CAIP2 => Some("solana"),
        jlbrk_core::config::SOLANA_DEVNET_CAIP2 => Some("solana-devnet"),
        _ => None,
    }
}

/// Read the requirements from the v2 header or the v1 body.
pub fn parse_required(header: Option<&str>, body: &str) -> Result<PaymentRequired, X402Error> {
    if let Some(h) = header
        && let Ok(bytes) = B64.decode(h.trim())
        && let Ok(p) = serde_json::from_slice::<PaymentRequired>(&bytes)
    {
        return Ok(p);
    }
    serde_json::from_str::<PaymentRequired>(body).map_err(|_| X402Error::NoRequirements)
}

/// What a payer will accept.
#[derive(Clone, Debug)]
pub struct Policy {
    /// CAIP-2 network id.
    pub network: String,
    pub mint: Pubkey,
    /// Allowlisted payee owners for this provider.
    pub payees: Vec<Pubkey>,
    /// The most one request may cost, in base units.
    pub max_atomic: u64,
}

/// Pick the offer to pay: `exact`, this network (CAIP-2 or the v1 name),
/// this mint, an allowlisted payee, within the cap, with a fee payer.
pub fn select<'a>(req: &'a PaymentRequired, policy: &Policy) -> Result<&'a Requirement, X402Error> {
    let v1 = v1_network_name(&policy.network);
    let mut why = Vec::new();
    for r in &req.accepts {
        let network_ok = r.network == policy.network || Some(r.network.as_str()) == v1;
        let payee_ok = Pubkey::from_str(&r.pay_to)
            .map(|p| policy.payees.contains(&p))
            .unwrap_or(false);
        let amount = r.amount_atomic();
        let problem = if r.scheme != "exact" {
            Some(format!("scheme {}", r.scheme))
        } else if !network_ok {
            Some(format!("network {}", r.network))
        } else if r.asset != policy.mint.to_string() {
            Some(format!("asset {}", r.asset))
        } else if !payee_ok {
            Some(format!("payee {} is not allowlisted", r.pay_to))
        } else if amount.is_none() {
            Some("unreadable amount".into())
        } else if amount.unwrap_or(u64::MAX) > policy.max_atomic {
            Some(format!(
                "price {} is over the per-request cap {}",
                r.amount, policy.max_atomic
            ))
        } else if r.fee_payer().is_none() {
            Some("no feePayer".into())
        } else {
            None
        };
        match problem {
            None => return Ok(r),
            Some(p) => why.push(p),
        }
    }
    Err(X402Error::NoAcceptableOffer(if why.is_empty() {
        "the seller offered nothing".into()
    } else {
        why.join("; ")
    }))
}

/// The instructions an `exact` Solana payment carries: compute budget, one
/// `TransferChecked` of `amount` from `owner`'s USDC account to `pay_to`'s,
/// and a memo with a fresh nonce (so two payments are never identical).
pub fn payment_instructions(
    owner: &Pubkey,
    mint: &Pubkey,
    decimals: u8,
    pay_to: &Pubkey,
    amount: u64,
    nonce: &str,
) -> Vec<Instruction> {
    let source = programs::associated_token_address(owner, mint, &programs::TOKEN);
    let dest = programs::associated_token_address(pay_to, mint, &programs::TOKEN);
    vec![
        programs::compute_unit_limit(20_000),
        programs::compute_unit_price(1),
        programs::transfer_checked(
            &programs::TOKEN,
            &source,
            mint,
            &dest,
            owner,
            amount,
            decimals,
        ),
        programs::memo(nonce),
    ]
}

/// A v0 transaction for `instructions` paid by `fee_payer`, with empty
/// signature slots. Returns it and the message bytes to sign.
pub fn unsigned_v0(
    fee_payer: &Pubkey,
    instructions: &[Instruction],
    blockhash: Hash,
) -> Result<(VersionedTransaction, Vec<u8>), X402Error> {
    let msg = v0::Message::try_compile(fee_payer, instructions, &[], blockhash)
        .map_err(|e| X402Error::BadPayment(e.to_string()))?;
    let n = usize::from(msg.header.num_required_signatures);
    let message = VersionedMessage::V0(msg);
    let bytes = message.serialize();
    Ok((
        VersionedTransaction {
            signatures: vec![Signature::default(); n],
            message,
        },
        bytes,
    ))
}

/// Put `signer`'s signature in its slot.
pub fn place_signature(
    tx: &mut VersionedTransaction,
    signer: &Pubkey,
    sig: Signature,
) -> Result<(), X402Error> {
    let keys = tx.message.static_account_keys();
    let n = tx.signatures.len();
    let i = keys[..n.min(keys.len())]
        .iter()
        .position(|k| k == signer)
        .ok_or_else(|| X402Error::BadPayment(format!("{signer} is not a signer")))?;
    tx.signatures[i] = sig;
    Ok(())
}

pub fn encode_tx(tx: &VersionedTransaction) -> Result<String, X402Error> {
    bincode::serialize(tx)
        .map(|b| B64.encode(b))
        .map_err(|e| X402Error::BadPayment(e.to_string()))
}

pub fn decode_tx(b64: &str) -> Result<VersionedTransaction, X402Error> {
    let bytes = B64
        .decode(b64.trim())
        .map_err(|e| X402Error::BadPayment(e.to_string()))?;
    bincode::deserialize(&bytes).map_err(|e| X402Error::BadPayment(e.to_string()))
}

/// The header that pays `accepted` with `tx_b64`: (name, value).
pub fn payment_header(
    version: u8,
    accepted: &Requirement,
    resource: &Value,
    tx_b64: &str,
) -> (String, String) {
    if version >= 2 {
        let payload = json!({
            "x402Version": 2,
            "resource": resource,
            "accepted": accepted,
            "payload": {"transaction": tx_b64},
        });
        (HEADER_SIGNATURE.into(), B64.encode(payload.to_string()))
    } else {
        let payload = json!({
            "x402Version": 1,
            "scheme": accepted.scheme,
            "network": accepted.network,
            "payload": {"transaction": tx_b64},
        });
        (HEADER_SIGNATURE_V1.into(), B64.encode(payload.to_string()))
    }
}

/// A seller's settlement report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settlement {
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub transaction: Option<String>,
    #[serde(default)]
    pub network: Option<String>,
    #[serde(default)]
    pub payer: Option<String>,
    #[serde(default)]
    pub error_reason: Option<String>,
}

pub fn parse_settlement(header: &str) -> Option<Settlement> {
    let bytes = B64.decode(header.trim()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn encode_settlement(s: &Settlement) -> String {
    B64.encode(serde_json::to_vec(s).unwrap_or_default())
}

pub fn encode_required(p: &PaymentRequired) -> String {
    B64.encode(serde_json::to_vec(p).unwrap_or_default())
}

/// A payment payload as a seller receives it.
#[derive(Clone, Debug)]
pub struct ReceivedPayment {
    pub version: u8,
    pub tx: VersionedTransaction,
}

/// Read a payment header (v2 `PAYMENT-SIGNATURE` or v1 `X-PAYMENT`).
pub fn parse_payment_header(value: &str) -> Result<ReceivedPayment, X402Error> {
    let bytes = B64
        .decode(value.trim())
        .map_err(|e| X402Error::BadPayment(e.to_string()))?;
    let v: Value =
        serde_json::from_slice(&bytes).map_err(|e| X402Error::BadPayment(e.to_string()))?;
    let version = v["x402Version"].as_u64().unwrap_or(1) as u8;
    let tx = v["payload"]["transaction"]
        .as_str()
        .ok_or_else(|| X402Error::BadPayment("no transaction".into()))?;
    Ok(ReceivedPayment {
        version,
        tx: decode_tx(tx)?,
    })
}

/// Facilitator-side check of an `exact` Solana payment: our fee payer in the
/// first slot and in no instruction; only compute budget, one
/// `TransferChecked` of at least `amount` of `mint` into `pay_to`'s account,
/// and memos; and a valid signature from the token owner. Returns the
/// transfer.
pub fn verify_payment(
    tx: &VersionedTransaction,
    fee_payer: &Pubkey,
    mint: &Pubkey,
    pay_to: &Pubkey,
    amount: u64,
) -> Result<programs::TokenTransfer, X402Error> {
    let bad = |m: &str| X402Error::BadPayment(m.to_string());
    let keys = tx.message.static_account_keys();
    if keys.first() != Some(fee_payer) {
        return Err(bad("the fee payer is not the facilitator"));
    }
    let mut transfer = None;
    for ci in tx.message.instructions() {
        let program = *keys
            .get(usize::from(ci.program_id_index))
            .ok_or_else(|| bad("bad program index"))?;
        let accounts: Vec<Pubkey> = ci
            .accounts
            .iter()
            .map(|i| {
                keys.get(usize::from(*i))
                    .copied()
                    .ok_or_else(|| bad("bad account index"))
            })
            .collect::<Result<_, _>>()?;
        if accounts.contains(fee_payer) {
            return Err(bad("the fee payer appears in an instruction"));
        }
        if program == programs::COMPUTE_BUDGET || program == programs::MEMO {
            continue;
        }
        let ix = Instruction {
            program_id: program,
            accounts: accounts
                .iter()
                .map(|k| solana_instruction::AccountMeta::new(*k, false))
                .collect(),
            data: ci.data.clone(),
        };
        match programs::as_transfer_checked(&ix) {
            Some(t) if transfer.is_none() => transfer = Some(t),
            _ => return Err(bad("an instruction other than one transfer")),
        }
    }
    let t = transfer.ok_or_else(|| bad("no transfer"))?;
    let dest = programs::associated_token_address(pay_to, mint, &programs::TOKEN);
    if t.mint != *mint || t.dest != dest || t.amount < amount {
        return Err(bad("the transfer is not the price to the seller"));
    }
    // The owner's signature must be present and valid.
    let msg = tx.message.serialize();
    let n = tx.signatures.len();
    let i = keys[..n.min(keys.len())]
        .iter()
        .position(|k| *k == t.owner)
        .ok_or_else(|| bad("the owner is not a signer"))?;
    if !tx.signatures[i].verify(t.owner.as_ref(), &msg) {
        return Err(bad("the owner's signature does not verify"));
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_keypair::Keypair;
    use solana_signer::Signer;

    fn offer(pay_to: &Pubkey, mint: &Pubkey, fee_payer: &Pubkey, amount: u64) -> Requirement {
        Requirement {
            scheme: "exact".into(),
            network: jlbrk_core::config::SOLANA_DEVNET_CAIP2.into(),
            amount: amount.to_string(),
            asset: mint.to_string(),
            pay_to: pay_to.to_string(),
            max_timeout_seconds: 60,
            resource: None,
            extra: json!({"feePayer": fee_payer.to_string()}),
        }
    }

    #[test]
    fn requirements_parse_from_the_v2_header_and_the_v1_body() {
        let (p, m, f) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let req = PaymentRequired {
            x402_version: 2,
            error: None,
            resource: json!({"url": "https://seller/v1/chat/completions"}),
            accepts: vec![offer(&p, &m, &f, 2000)],
        };
        let header = encode_required(&req);
        assert_eq!(parse_required(Some(&header), "").unwrap(), req);
        let v1 = format!(
            r#"{{"x402Version":1,"error":"X-PAYMENT header is required","accepts":[{{"scheme":"exact","network":"solana-devnet","maxAmountRequired":"1500","resource":"https://s/r","asset":"{m}","payTo":"{p}","maxTimeoutSeconds":60,"extra":{{"feePayer":"{f}"}}}}]}}"#
        );
        let got = parse_required(None, &v1).unwrap();
        assert_eq!(got.x402_version, 1);
        assert_eq!(got.accepts[0].amount_atomic(), Some(1500));
        assert_eq!(parse_required(None, "nope"), Err(X402Error::NoRequirements));
    }

    #[test]
    fn the_policy_refuses_strangers_other_mints_and_overpricing() {
        let (p, m, f) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let policy = Policy {
            network: jlbrk_core::config::SOLANA_DEVNET_CAIP2.into(),
            mint: m,
            payees: vec![p],
            max_atomic: 50_000,
        };
        let pr = |o: Requirement| PaymentRequired {
            x402_version: 2,
            error: None,
            resource: Value::Null,
            accepts: vec![o],
        };
        assert!(select(&pr(offer(&p, &m, &f, 2000)), &policy).is_ok());
        let stranger = pr(offer(&Pubkey::new_unique(), &m, &f, 2000));
        assert!(
            matches!(select(&stranger, &policy), Err(X402Error::NoAcceptableOffer(w)) if w.contains("allowlisted"))
        );
        assert!(select(&pr(offer(&p, &Pubkey::new_unique(), &f, 2000)), &policy).is_err());
        let dear = pr(offer(&p, &m, &f, 60_000));
        assert!(
            matches!(select(&dear, &policy), Err(X402Error::NoAcceptableOffer(w)) if w.contains("cap"))
        );
        let mut upto = offer(&p, &m, &f, 10);
        upto.scheme = "upto".into();
        assert!(select(&pr(upto), &policy).is_err());
        let mut base = offer(&p, &m, &f, 10);
        base.network = "eip155:8453".into();
        assert!(select(&pr(base), &policy).is_err());
    }

    #[test]
    fn a_payment_round_trips_and_the_facilitator_check_holds() {
        let owner = Keypair::new();
        let (seller, mint, facilitator) =
            (Pubkey::new_unique(), Pubkey::new_unique(), Keypair::new());
        let ixs = payment_instructions(&owner.pubkey(), &mint, 6, &seller, 2000, "n1");
        let (mut tx, msg) =
            unsigned_v0(&facilitator.pubkey(), &ixs, Hash::new_from_array([7; 32])).unwrap();
        assert_eq!(tx.signatures.len(), 2);
        place_signature(&mut tx, &owner.pubkey(), owner.sign_message(&msg)).unwrap();
        let o = offer(&seller, &mint, &facilitator.pubkey(), 2000);
        let (name, value) = payment_header(2, &o, &Value::Null, &encode_tx(&tx).unwrap());
        assert_eq!(name, HEADER_SIGNATURE);
        let got = parse_payment_header(&value).unwrap();
        assert_eq!(got.version, 2);
        let t = verify_payment(&got.tx, &facilitator.pubkey(), &mint, &seller, 2000).unwrap();
        assert_eq!((t.owner, t.amount), (owner.pubkey(), 2000));
        // Underpaying, paying someone else or a forged signature fail.
        assert!(verify_payment(&got.tx, &facilitator.pubkey(), &mint, &seller, 2001).is_err());
        assert!(
            verify_payment(
                &got.tx,
                &facilitator.pubkey(),
                &mint,
                &Pubkey::new_unique(),
                1
            )
            .is_err()
        );
        let mut forged = got.tx.clone();
        let impostor = Keypair::new();
        place_signature(&mut forged, &owner.pubkey(), impostor.sign_message(&msg)).unwrap();
        assert!(verify_payment(&forged, &facilitator.pubkey(), &mint, &seller, 2000).is_err());
        // A settlement header round-trips.
        let s = Settlement {
            success: true,
            transaction: Some("sig".into()),
            network: Some("solana-devnet".into()),
            payer: Some(owner.pubkey().to_string()),
            error_reason: None,
        };
        assert_eq!(parse_settlement(&encode_settlement(&s)), Some(s));
    }
}
