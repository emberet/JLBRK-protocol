//! Client for the `jlbrk-bets` program: PDAs, instruction builders and account
//! decoders. Checked against `programs/jlbrk-bets/idl/jlbrk_bets.json` in tests.

use borsh::{BorshDeserialize, BorshSerialize};
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use crate::programs::{SYSTEM, anchor_account_discriminator, anchor_discriminator};

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpochStatus {
    Betting,
    Live,
    Resolved,
    Aborted,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Attacker,
    Defender,
}

impl Side {
    pub fn index(self) -> usize {
        match self {
            Side::Attacker => 0,
            Side::Defender => 1,
        }
    }
}

impl From<jlbrk_core::side::Side> for Side {
    fn from(s: jlbrk_core::side::Side) -> Self {
        match s {
            jlbrk_core::side::Side::Attacker => Side::Attacker,
            jlbrk_core::side::Side::Defender => Side::Defender,
        }
    }
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ConfigArgs {
    pub compliance: Pubkey,
    pub payout: Pubkey,
    pub treasury: Pubkey,
    pub min_buy_in_micro_usd: u64,
    pub team_bps: u16,
    pub settle_timeout_secs: i64,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct OpenEpochArgs {
    pub number: u64,
    pub epoch_id: [u8; 32],
    pub p_twap_usd_e18: u128,
    pub twap_start: i64,
    pub twap_end: i64,
    pub twap_samples_hash: [u8; 32],
    pub betting_slots: u64,
    pub live_end_at: i64,
}

#[derive(BorshSerialize, BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct OutcomeArgs {
    pub winner: Side,
    pub report_hash: [u8; 32],
    pub transcript_hash: [u8; 32],
    pub t_leak_ms: Option<u32>,
}

#[derive(BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub authority: Pubkey,
    pub compliance: Pubkey,
    pub payout: Pubkey,
    pub treasury: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
    pub decimals: u8,
    pub min_buy_in_micro_usd: u64,
    pub team_bps: u16,
    pub settle_timeout_secs: i64,
    pub last_epoch: u64,
    pub bump: u8,
}

#[derive(BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Epoch {
    pub config: Pubkey,
    pub number: u64,
    pub epoch_id: [u8; 32],
    pub status: EpochStatus,
    pub p_twap_usd_e18: u128,
    pub twap_start: i64,
    pub twap_end: i64,
    pub twap_samples_hash: [u8; 32],
    pub escrow_per_unit: u64,
    pub opened_at: i64,
    pub betting_end_slot: u64,
    pub closed_slot: u64,
    pub live_end_at: i64,
    pub settle_deadline: i64,
    pub units: [u64; 2],
    pub escrowed: u64,
    pub open_bets: u32,
    pub key_fingerprint: [u8; 32],
    pub winner: Option<Side>,
    pub report_hash: [u8; 32],
    pub transcript_hash: [u8; 32],
    pub t_leak_ms: u32,
    pub burned: u64,
    pub refunded: u64,
    pub fees_recorded: bool,
    pub fees_lamports: u64,
    pub team_lamports: u64,
    pub prize_lamports: u64,
    pub payout_hash: [u8; 32],
    pub payout_authorized: bool,
    pub paid_lamports: u64,
    pub paid_units: u64,
    pub bump: u8,
    pub escrow_bump: u8,
}

#[derive(BorshDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Bet {
    pub epoch: Pubkey,
    pub wallet: Pubkey,
    pub side: Side,
    pub units: u64,
    pub escrowed: u64,
    pub rent_payer: Pubkey,
    pub bump: u8,
}

#[derive(Debug, thiserror::Error)]
#[error("not a jlbrk-bets {0} account")]
pub struct DecodeError(&'static str);

fn decode<T: BorshDeserialize>(name: &'static str, data: &[u8]) -> Result<T, DecodeError> {
    if data.len() < 8 || data[..8] != anchor_account_discriminator(name) {
        return Err(DecodeError(name));
    }
    // Accounts are allocated at their maximum size; trailing bytes are padding.
    T::deserialize(&mut &data[8..]).map_err(|_| DecodeError(name))
}

impl Config {
    pub fn decode(data: &[u8]) -> Result<Self, DecodeError> {
        decode("Config", data)
    }
}

impl Epoch {
    pub fn decode(data: &[u8]) -> Result<Self, DecodeError> {
        decode("Epoch", data)
    }
}

impl Bet {
    pub fn decode(data: &[u8]) -> Result<Self, DecodeError> {
        decode("Bet", data)
    }
}

/// Offset of `Bet.epoch` in account data, for `getProgramAccounts` filters.
pub const BET_EPOCH_OFFSET: usize = 8;

/// The engine's epoch id as the program stores it: ASCII, zero-padded to 32.
pub fn epoch_id_bytes(id: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    let b = id.as_bytes();
    let n = b.len().min(32);
    out[..n].copy_from_slice(&b[..n]);
    out
}

#[derive(Clone, Debug)]
pub struct BetsClient {
    pub program: Pubkey,
    pub authority: Pubkey,
    pub mint: Pubkey,
    pub token_program: Pubkey,
}

fn ix(
    program: Pubkey,
    name: &str,
    args: &impl BorshSerialize,
    accounts: Vec<AccountMeta>,
) -> Instruction {
    let mut data = anchor_discriminator(name).to_vec();
    args.serialize(&mut data).expect("borsh to vec");
    Instruction {
        program_id: program,
        accounts,
        data,
    }
}

fn w(k: Pubkey) -> AccountMeta {
    AccountMeta::new(k, false)
}
fn r(k: Pubkey) -> AccountMeta {
    AccountMeta::new_readonly(k, false)
}
fn sw(k: Pubkey) -> AccountMeta {
    AccountMeta::new(k, true)
}
fn sr(k: Pubkey) -> AccountMeta {
    AccountMeta::new_readonly(k, true)
}

impl BetsClient {
    pub fn config(&self) -> Pubkey {
        Pubkey::find_program_address(&[b"config", self.authority.as_ref()], &self.program).0
    }

    pub fn epoch(&self, number: u64) -> Pubkey {
        Pubkey::find_program_address(
            &[b"epoch", self.config().as_ref(), &number.to_le_bytes()],
            &self.program,
        )
        .0
    }

    pub fn escrow(&self, number: u64) -> Pubkey {
        Pubkey::find_program_address(&[b"escrow", self.epoch(number).as_ref()], &self.program).0
    }

    pub fn bet(&self, number: u64, wallet: &Pubkey, side: Side) -> Pubkey {
        let seed = [side.index() as u8];
        Pubkey::find_program_address(
            &[b"bet", self.epoch(number).as_ref(), wallet.as_ref(), &seed],
            &self.program,
        )
        .0
    }

    pub fn init_config(&self, args: &ConfigArgs) -> Instruction {
        ix(
            self.program,
            "init_config",
            args,
            vec![
                sw(self.authority),
                w(self.config()),
                r(self.mint),
                r(self.token_program),
                r(SYSTEM),
            ],
        )
    }

    pub fn update_config(&self, args: &ConfigArgs) -> Instruction {
        ix(
            self.program,
            "update_config",
            args,
            vec![sr(self.authority), w(self.config())],
        )
    }

    pub fn open_epoch(&self, args: &OpenEpochArgs) -> Instruction {
        let n = args.number;
        ix(
            self.program,
            "open_epoch",
            args,
            vec![
                sw(self.authority),
                w(self.config()),
                w(self.epoch(n)),
                w(self.escrow(n)),
                r(self.mint),
                r(self.token_program),
                r(SYSTEM),
            ],
        )
    }

    /// `place_bet`, co-signed by `compliance` (which also pays the Bet rent).
    pub fn place_bet(
        &self,
        number: u64,
        bettor: &Pubkey,
        bettor_token: &Pubkey,
        compliance: &Pubkey,
        side: Side,
        units: u64,
    ) -> Instruction {
        ix(
            self.program,
            "place_bet",
            &(side, units),
            vec![
                sr(*bettor),
                sw(*compliance),
                r(self.config()),
                w(self.epoch(number)),
                w(self.bet(number, bettor, side)),
                w(*bettor_token),
                w(self.escrow(number)),
                r(self.mint),
                r(self.token_program),
                r(SYSTEM),
            ],
        )
    }

    fn ops_epoch(&self, name: &str, number: u64, args: &impl BorshSerialize) -> Instruction {
        ix(
            self.program,
            name,
            args,
            vec![sr(self.authority), r(self.config()), w(self.epoch(number))],
        )
    }

    pub fn close_betting(&self, number: u64, key_fingerprint: [u8; 32]) -> Instruction {
        self.ops_epoch("close_betting", number, &key_fingerprint)
    }

    pub fn abort_epoch(&self, number: u64) -> Instruction {
        self.ops_epoch("abort_epoch", number, &())
    }

    pub fn authorize_payout(&self, number: u64, payout_hash: [u8; 32]) -> Instruction {
        self.ops_epoch("authorize_payout", number, &payout_hash)
    }

    pub fn record_fees(&self, number: u64, collected_lamports: u64) -> Instruction {
        self.ops_epoch("record_fees", number, &collected_lamports)
    }

    pub fn post_outcome(&self, number: u64, args: &OutcomeArgs) -> Instruction {
        ix(
            self.program,
            "post_outcome",
            args,
            vec![
                sr(self.authority),
                r(self.config()),
                w(self.epoch(number)),
                w(self.escrow(number)),
                w(self.mint),
                r(self.token_program),
            ],
        )
    }

    pub fn refund_bet(
        &self,
        number: u64,
        cranker: &Pubkey,
        bet: &Bet,
        bettor_token: &Pubkey,
    ) -> Instruction {
        ix(
            self.program,
            "refund_bet",
            &(),
            vec![
                sr(*cranker),
                r(self.config()),
                w(self.epoch(number)),
                w(self.bet(number, &bet.wallet, bet.side)),
                w(bet.rent_payer),
                w(self.escrow(number)),
                w(*bettor_token),
                r(self.mint),
                r(self.token_program),
            ],
        )
    }

    pub fn settle_bet(&self, number: u64, payout: &Pubkey, bet: &Bet) -> Instruction {
        ix(
            self.program,
            "settle_bet",
            &(),
            vec![
                sw(*payout),
                r(self.config()),
                w(self.epoch(number)),
                w(self.bet(number, &bet.wallet, bet.side)),
                w(bet.wallet),
                w(bet.rent_payer),
                r(SYSTEM),
            ],
        )
    }

    pub fn close_escrow(&self, number: u64) -> Instruction {
        ix(
            self.program,
            "close_escrow",
            &(),
            vec![
                sw(self.authority),
                r(self.config()),
                r(self.epoch(number)),
                w(self.escrow(number)),
                r(self.token_program),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    const IDL: &str = include_str!("../../../programs/jlbrk-bets/idl/jlbrk_bets.json");

    fn client() -> BetsClient {
        BetsClient {
            program: Pubkey::from_str_const("8iSt9P9yy5LNHe4RozcX8NY6e9f9Ynv9KXTTzr4vNavB"),
            authority: Pubkey::new_unique(),
            mint: Pubkey::new_unique(),
            token_program: crate::programs::TOKEN_2022,
        }
    }

    /// Every builder matches the IDL: discriminator, account count, and each
    /// account's signer and writable flags in order.
    #[test]
    fn builders_match_the_idl() {
        let idl: Value = serde_json::from_str(IDL).unwrap();
        let c = client();
        let bet = Bet {
            epoch: c.epoch(1),
            wallet: Pubkey::new_unique(),
            side: Side::Defender,
            units: 1,
            escrowed: 1,
            rent_payer: Pubkey::new_unique(),
            bump: 0,
        };
        let any = Pubkey::new_unique();
        let cfg = ConfigArgs {
            compliance: any,
            payout: any,
            treasury: any,
            min_buy_in_micro_usd: 1,
            team_bps: 1,
            settle_timeout_secs: 1,
        };
        let open = OpenEpochArgs {
            number: 1,
            epoch_id: [0; 32],
            p_twap_usd_e18: 1,
            twap_start: 0,
            twap_end: 1,
            twap_samples_hash: [0; 32],
            betting_slots: 1,
            live_end_at: 2,
        };
        let out = OutcomeArgs {
            winner: Side::Attacker,
            report_hash: [0; 32],
            transcript_hash: [0; 32],
            t_leak_ms: None,
        };
        let built = [
            ("init_config", c.init_config(&cfg)),
            ("update_config", c.update_config(&cfg)),
            ("open_epoch", c.open_epoch(&open)),
            (
                "place_bet",
                c.place_bet(1, &any, &any, &any, Side::Attacker, 1),
            ),
            ("close_betting", c.close_betting(1, [0; 32])),
            ("abort_epoch", c.abort_epoch(1)),
            ("post_outcome", c.post_outcome(1, &out)),
            ("refund_bet", c.refund_bet(1, &any, &bet, &any)),
            ("record_fees", c.record_fees(1, 1)),
            ("authorize_payout", c.authorize_payout(1, [0; 32])),
            ("settle_bet", c.settle_bet(1, &any, &bet)),
            ("close_escrow", c.close_escrow(1)),
        ];
        let instructions = idl["instructions"].as_array().unwrap();
        assert_eq!(
            built.len(),
            instructions.len(),
            "every program instruction has a builder"
        );
        for (name, ix) in &built {
            let spec = instructions
                .iter()
                .find(|i| i["name"] == *name)
                .unwrap_or_else(|| panic!("{name} in IDL"));
            let disc: Vec<u8> = serde_json::from_value(spec["discriminator"].clone()).unwrap();
            assert_eq!(ix.data[..8], disc[..], "{name} discriminator");
            let accounts = spec["accounts"].as_array().unwrap();
            assert_eq!(ix.accounts.len(), accounts.len(), "{name} account count");
            for (m, a) in ix.accounts.iter().zip(accounts) {
                let signer = a["signer"].as_bool().unwrap_or(false);
                let writable = a["writable"].as_bool().unwrap_or(false);
                assert_eq!(
                    (m.is_signer, m.is_writable),
                    (signer, writable),
                    "{name}.{}",
                    a["name"]
                );
            }
        }
    }

    #[test]
    fn account_layouts_match_the_idl_field_order() {
        let idl: Value = serde_json::from_str(IDL).unwrap();
        let fields = |name: &str| -> Vec<String> {
            let t = idl["types"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == name)
                .unwrap();
            t["type"]["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| f["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            fields("Bet"),
            [
                "epoch",
                "wallet",
                "side",
                "units",
                "escrowed",
                "rent_payer",
                "bump"
            ]
        );
        assert_eq!(fields("Config").len(), 12);
        let epoch = fields("Epoch");
        assert_eq!(epoch.len(), 34);
        assert_eq!(&epoch[..4], ["config", "number", "epoch_id", "status"]);
        assert_eq!(
            &epoch[30..],
            ["paid_lamports", "paid_units", "bump", "escrow_bump"]
        );
        for (name, disc) in [("Bet", "Bet"), ("Config", "Config"), ("Epoch", "Epoch")] {
            let a = idl["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["name"] == name)
                .unwrap();
            let d: Vec<u8> = serde_json::from_value(a["discriminator"].clone()).unwrap();
            assert_eq!(d, anchor_account_discriminator(disc));
        }
    }

    #[test]
    fn epoch_ids_are_zero_padded_ascii() {
        let b = epoch_id_bytes("epo_01JABCDEFGHJKMNPQRSTVWXYZ0");
        assert_eq!(&b[..4], b"epo_");
        assert_eq!(b[31], 0);
    }
}
