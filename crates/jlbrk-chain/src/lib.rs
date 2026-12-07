//! Rust side of the chain adapter (spec §9). Signing lives here, not in Node:
//!
//! - `keys`: role-tagged keypairs loaded from files named in the environment.
//! - `guard`: what each role may sign (program and instruction allowlists,
//!   SOL destinations).
//! - `tx`: check, simulate with spend caps, sign, send, confirm.
//! - `rpc`: a thin Solana JSON-RPC client.
//! - `bets`: the `jlbrk-bets` program client.
//! - `pyth`: SOL/USD from Pyth's on-chain price feed account.
//! - `wallet_bet`: what a wallet-signed bet may contain before ops co-signs it.
//! - `bridge`: the `packages/chain-bridge` child process (unsigned pump.fun
//!   instructions and reads).

pub mod bets;
pub mod bridge;
pub mod guard;
pub mod keys;
pub mod programs;
pub mod pyth;
pub mod rpc;
pub mod tx;
pub mod wallet_bet;

pub use solana_hash::Hash;
pub use solana_instruction::Instruction;
pub use solana_pubkey::Pubkey;
pub use solana_signature::Signature;
