//! Signing keys, loaded from keypair files named in the environment. A key's
//! `Debug` shows its role and public key only; the secret never leaves this
//! module except into a signature.

use std::fmt;
use std::path::Path;

use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use zeroize::Zeroize;

/// What a key may be used for. Each role has its own allowlist (`guard.rs`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Epoch operations, bet co-signatures, fee payer for everything.
    Ops,
    /// pump.fun creator: only collects its fees and splits them.
    Creator,
    /// Pre-funded prize wallet: only `settle_bet` and dust to the treasury.
    Payout,
    /// Throwaway devnet/localnet wallets used by the rehearsal kit.
    Rehearsal(String),
    /// An agent role's hot wallet (`attacker`, `defender`, `handler`,
    /// `research:<id>`): pays x402 for open-model calls in USDC, to allowlisted
    /// payees only, and signs sign-in proofs for hosts that take them.
    Agent(String),
    /// Receives the agents' share of creator rewards, swaps SOL to USDC, and
    /// tops the agent wallets up to their caps. Nothing else.
    Funding,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Role::Ops => f.write_str("ops"),
            Role::Creator => f.write_str("creator"),
            Role::Payout => f.write_str("payout"),
            Role::Rehearsal(n) => write!(f, "rehearsal:{n}"),
            Role::Agent(n) => write!(f, "agent:{n}"),
            Role::Funding => f.write_str("funding"),
        }
    }
}

pub struct RoleKey {
    role: Role,
    keypair: Keypair,
}

impl fmt::Debug for RoleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RoleKey({}, {})", self.role, self.keypair.pubkey())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{role} keypair file {path}: {reason}")]
    File {
        role: String,
        path: String,
        reason: String,
    },
}

impl RoleKey {
    /// Load a Solana CLI keypair file (a JSON array of 64 bytes).
    pub fn load(role: Role, path: &Path) -> Result<Self, KeyError> {
        let err = |reason: &str| KeyError::File {
            role: role.to_string(),
            path: path.display().to_string(),
            reason: reason.to_string(),
        };
        let mut text = std::fs::read_to_string(path).map_err(|e| err(&e.kind().to_string()))?;
        let parsed: Result<Vec<u8>, _> = serde_json::from_str(&text);
        text.zeroize();
        let mut bytes = parsed.map_err(|_| err("not a JSON array of bytes"))?;
        let kp =
            Keypair::try_from(bytes.as_slice()).map_err(|_| err("not a valid 64-byte keypair"));
        bytes.zeroize();
        Ok(Self { role, keypair: kp? })
    }

    pub fn from_keypair(role: Role, keypair: Keypair) -> Self {
        Self { role, keypair }
    }

    pub fn role(&self) -> &Role {
        &self.role
    }

    pub fn pubkey(&self) -> Pubkey {
        self.keypair.pubkey()
    }

    /// Sign arbitrary bytes, as a wallet signs a message. Rehearsal wallets
    /// only: arena keys never sign anything but checked transactions.
    pub fn wallet_sign_message(&self, msg: &[u8]) -> Option<solana_signature::Signature> {
        use solana_signer::Signer;
        matches!(self.role, Role::Rehearsal(_)).then(|| self.keypair.sign_message(msg))
    }

    /// Sign a host sign-in proof (Sign-In With Solana text). Agent wallets
    /// only, and only text that is a sign-in message: it moves no money.
    pub fn sign_in_proof(&self, siws_text: &str) -> Option<solana_signature::Signature> {
        use solana_signer::Signer;
        let is_sign_in = siws_text.contains(" wants you to sign in with your Solana account:");
        (matches!(self.role, Role::Agent(_)) && is_sign_in)
            .then(|| self.keypair.sign_message(siws_text.as_bytes()))
    }

    /// Partly sign a transaction message as one of its required signers
    /// (x402: the facilitator is the fee payer and signs later). The message
    /// must pass the guard first; see `x402` in `jlbrk-pay`.
    pub fn sign_message_bytes_checked(
        &self,
        message: &[u8],
    ) -> Option<solana_signature::Signature> {
        use solana_signer::Signer;
        matches!(self.role, Role::Agent(_) | Role::Rehearsal(_))
            .then(|| self.keypair.sign_message(message))
    }

    pub(crate) fn keypair(&self) -> &Keypair {
        &self.keypair
    }
}

/// Write a new throwaway keypair (rehearsal only), mode 0600. Returns its pubkey.
pub fn write_new_keypair(path: &Path) -> std::io::Result<Pubkey> {
    let kp = Keypair::new();
    let mut json = serde_json::to_string(&kp.to_bytes().to_vec()).expect("bytes serialize");
    let res = write_private(path, json.as_bytes());
    json.zeroize();
    res.map(|()| kp.pubkey())
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_a_cli_keypair_and_never_debug_prints_the_secret() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.json");
        let pk = write_new_keypair(&p).unwrap();
        let k = RoleKey::load(Role::Ops, &p).unwrap();
        assert_eq!(k.pubkey(), pk);
        let dbg = format!("{k:?}");
        assert_eq!(dbg, format!("RoleKey(ops, {pk})"));
        assert!(write_new_keypair(&p).is_err(), "never overwrites a key");
    }

    #[test]
    fn a_bad_file_is_reported_without_its_contents() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.json");
        std::fs::write(&p, "[1,2,3]").unwrap();
        let e = RoleKey::load(Role::Payout, &p).unwrap_err().to_string();
        assert!(
            e.contains("payout") && e.contains("not a valid 64-byte keypair"),
            "{e}"
        );
        assert!(!e.contains("1,2,3"));
    }
}
