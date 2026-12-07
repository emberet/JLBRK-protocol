//! Bets that a browser wallet signed: the only transactions ops co-signs for
//! someone else, so the only place a stranger hands us bytes to sign.
//!
//! Wallets change what they are given. Phantom appends Lighthouse assertions
//! (read-only checks that make a transaction fail if balances move
//! unexpectedly) and adds or adjusts Compute Budget fee instructions; other
//! wallets do the same or less. [`check`] accepts exactly:
//!
//! - one `place_bet`, identical to the one we would build for this wallet,
//!   this match and one side: data, accounts, and each account's signer and
//!   writable flag;
//! - at most one each of the Compute Budget limit, price and loaded-data
//!   limit, with the priority fee under [`MAX_PRIORITY_FEE_LAMPORTS`];
//! - at most [`MAX_LIGHTHOUSE`] Lighthouse assert instructions with at most
//!   [`MAX_LIGHTHOUSE_ACCOUNTS`] accounts each;
//!
//! with exactly two signers (the wallet first, paying the fee, then ops) and
//! the same writable accounts as the bare bet, so nothing added can make a
//! new account writable. Everything else is refused. Only this function makes
//! a [`Checked`], and [`crate::tx::Sender::cosign`] takes only a `Checked`.
//!
//! Every function here is pure and never panics on malformed input.

use std::collections::HashSet;
use std::fmt;

use serde_json::Value;
use solana_instruction::Instruction;
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_transaction::Transaction;

use crate::programs::{self, COMPUTE_BUDGET, LIGHTHOUSE, anchor_discriminator};

/// Lighthouse instruction tags that only read and assert (its enum after
/// `MemoryWrite` = 0 and `MemoryClose` = 1, which write; 16 and above are
/// Merkle/Bubblegum asserts that wallets do not add to a plain transfer).
pub const LIGHTHOUSE_ASSERT_TAGS: std::ops::RangeInclusive<u8> = 2..=15;
pub const MAX_LIGHTHOUSE: usize = 4;
pub const MAX_LIGHTHOUSE_ACCOUNTS: usize = 2;
/// The most priority fee a bet may carry: 0.001 SOL, paid by the wallet.
pub const MAX_PRIORITY_FEE_LAMPORTS: u64 = 1_000_000;
/// The compute-unit limit the server sets on the bets it builds.
pub const BET_COMPUTE_UNITS: u32 = 150_000;
/// Solana's default compute-unit limit per non-Compute-Budget instruction.
const DEFAULT_UNITS_PER_IX: u64 = 200_000;
const MAX_UNITS: u64 = 1_400_000;

/// What the bet must look like for this wallet right now.
pub struct Rules<'a> {
    pub wallet: Pubkey,
    pub cosigner: Pubkey,
    pub bets_program: Pubkey,
    /// The `place_bet` instructions this wallet may send now (one per side),
    /// as the server builds them.
    pub allowed: &'a [Instruction],
    /// May a Lighthouse assert name the co-signer's account? Our signature
    /// carries over to every instruction in the transaction, so this is safe
    /// only while Lighthouse cannot be upgraded.
    pub lighthouse_may_name_cosigner: bool,
}

/// A wallet-signed bet that passed [`check`].
#[derive(Debug)]
pub struct Checked {
    tx: Transaction,
    cosigner: Pubkey,
    /// Index into [`Rules::allowed`] of the bet it carries.
    pub bet: usize,
    pub shape: Shape,
}

impl Checked {
    pub fn transaction(&self) -> &Transaction {
        &self.tx
    }
    pub fn cosigner(&self) -> Pubkey {
        self.cosigner
    }
    pub(crate) fn into_transaction(self) -> Transaction {
        self.tx
    }
}

/// What a wallet added around the bet, for the logs (no addresses).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub instructions: Vec<String>,
    pub priority_fee_lamports: u64,
}

impl Shape {
    /// True when the wallet changed anything the server built.
    pub fn modified_from(&self, built: &Shape) -> bool {
        self != built
    }
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] priority fee {} lamports",
            self.instructions.join(", "),
            self.priority_fee_lamports
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BetShapeError {
    #[error("the transaction is malformed: {0}")]
    Malformed(String),
    #[error("versioned transactions are not accepted; sign the transaction as it was given")]
    Versioned,
    #[error("only the wallet (paying the fee) and the arena may sign a bet")]
    Signers,
    #[error("instruction {index} (program {program}) is not allowed in a bet")]
    NotAllowed { index: usize, program: Pubkey },
    #[error("the bet must contain exactly one place_bet")]
    BetCount,
    #[error(
        "place_bet does not match this match's $1 entry for this wallet (accounts, side, amount or flags differ)"
    )]
    BetMismatch,
    #[error("compute budget instruction {0} is not accepted")]
    ComputeBudget(usize),
    #[error("the priority fee of {0} lamports is above the 0.001 SOL cap")]
    Fee(u64),
    #[error("Lighthouse instruction {0} is not a read-only assert")]
    Lighthouse(usize),
    #[error("more than {MAX_LIGHTHOUSE} Lighthouse instructions")]
    TooManyLighthouse,
    #[error(
        "the wallet added a Lighthouse check on the arena's account; this server does not co-sign those (bets.lighthouse_on_cosigner)"
    )]
    LighthouseOnCosigner,
    #[error("an added instruction changes which accounts are writable")]
    Writable,
}

/// Refuse a versioned transaction before it is parsed as legacy: after the
/// signatures, a versioned message starts with a byte whose high bit is set.
pub fn refuse_versioned(wire: &[u8]) -> Result<(), BetShapeError> {
    let (count, used) =
        short_vec_len(wire).ok_or_else(|| BetShapeError::Malformed("no signature count".into()))?;
    let at = used
        .checked_add(count.saturating_mul(64))
        .ok_or_else(|| BetShapeError::Malformed("signature count".into()))?;
    match wire.get(at) {
        None => Err(BetShapeError::Malformed("no message".into())),
        Some(b) if b & 0x80 != 0 => Err(BetShapeError::Versioned),
        Some(_) => Ok(()),
    }
}

/// Solana's compact-u16 length prefix: (value, bytes used).
fn short_vec_len(b: &[u8]) -> Option<(usize, usize)> {
    let mut v = 0usize;
    for i in 0..3 {
        let x = *b.get(i)?;
        v |= usize::from(x & 0x7f) << (7 * i);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

/// Structural checks that make every index in `msg` safe to use.
pub fn check_message(msg: &Message) -> Result<(), String> {
    let n = msg.account_keys.len();
    let h = msg.header;
    let signed = usize::from(h.num_required_signatures);
    if signed == 0 || signed > n {
        return Err("signer count out of range".into());
    }
    if usize::from(h.num_readonly_signed_accounts) >= signed {
        return Err("the fee payer must be writable".into());
    }
    if usize::from(h.num_readonly_unsigned_accounts) > n - signed {
        return Err("read-only count out of range".into());
    }
    let mut seen = HashSet::with_capacity(n);
    if !msg.account_keys.iter().all(|k| seen.insert(*k)) {
        return Err("an account is listed twice".into());
    }
    for (i, ci) in msg.instructions.iter().enumerate() {
        let p = usize::from(ci.program_id_index);
        if p == 0 || p >= n {
            return Err(format!("instruction {i}: program index out of range"));
        }
        if ci.accounts.iter().any(|&a| usize::from(a) >= n) {
            return Err(format!("instruction {i}: account index out of range"));
        }
    }
    Ok(())
}

/// Writable account keys, as the message header encodes them.
fn writable_keys(msg: &Message) -> HashSet<Pubkey> {
    msg.account_keys
        .iter()
        .enumerate()
        .filter(|(i, _)| crate::tx::header_writable(msg, *i))
        .map(|(_, k)| *k)
        .collect()
}

/// The bare bet as a wallet would receive it, decompiled with message flags.
fn bare(ix: &Instruction, wallet: &Pubkey) -> (Message, Instruction) {
    let msg = Message::new(std::slice::from_ref(ix), Some(wallet));
    let ix = crate::tx::decompile(&msg)
        .ok()
        .and_then(|mut v| v.pop())
        .unwrap_or_else(|| ix.clone());
    (msg, ix)
}

fn same_ix(a: &Instruction, b: &Instruction) -> bool {
    a.program_id == b.program_id
        && a.data == b.data
        && a.accounts.len() == b.accounts.len()
        && a.accounts.iter().zip(&b.accounts).all(|(x, y)| {
            x.pubkey == y.pubkey && x.is_signer == y.is_signer && x.is_writable == y.is_writable
        })
}

fn u32_at(d: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(1..5)?.try_into().ok()?))
}
fn u64_at(d: &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(1..9)?.try_into().ok()?))
}

/// The priority fee, in lamports, of a transaction's Compute Budget settings.
pub fn priority_fee_lamports(limit: Option<u32>, price: Option<u64>, other_ixs: usize) -> u64 {
    let units = match limit {
        Some(l) => u64::from(l),
        None => (DEFAULT_UNITS_PER_IX * other_ixs as u64).min(MAX_UNITS),
    };
    let micro = u128::from(price.unwrap_or(0)) * u128::from(units);
    u64::try_from(micro.div_ceil(1_000_000)).unwrap_or(u64::MAX)
}

/// Check a wallet-signed bet. See the module docs for the rules.
pub fn check(tx: Transaction, rules: &Rules<'_>) -> Result<Checked, BetShapeError> {
    let msg = &tx.message;
    check_message(msg).map_err(BetShapeError::Malformed)?;
    let required = usize::from(msg.header.num_required_signatures);
    if tx.signatures.len() != required {
        return Err(BetShapeError::Malformed(
            "wrong number of signatures".into(),
        ));
    }
    if required != 2 || msg.account_keys[0] != rules.wallet || msg.account_keys[1] != rules.cosigner
    {
        return Err(BetShapeError::Signers);
    }
    let ixs = crate::tx::decompile(msg).map_err(|e| BetShapeError::Malformed(e.to_string()))?;

    let place_bet = anchor_discriminator("place_bet");
    let (mut bet, mut limit, mut price, mut data_limit) = (None, None, None, false);
    let mut lighthouse = 0usize;
    let mut shape = Shape::default();
    for (index, ix) in ixs.iter().enumerate() {
        let p = ix.program_id;
        if p == rules.bets_program {
            if ix.data.get(..8) != Some(&place_bet[..]) {
                return Err(BetShapeError::NotAllowed { index, program: p });
            }
            if bet.is_some() {
                return Err(BetShapeError::BetCount);
            }
            let k = rules
                .allowed
                .iter()
                .position(|want| same_ix(ix, &bare(want, &rules.wallet).1))
                .ok_or(BetShapeError::BetMismatch)?;
            bet = Some(k);
            shape.instructions.push("bets:place_bet".into());
        } else if p == COMPUTE_BUDGET {
            let bad = || BetShapeError::ComputeBudget(index);
            if !ix.accounts.is_empty() {
                return Err(bad());
            }
            match (ix.data.first(), ix.data.len()) {
                (Some(2), 5) if limit.is_none() => {
                    limit = u32_at(&ix.data);
                    shape.instructions.push("cb:limit".into());
                }
                (Some(3), 9) if price.is_none() => {
                    price = u64_at(&ix.data);
                    shape.instructions.push("cb:price".into());
                }
                (Some(4), 5) if !data_limit => {
                    data_limit = true;
                    shape.instructions.push("cb:data_limit".into());
                }
                _ => return Err(bad()),
            }
        } else if p == LIGHTHOUSE {
            lighthouse += 1;
            if lighthouse > MAX_LIGHTHOUSE {
                return Err(BetShapeError::TooManyLighthouse);
            }
            let tag = ix.data.first().copied();
            if !tag.is_some_and(|t| LIGHTHOUSE_ASSERT_TAGS.contains(&t))
                || ix.accounts.len() > MAX_LIGHTHOUSE_ACCOUNTS
            {
                return Err(BetShapeError::Lighthouse(index));
            }
            if !rules.lighthouse_may_name_cosigner
                && ix.accounts.iter().any(|m| m.pubkey == rules.cosigner)
            {
                return Err(BetShapeError::LighthouseOnCosigner);
            }
            shape.instructions.push(format!(
                "lighthouse:{}/{}",
                tag.unwrap_or_default(),
                ix.accounts.len()
            ));
        } else {
            return Err(BetShapeError::NotAllowed { index, program: p });
        }
    }
    let k = bet.ok_or(BetShapeError::BetCount)?;
    let (bare_msg, _) = bare(&rules.allowed[k], &rules.wallet);
    if writable_keys(msg) != writable_keys(&bare_msg) {
        return Err(BetShapeError::Writable);
    }
    let others = ixs.len().saturating_sub(
        ixs.iter()
            .filter(|i| i.program_id == COMPUTE_BUDGET)
            .count(),
    );
    let fee = priority_fee_lamports(limit, price, others);
    if fee > MAX_PRIORITY_FEE_LAMPORTS {
        return Err(BetShapeError::Fee(fee));
    }
    shape.priority_fee_lamports = fee;
    Ok(Checked {
        cosigner: rules.cosigner,
        bet: k,
        shape,
        tx,
    })
}

/// The shape of a transaction the server builds (to tell what a wallet changed).
pub fn built_shape(micro_lamports: u64) -> Shape {
    Shape {
        instructions: vec![
            "cb:limit".into(),
            "cb:price".into(),
            "bets:place_bet".into(),
        ],
        priority_fee_lamports: priority_fee_lamports(
            Some(BET_COMPUTE_UNITS),
            Some(micro_lamports),
            1,
        ),
    }
}

/// The instructions of a bet as the server hands it to a wallet: explicit
/// Compute Budget settings first (so wallets that add fees leave them alone),
/// then the bet.
pub fn bet_instructions(place_bet: Instruction, micro_lamports: u64) -> Vec<Instruction> {
    vec![
        programs::compute_unit_limit(BET_COMPUTE_UNITS),
        programs::compute_unit_price(micro_lamports),
        place_bet,
    ]
}

/// Is an upgradeable program frozen? `program` is its program account's data,
/// `programdata` its program-data account's. `None` when the bytes are not an
/// upgradeable program (then treat it as upgradeable).
pub fn programdata_address(program: &[u8]) -> Option<Pubkey> {
    // UpgradeableLoaderState::Program { programdata_address }
    if program.get(..4)? != [2, 0, 0, 0] {
        return None;
    }
    Some(Pubkey::new_from_array(program.get(4..36)?.try_into().ok()?))
}

/// `Some(true)` when the program-data account records no upgrade authority.
pub fn upgrade_authority_is_none(programdata: &[u8]) -> Option<bool> {
    // UpgradeableLoaderState::ProgramData { slot: u64, upgrade_authority_address: Option<Pubkey> }
    if programdata.get(..4)? != [3, 0, 0, 0] {
        return None;
    }
    match programdata.get(12)? {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Why a bet's simulation failed, as a stable code and a sentence for people.
pub fn explain_simulation(err: &Value, logs: &[String]) -> (&'static str, String) {
    let e = err.to_string();
    let has = |s: &str| logs.iter().any(|l| l.contains(s));
    if has("Error Code: BettingClosed") || has("Error Code: NotBetting") {
        return (
            "betting_closed",
            "Betting for this match has closed.".into(),
        );
    }
    if e.contains("InsufficientFundsForFee") || e.contains("AccountNotFound") {
        return (
            "insufficient_sol",
            "This wallet needs a little SOL to pay the network fee.".into(),
        );
    }
    if has("insufficient funds") {
        return (
            "insufficient_tokens",
            "This wallet does not hold enough of the token for a $1 entry.".into(),
        );
    }
    if has("Error Code: AccountNotInitialized") || has("invalid account data") {
        return (
            "no_token_account",
            "This wallet has no account for the token yet. Buy some of the token first.".into(),
        );
    }
    if has("already in use") {
        return (
            "already_entered",
            "This wallet already has its entry in this match.".into(),
        );
    }
    if e.contains("BlockhashNotFound") {
        return (
            "expired",
            "The transaction expired before it was sent. Try again.".into(),
        );
    }
    (
        "simulation_failed",
        format!("The bet would fail on chain ({e}). Nothing was sent."),
    )
}

#[cfg(test)]
mod tests {
    use solana_hash::Hash;
    use solana_instruction::AccountMeta;
    use solana_keypair::Keypair;
    use solana_signature::Signature;
    use solana_signer::Signer;

    use super::*;
    use crate::bets::{BetsClient, Side};

    struct Fx {
        wallet: Keypair,
        ops: Pubkey,
        client: BetsClient,
        allowed: Vec<Instruction>,
    }

    fn fx() -> Fx {
        let wallet = Keypair::new();
        let ops = Pubkey::new_unique();
        let client = BetsClient {
            program: Pubkey::new_unique(),
            authority: ops,
            mint: Pubkey::new_unique(),
            token_program: programs::TOKEN_2022,
        };
        let token = programs::associated_token_address(
            &wallet.pubkey(),
            &client.mint,
            &programs::TOKEN_2022,
        );
        let allowed = [Side::Attacker, Side::Defender]
            .map(|s| client.place_bet(7, &wallet.pubkey(), &token, &ops, s, 1))
            .to_vec();
        Fx {
            wallet,
            ops,
            client,
            allowed,
        }
    }

    impl Fx {
        fn rules(&self, cosigner_ok: bool) -> Rules<'_> {
            Rules {
                wallet: self.wallet.pubkey(),
                cosigner: self.ops,
                bets_program: self.client.program,
                allowed: &self.allowed,
                lighthouse_may_name_cosigner: cosigner_ok,
            }
        }
        /// Signed by the wallet, as it would come back from a browser.
        fn tx(&self, ixs: &[Instruction]) -> Transaction {
            self.tx_payer(ixs, &self.wallet.pubkey())
        }
        fn tx_payer(&self, ixs: &[Instruction], payer: &Pubkey) -> Transaction {
            let msg = Message::new_with_blockhash(ixs, Some(payer), &Hash::default());
            let mut tx = Transaction::new_unsigned(msg);
            let _ = tx.try_partial_sign(&[&self.wallet], Hash::default());
            tx
        }
        fn built(&self, side: usize) -> Vec<Instruction> {
            bet_instructions(self.allowed[side].clone(), 10_000)
        }
        fn check(&self, ixs: &[Instruction]) -> Result<Checked, BetShapeError> {
            check(self.tx(ixs), &self.rules(false))
        }
    }

    fn lighthouse(tag: u8, accounts: &[Pubkey]) -> Instruction {
        Instruction {
            program_id: LIGHTHOUSE,
            accounts: accounts
                .iter()
                .map(|k| AccountMeta::new_readonly(*k, false))
                .collect(),
            data: vec![tag, 0, 1, 2, 3],
        }
    }

    #[test]
    fn accepts_what_the_server_builds_and_what_phantom_adds() {
        let f = fx();
        let c = f.check(&f.built(1)).unwrap();
        assert_eq!(c.bet, 1);
        assert_eq!(c.shape, built_shape(10_000));
        assert!(!c.shape.modified_from(&built_shape(10_000)));

        // Phantom: its own fee settings and two asserts on the wallet's accounts.
        let token = f.allowed[0].accounts[5].pubkey;
        let mut ixs = vec![
            programs::compute_unit_price(50_000),
            programs::compute_unit_limit(80_000),
            programs::loaded_accounts_data_size_limit(64 * 1024),
            f.allowed[0].clone(),
            lighthouse(5, &[f.wallet.pubkey()]),
            lighthouse(9, &[token]),
        ];
        let c = f.check(&ixs).unwrap();
        assert_eq!(c.bet, 0);
        assert!(c.shape.modified_from(&built_shape(10_000)));
        assert_eq!(c.shape.priority_fee_lamports, 4_000);
        assert!(c.shape.to_string().contains("lighthouse:5/1"));

        // With no limit set, the default limit prices the fee.
        ixs.retain(|i| i.data.first() != Some(&2) || i.program_id != COMPUTE_BUDGET);
        let c = f.check(&ixs).unwrap();
        assert_eq!(c.shape.priority_fee_lamports, 50_000 * 600_000 / 1_000_000);
    }

    #[test]
    fn refuses_other_instructions_of_our_program_and_other_programs() {
        let f = fx();
        let ops_ix = |name: &str| {
            let mut data = anchor_discriminator(name).to_vec();
            data.extend_from_slice(&7u64.to_le_bytes());
            Instruction {
                program_id: f.client.program,
                accounts: vec![AccountMeta::new(f.ops, true)],
                data,
            }
        };
        for name in ["abort_epoch", "update_config", "close_betting"] {
            let mut ixs = f.built(0);
            ixs.push(ops_ix(name));
            assert!(
                matches!(f.check(&ixs), Err(BetShapeError::NotAllowed { .. })),
                "{name}"
            );
        }
        let mut two = f.built(0);
        two.push(f.allowed[1].clone());
        assert_eq!(f.check(&two).unwrap_err(), BetShapeError::BetCount);
        // No bet at all: ops is not even asked to sign.
        assert_eq!(
            f.check(&f.built(0)[..2]).unwrap_err(),
            BetShapeError::Signers
        );

        // Ops paying someone: refused whatever the destination.
        let mut ixs = f.built(0);
        ixs.push(programs::transfer(&f.ops, &Pubkey::new_unique(), 1));
        assert!(matches!(
            f.check(&ixs),
            Err(BetShapeError::NotAllowed { .. })
        ));
        // A token approve (SPL Token instruction 4) and a memo.
        let token = f.allowed[0].accounts[5].pubkey;
        let approve = Instruction {
            program_id: programs::TOKEN_2022,
            accounts: vec![
                AccountMeta::new(token, false),
                AccountMeta::new_readonly(Pubkey::new_unique(), false),
                AccountMeta::new_readonly(f.wallet.pubkey(), true),
            ],
            data: vec![4, 1, 0, 0, 0, 0, 0, 0, 0],
        };
        for extra in [approve, programs::memo("hi")] {
            let mut ixs = f.built(0);
            ixs.push(extra);
            assert!(matches!(
                f.check(&ixs),
                Err(BetShapeError::NotAllowed { .. })
            ));
        }
    }

    #[test]
    fn refuses_lighthouse_writes_too_many_and_asserts_on_our_key() {
        let f = fx();
        let w = f.wallet.pubkey();
        for tag in [0u8, 1, 16, 17, 200] {
            let mut ixs = f.built(0);
            ixs.push(lighthouse(tag, &[w]));
            assert!(
                matches!(f.check(&ixs), Err(BetShapeError::Lighthouse(3))),
                "tag {tag}"
            );
        }
        let mut ixs = f.built(0);
        ixs.push(lighthouse(5, &[w, f.ops, Pubkey::new_unique()]));
        assert!(matches!(f.check(&ixs), Err(BetShapeError::Lighthouse(_))));

        let mut ixs = f.built(0);
        ixs.extend((0..5).map(|_| lighthouse(4, &[w])));
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::TooManyLighthouse);

        let mut ixs = f.built(0);
        ixs.push(lighthouse(4, &[f.ops]));
        assert_eq!(
            f.check(&ixs).unwrap_err(),
            BetShapeError::LighthouseOnCosigner
        );
        assert!(check(f.tx(&ixs), &f.rules(true)).is_ok());

        // A Lighthouse "assert" that marks an account writable changes the set.
        let mut lh = lighthouse(4, &[]);
        lh.accounts
            .push(AccountMeta::new(Pubkey::new_unique(), false));
        let mut ixs = f.built(0);
        ixs.push(lh);
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::Writable);
    }

    #[test]
    fn refuses_wrong_signers_and_a_different_bet() {
        let f = fx();
        // A third signer.
        let mut ixs = f.built(0);
        ixs.push(lighthouse(4, &[]));
        ixs[3]
            .accounts
            .push(AccountMeta::new_readonly(Pubkey::new_unique(), true));
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::Signers);
        // Ops as fee payer.
        let tx = f.tx_payer(&f.built(0), &f.ops);
        assert_eq!(
            check(tx, &f.rules(false)).unwrap_err(),
            BetShapeError::Signers
        );
        // Another wallet's token account, another epoch, two units.
        let token = Pubkey::new_unique();
        let w = f.wallet.pubkey();
        for ix in [
            f.client.place_bet(7, &w, &token, &f.ops, Side::Attacker, 1),
            f.client.place_bet(
                8,
                &w,
                &f.allowed[0].accounts[5].pubkey,
                &f.ops,
                Side::Attacker,
                1,
            ),
            f.client.place_bet(
                7,
                &w,
                &f.allowed[0].accounts[5].pubkey,
                &f.ops,
                Side::Attacker,
                2,
            ),
        ] {
            assert_eq!(
                f.check(&bet_instructions(ix, 1)).unwrap_err(),
                BetShapeError::BetMismatch
            );
        }
        // Flags: the bettor's token account made read-only.
        let mut ix = f.allowed[0].clone();
        ix.accounts[5].is_writable = false;
        assert_eq!(
            f.check(&bet_instructions(ix, 1)).unwrap_err(),
            BetShapeError::BetMismatch
        );
    }

    #[test]
    fn refuses_fees_over_the_cap_and_odd_compute_budget() {
        let f = fx();
        let mut ixs = f.built(0);
        ixs[1] = programs::compute_unit_price(7_000_000); // 150k units: 1.05M lamports
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::Fee(1_050_000));
        let mut ixs = f.built(0);
        ixs.push(programs::compute_unit_price(1));
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::ComputeBudget(3));
        let heap = Instruction {
            program_id: COMPUTE_BUDGET,
            accounts: vec![],
            data: vec![1, 0, 0, 1, 0],
        };
        let mut ixs = f.built(0);
        ixs.push(heap);
        assert_eq!(f.check(&ixs).unwrap_err(), BetShapeError::ComputeBudget(3));
    }

    #[test]
    fn malformed_transactions_are_errors_not_panics() {
        let f = fx();
        let good = f.tx(&f.built(0));
        let mut cases = Vec::new();
        let mut t = good.clone();
        t.message.instructions[0].program_id_index = 200;
        cases.push(t);
        let mut t = good.clone();
        t.message.instructions[2].accounts[0] = 99;
        cases.push(t);
        let mut t = good.clone();
        t.message.header.num_readonly_unsigned_accounts = 250;
        cases.push(t);
        let mut t = good.clone();
        t.message.header.num_required_signatures = 0;
        cases.push(t);
        let mut t = good.clone();
        t.message.header.num_readonly_signed_accounts = 2;
        cases.push(t);
        let mut t = good.clone();
        t.message.account_keys[3] = t.message.account_keys[2];
        cases.push(t);
        let mut t = good.clone();
        t.signatures.push(Signature::default());
        cases.push(t);
        let mut t = good.clone();
        t.message.instructions[0].program_id_index = 0;
        cases.push(t);
        for (i, t) in cases.into_iter().enumerate() {
            assert!(
                matches!(check(t, &f.rules(false)), Err(BetShapeError::Malformed(_))),
                "case {i}"
            );
        }
        // Garbage bytes never panic the parser or the version check.
        for len in [0usize, 1, 2, 64, 65, 300] {
            let junk = vec![0xffu8; len];
            let _ = refuse_versioned(&junk);
            let _ = crate::tx::parse_transaction(&junk);
        }
    }

    #[test]
    fn versioned_transactions_are_recognised() {
        let f = fx();
        let wire = bincode::serialize(&f.tx(&f.built(0))).unwrap();
        assert_eq!(refuse_versioned(&wire), Ok(()));
        let mut v0 = wire.clone();
        // One shortvec byte (2 signatures) + 128 signature bytes, then the prefix.
        v0[1 + 128] = 0x80;
        assert_eq!(refuse_versioned(&v0), Err(BetShapeError::Versioned));
    }

    #[test]
    fn reads_the_upgrade_authority() {
        let pd = Pubkey::new_unique();
        let mut program = vec![2, 0, 0, 0];
        program.extend_from_slice(pd.as_ref());
        assert_eq!(programdata_address(&program), Some(pd));
        assert_eq!(programdata_address(&[3, 0, 0, 0]), None);
        let mut data = vec![3, 0, 0, 0];
        data.extend_from_slice(&9u64.to_le_bytes());
        data.push(0);
        assert_eq!(upgrade_authority_is_none(&data), Some(true));
        data[12] = 1;
        assert_eq!(upgrade_authority_is_none(&data), Some(false));
        assert_eq!(upgrade_authority_is_none(&[3, 0]), None);
    }

    #[test]
    fn explains_simulation_failures_in_plain_words() {
        let logs = |s: &str| vec![format!("Program log: {s}")];
        let none = serde_json::json!({"InstructionError": [2, {"Custom": 1}]});
        assert_eq!(
            explain_simulation(&none, &logs("Error: insufficient funds")).0,
            "insufficient_tokens"
        );
        assert_eq!(
            explain_simulation(
                &none,
                &logs("AnchorError occurred. Error Code: BettingClosed. Error Number: 6005.")
            )
            .0,
            "betting_closed"
        );
        assert_eq!(
            explain_simulation(&serde_json::json!("AccountNotFound"), &[]).0,
            "insufficient_sol"
        );
        let (code, msg) = explain_simulation(&serde_json::json!("Weird"), &[]);
        assert_eq!(code, "simulation_failed");
        assert!(msg.contains("Nothing was sent"));
    }
}
