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

#[cfg(test)]
mod tests {
    use super::*;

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
