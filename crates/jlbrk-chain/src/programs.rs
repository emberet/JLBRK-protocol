//! Well-known program IDs and the few native instructions this crate builds.

use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

pub const SYSTEM: Pubkey = Pubkey::from_str_const("11111111111111111111111111111111");
pub const COMPUTE_BUDGET: Pubkey =
    Pubkey::from_str_const("ComputeBudget111111111111111111111111111111");
pub const MEMO: Pubkey = Pubkey::from_str_const("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");
pub const TOKEN: Pubkey = Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
pub const TOKEN_2022: Pubkey =
    Pubkey::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const ATA: Pubkey = Pubkey::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
pub const PUMP: Pubkey = Pubkey::from_str_const("6EF8rrecthR5Dkzon8Nwu78hRvfCKubJ14M5uBEwF6P");
pub const PUMP_AMM: Pubkey = Pubkey::from_str_const("pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA");
/// Jupiter aggregator v6 (the funding wallet's SOL-to-USDC swaps).
pub const JUPITER: Pubkey = Pubkey::from_str_const("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4");
/// Wrapped SOL mint.
pub const WSOL: Pubkey = Pubkey::from_str_const("So11111111111111111111111111111111111111112");
/// Circle USDC on Solana mainnet.
pub const USDC_MAINNET: Pubkey =
    Pubkey::from_str_const("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
/// Circle test USDC on Solana devnet.
pub const USDC_DEVNET: Pubkey =
    Pubkey::from_str_const("4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU");
/// Lighthouse: the assertion program Phantom (and reportedly Solflare) append
/// to transactions they sign, to make them fail if balances change
/// unexpectedly. Only its read-only assert instructions are accepted in a bet.
pub const LIGHTHOUSE: Pubkey =
    Pubkey::from_str_const("L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95");
/// The upgradeable BPF loader (owner of upgradeable program accounts).
pub const BPF_UPGRADEABLE_LOADER: Pubkey =
    Pubkey::from_str_const("BPFLoaderUpgradeab1e11111111111111111111111");
/// Pyth Solana receiver: owner of the push-oracle price feed accounts.
pub const PYTH_RECEIVER: Pubkey =
    Pubkey::from_str_const("rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ");

/// Anchor's instruction discriminator: `sha256("global:<name>")[..8]`.
pub fn anchor_discriminator(name: &str) -> [u8; 8] {
    let h = Sha256::digest(format!("global:{name}").as_bytes());
    let mut d = [0u8; 8];
    d.copy_from_slice(&h[..8]);
    d
}

/// Anchor's account discriminator: `sha256("account:<Name>")[..8]`.
pub fn anchor_account_discriminator(name: &str) -> [u8; 8] {
    let h = Sha256::digest(format!("account:{name}").as_bytes());
    let mut d = [0u8; 8];
    d.copy_from_slice(&h[..8]);
    d
}

pub fn transfer(from: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    let mut data = Vec::with_capacity(12);
    data.extend_from_slice(&2u32.to_le_bytes());
    data.extend_from_slice(&lamports.to_le_bytes());
    Instruction {
        program_id: SYSTEM,
        accounts: vec![AccountMeta::new(*from, true), AccountMeta::new(*to, false)],
        data,
    }
}

/// SPL Token `CloseAccount` (instruction 9): close `account` and send its
/// lamports (for wrapped SOL, the whole balance as SOL) to `dest`,
/// authorised by `owner`.
pub fn close_account(
    token_program: &Pubkey,
    account: &Pubkey,
    dest: &Pubkey,
    owner: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: *token_program,
        accounts: vec![
            AccountMeta::new(*account, false),
            AccountMeta::new(*dest, false),
            AccountMeta::new_readonly(*owner, true),
        ],
        data: vec![9],
    }
}

/// `(account, dest, owner)` if `ix` is a classic SPL Token `CloseAccount`.
pub fn as_close_account(ix: &Instruction) -> Option<(Pubkey, Pubkey, Pubkey)> {
    if ix.program_id != TOKEN || ix.data.as_slice() != [9] || ix.accounts.len() != 3 {
        return None;
    }
    Some((
        ix.accounts[0].pubkey,
        ix.accounts[1].pubkey,
        ix.accounts[2].pubkey,
    ))
}

/// `(from, to, lamports)` if `ix` is a System transfer.
pub fn as_transfer(ix: &Instruction) -> Option<(Pubkey, Pubkey, u64)> {
    if ix.program_id != SYSTEM
        || ix.data.len() != 12
        || ix.data[..4] != 2u32.to_le_bytes()
        || ix.accounts.len() < 2
    {
        return None;
    }
    let lamports = u64::from_le_bytes(ix.data[4..12].try_into().ok()?);
    Some((ix.accounts[0].pubkey, ix.accounts[1].pubkey, lamports))
}

pub fn memo(text: &str) -> Instruction {
    Instruction {
        program_id: MEMO,
        accounts: vec![],
        data: text.as_bytes().to_vec(),
    }
}

pub fn compute_unit_price(micro_lamports: u64) -> Instruction {
    let mut data = vec![3u8];
    data.extend_from_slice(&micro_lamports.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET,
        accounts: vec![],
        data,
    }
}

pub fn associated_token_address(owner: &Pubkey, mint: &Pubkey, token_program: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(
        &[owner.as_ref(), token_program.as_ref(), mint.as_ref()],
        &ATA,
    )
    .0
}

/// Create `owner`'s associated token account if it is missing (paid by `payer`).
pub fn create_ata_idempotent(
    payer: &Pubkey,
    owner: &Pubkey,
    mint: &Pubkey,
    token_program: &Pubkey,
) -> Instruction {
    Instruction {
        program_id: ATA,
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(associated_token_address(owner, mint, token_program), false),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(SYSTEM, false),
            AccountMeta::new_readonly(*token_program, false),
        ],
        data: vec![1],
    }
}

/// SPL Token `TransferChecked` (instruction 12): `amount` of `mint` from the
/// `source` token account to `dest`, authorised by `owner`.
pub fn transfer_checked(
    token_program: &Pubkey,
    source: &Pubkey,
    mint: &Pubkey,
    dest: &Pubkey,
    owner: &Pubkey,
    amount: u64,
    decimals: u8,
) -> Instruction {
    let mut data = vec![12u8];
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(decimals);
    Instruction {
        program_id: *token_program,
        accounts: vec![
            AccountMeta::new(*source, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new(*dest, false),
            AccountMeta::new_readonly(*owner, true),
        ],
        data,
    }
}

/// A decoded `TransferChecked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenTransfer {
    pub source: Pubkey,
    pub mint: Pubkey,
    pub dest: Pubkey,
    pub owner: Pubkey,
    pub amount: u64,
    pub decimals: u8,
}

/// `ix` as an SPL Token (or Token-2022) `TransferChecked`, if it is one.
pub fn as_transfer_checked(ix: &Instruction) -> Option<TokenTransfer> {
    if (ix.program_id != TOKEN && ix.program_id != TOKEN_2022)
        || ix.data.len() != 10
        || ix.data[0] != 12
        || ix.accounts.len() < 4
    {
        return None;
    }
    Some(TokenTransfer {
        source: ix.accounts[0].pubkey,
        mint: ix.accounts[1].pubkey,
        dest: ix.accounts[2].pubkey,
        owner: ix.accounts[3].pubkey,
        amount: u64::from_le_bytes(ix.data[1..9].try_into().ok()?),
        decimals: ix.data[9],
    })
}

/// SPL Token `MintTo` (instruction 7). Rehearsal test-USDC only.
pub fn mint_to(mint: &Pubkey, dest: &Pubkey, authority: &Pubkey, amount: u64) -> Instruction {
    let mut data = vec![7u8];
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction {
        program_id: TOKEN,
        accounts: vec![
            AccountMeta::new(*mint, false),
            AccountMeta::new(*dest, false),
            AccountMeta::new_readonly(*authority, true),
        ],
        data,
    }
}

/// System `CreateAccount` + SPL `InitializeMint2`: a new mint owned by the
/// token program (rehearsal test-USDC).
pub fn create_mint(
    payer: &Pubkey,
    mint: &Pubkey,
    authority: &Pubkey,
    decimals: u8,
    rent_lamports: u64,
) -> [Instruction; 2] {
    const MINT_LEN: u64 = 82;
    let mut create = Vec::with_capacity(52);
    create.extend_from_slice(&0u32.to_le_bytes());
    create.extend_from_slice(&rent_lamports.to_le_bytes());
    create.extend_from_slice(&MINT_LEN.to_le_bytes());
    create.extend_from_slice(TOKEN.as_ref());
    let mut init = vec![20u8, decimals];
    init.extend_from_slice(authority.as_ref());
    init.push(0); // no freeze authority
    [
        Instruction {
            program_id: SYSTEM,
            accounts: vec![
                AccountMeta::new(*payer, true),
                AccountMeta::new(*mint, true),
            ],
            data: create,
        },
        Instruction {
            program_id: TOKEN,
            accounts: vec![AccountMeta::new(*mint, false)],
            data: init,
        },
    ]
}

/// The loaded-accounts data size limit instruction (ComputeBudget 4).
pub fn loaded_accounts_data_size_limit(bytes: u32) -> Instruction {
    let mut data = vec![4u8];
    data.extend_from_slice(&bytes.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET,
        accounts: vec![],
        data,
    }
}

/// The compute-unit limit instruction (ComputeBudget 2).
pub fn compute_unit_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend_from_slice(&units.to_le_bytes());
    Instruction {
        program_id: COMPUTE_BUDGET,
        accounts: vec![],
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_checked_round_trips() {
        let (s, m, d, o) = (
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
            Pubkey::new_unique(),
        );
        let ix = transfer_checked(&TOKEN, &s, &m, &d, &o, 1_234_567, 6);
        let t = as_transfer_checked(&ix).unwrap();
        assert_eq!((t.source, t.mint, t.dest, t.owner), (s, m, d, o));
        assert_eq!((t.amount, t.decimals), (1_234_567, 6));
        assert!(ix.accounts[3].is_signer);
        assert!(as_transfer_checked(&mint_to(&m, &d, &o, 5)).is_none());
    }

    #[test]
    fn anchor_discriminators_match_the_pump_idl() {
        // From @pump-fun/pump-sdk 4.3.1's embedded IDLs.
        assert_eq!(
            anchor_discriminator("buy"),
            [102, 6, 61, 18, 1, 218, 235, 234]
        );
        assert_eq!(
            anchor_discriminator("create_v2"),
            [214, 144, 76, 236, 95, 139, 49, 180]
        );
        assert_eq!(
            anchor_discriminator("collect_creator_fee"),
            [20, 22, 86, 123, 198, 28, 219, 132]
        );
        assert_eq!(
            anchor_discriminator("collect_coin_creator_fee"),
            [160, 57, 89, 42, 181, 139, 43, 66]
        );
        assert_eq!(
            anchor_discriminator("sweep_creator_fee"),
            [32, 246, 191, 52, 8, 201, 73, 186]
        );
    }

    #[test]
    fn transfer_round_trips() {
        let (a, b) = (Pubkey::new_unique(), Pubkey::new_unique());
        assert_eq!(as_transfer(&transfer(&a, &b, 42)), Some((a, b, 42)));
        assert_eq!(as_transfer(&memo("x")), None);
    }
}
