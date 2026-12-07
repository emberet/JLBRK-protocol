//! Build, check, simulate, sign, send and confirm legacy transactions.

use std::time::Duration;

use solana_hash::Hash;
use solana_instruction::Instruction;
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::Transaction;

use crate::guard::{Guard, GuardError};
use crate::keys::RoleKey;
use crate::rpc::{Confirmation, Rpc, RpcError};
use crate::wallet_bet::Checked;

#[derive(Debug, thiserror::Error)]
pub enum TxError {
    #[error(transparent)]
    Guard(#[from] GuardError),
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("transaction needs a signature from {0}, which this call does not hold")]
    MissingSigner(Pubkey),
    #[error("signing failed: {0}")]
    Sign(String),
    #[error("simulation failed: {err}\n{logs}")]
    Simulation { err: String, logs: String },
    #[error("{key} would spend {spend} lamports, above its cap of {cap}")]
    SpendCap { key: Pubkey, spend: u64, cap: u64 },
    #[error("transaction {0} failed on-chain: {1}")]
    Failed(Signature, String),
    #[error("malformed transaction: {0}")]
    Malformed(String),
    #[error("transaction {0} expired before confirming; it is safe to rebuild")]
    Expired(Signature),
}

/// A confirmed transaction.
#[derive(Clone, Debug)]
pub struct Landed {
    pub signature: Signature,
    pub slot: u64,
}

/// A signed transaction that has not been sent: its signature is known
/// before it lands, so callers can persist it first (write-ahead).
pub struct Prepared {
    pub signature: Signature,
    pub last_valid_block_height: u64,
    wire: Vec<u8>,
}

pub struct Sender {
    pub rpc: Rpc,
    pub guard: Guard,
}

impl Sender {
    pub fn new(rpc: Rpc, guard: Guard) -> Self {
        Self { rpc, guard }
    }

    /// Check, simulate and sign. `payer` signs first and pays the fee; every
    /// key in `signers` is checked against its role. `caps` bounds how many
    /// lamports each listed key may lose in this transaction (fees included).
    pub async fn prepare(
        &self,
        ixs: &[Instruction],
        payer: &RoleKey,
        signers: &[&RoleKey],
        caps: &[(Pubkey, u64)],
    ) -> Result<Prepared, TxError> {
        let mut all: Vec<&RoleKey> = vec![payer];
        all.extend(
            signers
                .iter()
                .copied()
                .filter(|k| k.pubkey() != payer.pubkey()),
        );
        let roles: Vec<_> = all.iter().map(|k| (k.pubkey(), k.role().clone())).collect();
        self.guard.check(ixs, &roles)?;

        let (blockhash, last_valid_block_height) = self.rpc.latest_blockhash().await?;
        let tx = sign(ixs, &all, blockhash)?;
        let wire = bincode::serialize(&tx).map_err(|e| TxError::Sign(e.to_string()))?;

        let watch: Vec<Pubkey> = caps.iter().map(|(k, _)| *k).collect();
        let pre = self.rpc.accounts(&watch).await?;
        let sim = self.rpc.simulate(&wire, &watch).await?;
        if let Some(err) = sim.err {
            return Err(TxError::Simulation {
                err: err.to_string(),
                logs: sim.logs.join("\n"),
            });
        }
        for (i, (key, cap)) in caps.iter().enumerate() {
            let before = pre[i].as_ref().map(|a| a.lamports).unwrap_or(0);
            let after = sim.post_lamports.get(i).copied().flatten().unwrap_or(0);
            let spend = before.saturating_sub(after);
            if spend > *cap {
                return Err(TxError::SpendCap {
                    key: *key,
                    spend,
                    cap: *cap,
                });
            }
        }
        Ok(Prepared {
            signature: tx.signatures[0],
            last_valid_block_height,
            wire,
        })
    }

    /// Send a prepared transaction and wait for `confirmed`. On `Expired` the
    /// transaction can no longer land, so a rebuild cannot double-apply it.
    pub async fn submit(&self, p: &Prepared) -> Result<Landed, TxError> {
        let sig = match self.rpc.send(&p.wire).await {
            Ok(s) => s,
            // Already processed (a resend): fall through to the status check.
            Err(RpcError::Server { message, .. }) if message.contains("already been processed") => {
                p.signature
            }
            Err(e) => return Err(e.into()),
        };
        debug_assert_eq!(sig, p.signature);
        let mut resend = 0u32;
        loop {
            if let Some(Some(st)) = self.rpc.signature_statuses(&[p.signature]).await?.first() {
                if let Some(err) = &st.err {
                    return Err(TxError::Failed(p.signature, err.to_string()));
                }
                if matches!(
                    st.confirmation,
                    Some(Confirmation::Confirmed | Confirmation::Finalized)
                ) {
                    return Ok(Landed {
                        signature: p.signature,
                        slot: st.slot,
                    });
                }
            }
            // Check expiry every few polls: public RPCs rate-limit hard.
            let expired =
                resend % 4 == 3 && self.rpc.block_height().await? > p.last_valid_block_height;
            if expired {
                // It may have landed in the final valid block and still be
                // confirming; only a signature the cluster has never seen is
                // reported as expired.
                let seen = matches!(
                    self.rpc.signature_statuses(&[p.signature]).await?.first(),
                    Some(Some(_))
                );
                if !seen {
                    return Err(TxError::Expired(p.signature));
                }
            }
            tokio::time::sleep(Duration::from_millis(700)).await;
            resend += 1;
            if !expired && resend.is_multiple_of(5) {
                let _ = self.rpc.send(&p.wire).await;
            }
        }
    }

    /// Co-sign a wallet-signed bet that passed [`crate::wallet_bet::check`].
    /// Checks the instructions against the co-signer's role again, verifies
    /// every signature already on it, adds ours, then simulates under `caps`.
    /// The co-signer must still be a plain System account afterwards.
    pub async fn cosign(
        &self,
        checked: Checked,
        cosigner: &RoleKey,
        last_valid_block_height: u64,
        caps: &[(Pubkey, u64)],
    ) -> Result<Prepared, TxError> {
        if checked.cosigner() != cosigner.pubkey() {
            return Err(TxError::MissingSigner(cosigner.pubkey()));
        }
        let mut tx = checked.into_transaction();
        let ixs = decompile(&tx.message)?;
        self.guard
            .check(&ixs, &[(cosigner.pubkey(), cosigner.role().clone())])?;
        let data = tx.message_data();
        let required = usize::from(tx.message.header.num_required_signatures);
        if tx.signatures.len() != required {
            return Err(TxError::Sign("wrong number of signatures".into()));
        }
        let mut ours = None;
        for i in 0..required {
            let key = tx.message.account_keys[i];
            if key == cosigner.pubkey() {
                ours = Some(i);
            } else if !tx.signatures[i].verify(key.as_ref(), &data) {
                return Err(TxError::Sign(format!(
                    "missing or invalid signature from {key}"
                )));
            }
        }
        let i = ours.ok_or(TxError::MissingSigner(cosigner.pubkey()))?;
        if i == 0 {
            return Err(TxError::Sign(
                "the co-signer must not be the fee payer".into(),
            ));
        }
        let bh = tx.message.recent_blockhash.clone();
        tx.try_partial_sign(&[cosigner.keypair()], bh)
            .map_err(|e| TxError::Sign(e.to_string()))?;
        let wire = bincode::serialize(&tx).map_err(|e| TxError::Sign(e.to_string()))?;
        let mut watch: Vec<Pubkey> = caps.iter().map(|(k, _)| *k).collect();
        if !watch.contains(&cosigner.pubkey()) {
            watch.push(cosigner.pubkey());
        }
        let pre = self.rpc.accounts(&watch).await?;
        let sim = self.rpc.simulate(&wire, &watch).await?;
        if let Some(err) = sim.err {
            return Err(TxError::Simulation {
                err: err.to_string(),
                logs: sim.logs.join("\n"),
            });
        }
        for (i, (key, cap)) in caps.iter().enumerate() {
            let before = pre[i].as_ref().map(|a| a.lamports).unwrap_or(0);
            let after = sim.post_lamports.get(i).copied().flatten().unwrap_or(0);
            let spend = before.saturating_sub(after);
            if spend > *cap {
                return Err(TxError::SpendCap {
                    key: *key,
                    spend,
                    cap: *cap,
                });
            }
        }
        // A lamport cap alone would miss the account being reassigned.
        let at = watch
            .iter()
            .position(|k| *k == cosigner.pubkey())
            .unwrap_or_default();
        if sim.post_owners.get(at).copied().flatten() != Some(crate::programs::SYSTEM) {
            return Err(TxError::Sign(
                "the co-signer would not stay a System account".into(),
            ));
        }
        Ok(Prepared {
            signature: tx.signatures[0],
            last_valid_block_height,
            wire,
        })
    }

    pub async fn send(
        &self,
        ixs: &[Instruction],
        payer: &RoleKey,
        signers: &[&RoleKey],
        caps: &[(Pubkey, u64)],
    ) -> Result<Landed, TxError> {
        let p = self.prepare(ixs, payer, signers, caps).await?;
        self.submit(&p).await
    }
}

fn sign(ixs: &[Instruction], keys: &[&RoleKey], blockhash: Hash) -> Result<Transaction, TxError> {
    let payer = keys[0].pubkey();
    let msg = Message::new_with_blockhash(ixs, Some(&payer), &blockhash);
    let required = usize::from(msg.header.num_required_signatures);
    let mut ordered = Vec::with_capacity(required);
    for k in &msg.account_keys[..required] {
        let key = keys
            .iter()
            .find(|r| r.pubkey() == *k)
            .ok_or(TxError::MissingSigner(*k))?;
        ordered.push(key.keypair());
    }
    let mut tx = Transaction::new_unsigned(msg);
    tx.try_sign(&ordered, blockhash)
        .map_err(|e| TxError::Sign(e.to_string()))?;
    Ok(tx)
}

/// A legacy message's instructions with each account's signer and writable
/// flags. Refuses a message whose counts or indices are out of range.
pub fn decompile(msg: &Message) -> Result<Vec<Instruction>, TxError> {
    crate::wallet_bet::check_message(msg).map_err(TxError::Malformed)?;
    Ok(msg
        .instructions
        .iter()
        .map(|ci| Instruction {
            program_id: msg.account_keys[usize::from(ci.program_id_index)],
            accounts: ci
                .accounts
                .iter()
                .map(|&a| {
                    let i = usize::from(a);
                    solana_instruction::AccountMeta {
                        pubkey: msg.account_keys[i],
                        is_signer: msg.is_signer(i),
                        is_writable: header_writable(msg, i),
                    }
                })
                .collect(),
            data: ci.data.clone(),
        })
        .collect())
}

/// Writability as the message header encodes it (signed keys first, then
/// unsigned; read-only ones last within each group). Out-of-range counts read
/// as read-only rather than panicking.
pub(crate) fn header_writable(msg: &Message, i: usize) -> bool {
    let h = msg.header;
    let signed = usize::from(h.num_required_signatures);
    if i < signed {
        i < signed.saturating_sub(usize::from(h.num_readonly_signed_accounts))
    } else {
        i < msg
            .account_keys
            .len()
            .saturating_sub(usize::from(h.num_readonly_unsigned_accounts))
    }
}

/// An unsigned legacy transaction for a wallet to sign (it pays the fee).
pub fn unsigned(ixs: &[Instruction], fee_payer: &Pubkey, blockhash: Hash) -> Vec<u8> {
    let msg = Message::new_with_blockhash(ixs, Some(fee_payer), &blockhash);
    bincode::serialize(&Transaction::new_unsigned(msg)).expect("serialize")
}

/// Add a rehearsal wallet's signature to a transaction the API built, as a
/// browser wallet would. Refuses arena keys.
pub fn wallet_sign_transaction(wire: &[u8], key: &RoleKey) -> Result<Vec<u8>, TxError> {
    if !matches!(key.role(), crate::keys::Role::Rehearsal(_)) {
        return Err(TxError::Sign("only rehearsal wallets sign here".into()));
    }
    let mut tx = parse_transaction(wire)?;
    let bh = tx.message.recent_blockhash.clone();
    tx.try_partial_sign(&[key.keypair()], bh)
        .map_err(|e| TxError::Sign(e.to_string()))?;
    bincode::serialize(&tx).map_err(|e| TxError::Sign(e.to_string()))
}

pub fn parse_transaction(wire: &[u8]) -> Result<Transaction, TxError> {
    if wire.len() > 1232 {
        return Err(TxError::Sign(
            "transaction above the 1232-byte packet limit".into(),
        ));
    }
    crate::wallet_bet::refuse_versioned(wire).map_err(|e| TxError::Malformed(e.to_string()))?;
    bincode::deserialize(wire).map_err(|_| TxError::Sign("not a legacy transaction".into()))
}

/// Sign without the network (tests and offline checks).
pub fn sign_offline(
    ixs: &[Instruction],
    keys: &[&RoleKey],
    blockhash: Hash,
) -> Result<Vec<u8>, TxError> {
    let tx = sign(ixs, keys, blockhash)?;
    bincode::serialize(&tx).map_err(|e| TxError::Sign(e.to_string()))
}

/// Verify a wallet's ed25519 signature over a message (Terms acceptance).
pub fn verify_wallet_signature(wallet: &Pubkey, message: &[u8], signature: &Signature) -> bool {
    signature.verify(wallet.as_ref(), message)
}

#[cfg(test)]
mod tests {
    use solana_keypair::Keypair;
    use solana_signer::Signer;

    use super::*;
    use crate::keys::Role;
    use crate::programs;

    #[test]
    fn signs_in_message_order_and_refuses_a_missing_signer() {
        let ops = RoleKey::from_keypair(Role::Ops, Keypair::new());
        let creator = RoleKey::from_keypair(Role::Creator, Keypair::new());
        let to = Pubkey::new_unique();
        let ix = programs::transfer(&creator.pubkey(), &to, 1);
        let wire = sign_offline(
            std::slice::from_ref(&ix),
            &[&ops, &creator],
            Hash::default(),
        )
        .unwrap();
        let tx: Transaction = bincode::deserialize(&wire).unwrap();
        assert_eq!(tx.signatures.len(), 2);
        assert_eq!(tx.message.account_keys[0], ops.pubkey(), "ops pays the fee");
        assert!(tx.verify().is_ok());
        assert!(matches!(
            sign_offline(&[ix], &[&ops], Hash::default()),
            Err(TxError::MissingSigner(k)) if k == creator.pubkey()
        ));
    }

    #[test]
    fn decompile_round_trips_signer_and_writable_flags() {
        let ops = RoleKey::from_keypair(Role::Ops, Keypair::new());
        let wallet = Keypair::new();
        let ix = Instruction {
            program_id: Pubkey::new_unique(),
            accounts: vec![
                solana_instruction::AccountMeta::new_readonly(wallet.pubkey(), true),
                solana_instruction::AccountMeta::new(ops.pubkey(), true),
                solana_instruction::AccountMeta::new_readonly(Pubkey::new_unique(), false),
            ],
            data: vec![9, 9],
        };
        let wire = unsigned(std::slice::from_ref(&ix), &wallet.pubkey(), Hash::default());
        let tx = parse_transaction(&wire).unwrap();
        let back = decompile(&tx.message).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].program_id, ix.program_id);
        assert_eq!(back[0].data, ix.data);
        for (a, b) in back[0].accounts.iter().zip(&ix.accounts) {
            assert_eq!((a.pubkey, a.is_signer), (b.pubkey, b.is_signer));
        }
        // The fee payer is writable even though the instruction marked it read-only.
        assert!(back[0].accounts[0].is_writable);
        assert!(!back[0].accounts[2].is_writable);
        assert!(parse_transaction(&[0u8; 1300]).is_err());
    }

    #[test]
    fn verifies_wallet_message_signatures() {
        let kp = Keypair::new();
        let msg = b"JLBRK terms 2026-11-26-1";
        let sig = kp.sign_message(msg);
        assert!(verify_wallet_signature(&kp.pubkey(), msg, &sig));
        assert!(!verify_wallet_signature(&kp.pubkey(), b"other", &sig));
    }
}
