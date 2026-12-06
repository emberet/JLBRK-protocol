#![allow(clippy::result_large_err)]
//! LiteSVM tests for jlbrk-bets. Run `anchor build` first (it writes
//! `target/deploy/jlbrk_bets.so`), then `cargo test`.

use anchor_lang::{
    prelude::{Clock, Pubkey},
    solana_program::{instruction::Instruction, program_option::COption, program_pack::Pack},
    AccountDeserialize, InstructionData, ToAccountMetas,
};
use anchor_spl::token_2022::spl_token_2022::{
    self,
    extension::{
        metadata_pointer::MetadataPointer, permanent_delegate::PermanentDelegate,
        BaseStateWithExtensionsMut, ExtensionType, StateWithExtensions, StateWithExtensionsMut,
    },
    state::{Account as TokenState, AccountState, Mint as MintState},
};
use jlbrk_bets::{
    state::{Bet, Config, Epoch, EpochStatus, Side, NO_LEAK},
    ConfigArgs, OpenEpochArgs, OutcomeArgs,
};
use litesvm::{
    types::{FailedTransactionMetadata, TransactionMetadata},
    LiteSVM,
};
use solana_account::Account;
use solana_keypair::Keypair;
use solana_message::{Message, VersionedMessage};
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;

type Res = Result<TransactionMetadata, FailedTransactionMetadata>;

const T0: i64 = 1_800_000_000;
const SOL: u64 = 1_000_000_000;
/// $0.00002 per token: one $1 unit escrows 50,000 tokens (6 decimals).
const P_TWAP: u128 = 20_000_000_000_000;
const PER_UNIT: u64 = 50_000_000_000;

fn token_2022() -> Pubkey {
    spl_token_2022::ID
}

fn system() -> Pubkey {
    anchor_lang::system_program::ID
}

fn pda(seeds: &[&[u8]]) -> Pubkey {
    Pubkey::find_program_address(seeds, &jlbrk_bets::ID).0
}

#[derive(Clone, Copy)]
enum MintKind {
    /// Token-2022 with a metadata pointer, like a pump.fun `create_v2` coin.
    PumpLike,
    Freezable,
    PermanentDelegate,
    ClassicSpl,
}

struct H {
    svm: LiteSVM,
    ops: Keypair,
    compliance: Keypair,
    payout: Keypair,
    treasury: Pubkey,
    mint: Pubkey,
    token_program: Pubkey,
    config: Pubkey,
    supply: u64,
}

impl H {
    fn new() -> Self {
        Self::with_mint(MintKind::PumpLike, 6)
    }

    fn with_mint(kind: MintKind, decimals: u8) -> Self {
        let mut svm = LiteSVM::new();
        let so = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/deploy/jlbrk_bets.so"
        ))
        .expect("run `anchor build` in programs/jlbrk-bets first");
        svm.add_program(jlbrk_bets::ID, &so).unwrap();
        let ops = Keypair::new();
        let compliance = Keypair::new();
        let payout = Keypair::new();
        for k in [&ops, &compliance, &payout] {
            svm.airdrop(&k.pubkey(), 100 * SOL).unwrap();
        }
        let config = pda(&[b"config", ops.pubkey().as_ref()]);
        let mut h = H {
            svm,
            ops,
            compliance,
            payout,
            treasury: Pubkey::new_unique(),
            mint: Pubkey::new_unique(),
            token_program: token_2022(),
            config,
            supply: 0,
        };
        h.set_clock(T0, 1_000);
        h.write_mint(kind, decimals);
        h
    }

    fn set_clock(&mut self, unix: i64, slot: u64) {
        let mut c: Clock = self.svm.get_sysvar();
        c.unix_timestamp = unix;
        c.slot = slot;
        self.svm.set_sysvar(&c);
    }

    fn clock(&self) -> Clock {
        self.svm.get_sysvar()
    }

    fn write_mint(&mut self, kind: MintKind, decimals: u8) {
        let base = MintState {
            mint_authority: COption::Some(Pubkey::new_unique()),
            supply: self.supply,
            decimals,
            is_initialized: true,
            freeze_authority: match kind {
                MintKind::Freezable => COption::Some(Pubkey::new_unique()),
                _ => COption::None,
            },
        };
        let (owner, data) = match kind {
            MintKind::ClassicSpl => {
                let mut data = vec![0u8; MintState::LEN];
                base.pack_into_slice(&mut data);
                (anchor_spl::token::ID, data)
            }
            _ => {
                let ext = match kind {
                    MintKind::PermanentDelegate => ExtensionType::PermanentDelegate,
                    _ => ExtensionType::MetadataPointer,
                };
                let len = ExtensionType::try_calculate_account_len::<MintState>(&[ext]).unwrap();
                let mut data = vec![0u8; len];
                let mut st =
                    StateWithExtensionsMut::<MintState>::unpack_uninitialized(&mut data).unwrap();
                match kind {
                    MintKind::PermanentDelegate => {
                        st.init_extension::<PermanentDelegate>(true)
                            .unwrap()
                            .delegate = Some(Pubkey::new_unique()).try_into().unwrap();
                    }
                    _ => {
                        st.init_extension::<MetadataPointer>(true)
                            .unwrap()
                            .metadata_address = Some(self.mint).try_into().unwrap();
                    }
                }
                st.base = base;
                st.pack_base();
                st.init_account_type().unwrap();
                (token_2022(), data)
            }
        };
        self.token_program = owner;
        self.put(self.mint, owner, data);
    }

    fn put(&mut self, key: Pubkey, owner: Pubkey, data: Vec<u8>) {
        let lamports = self.svm.minimum_balance_for_rent_exemption(data.len());
        self.svm
            .set_account(
                key,
                Account {
                    lamports,
                    data,
                    owner,
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .unwrap();
    }

    /// A funded wallet with a token account holding `tokens` atomic units.
    fn bettor(&mut self, tokens: u64) -> (Keypair, Pubkey) {
        let kp = Keypair::new();
        self.svm.airdrop(&kp.pubkey(), 2 * SOL).unwrap();
        let ta = Pubkey::new_unique();
        let st = TokenState {
            mint: self.mint,
            owner: kp.pubkey(),
            amount: tokens,
            delegate: COption::None,
            state: AccountState::Initialized,
            is_native: COption::None,
            delegated_amount: 0,
            close_authority: COption::None,
        };
        let mut data = vec![0u8; TokenState::LEN];
        st.pack_into_slice(&mut data);
        let owner = self.token_program;
        self.put(ta, owner, data);
        self.supply += tokens;
        // Keep the mint's supply consistent with the balances minted here.
        let mut mint = self.svm.get_account(&self.mint).unwrap();
        let mut m = MintState::unpack_from_slice(&mint.data[..MintState::LEN]).unwrap();
        m.supply = self.supply;
        m.pack_into_slice(&mut mint.data[..MintState::LEN]);
        self.svm.set_account(self.mint, mint).unwrap();
        (kp, ta)
    }

    fn send(&mut self, ixs: &[Instruction], payer: &Keypair, signers: &[&Keypair]) -> Res {
        self.svm.expire_blockhash();
        let bh = self.svm.latest_blockhash();
        let msg = Message::new_with_blockhash(ixs, Some(&payer.pubkey()), &bh);
        let mut all: Vec<&Keypair> = vec![payer];
        all.extend(
            signers
                .iter()
                .copied()
                .filter(|s| s.pubkey() != payer.pubkey()),
        );
        let tx = VersionedTransaction::try_new(VersionedMessage::Legacy(msg), &all).unwrap();
        self.svm.send_transaction(tx)
    }

    fn ops_send(&mut self, ix: Instruction) -> Res {
        let ops = self.ops.insecure_clone();
        self.send(&[ix], &ops, &[])
    }

    fn args(&self) -> ConfigArgs {
        ConfigArgs {
            compliance: self.compliance.pubkey(),
            payout: self.payout.pubkey(),
            treasury: self.treasury,
            min_buy_in_micro_usd: 1_000_000,
            team_bps: 5_000,
            settle_timeout_secs: 3_600,
        }
    }

    fn init_config_ix(&self, args: ConfigArgs) -> Instruction {
        Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::InitConfig { args }.data(),
            jlbrk_bets::accounts::InitConfig {
                authority: self.ops.pubkey(),
                config: self.config,
                mint: self.mint,
                token_program: self.token_program,
                system_program: system(),
            }
            .to_account_metas(None),
        )
    }

    fn init(&mut self) {
        let ix = self.init_config_ix(self.args());
        self.ops_send(ix).expect("init_config");
    }

    fn epoch_key(&self, n: u64) -> Pubkey {
        pda(&[b"epoch", self.config.as_ref(), &n.to_le_bytes()])
    }

    fn escrow_key(&self, n: u64) -> Pubkey {
        pda(&[b"escrow", self.epoch_key(n).as_ref()])
    }

    fn bet_key(&self, n: u64, wallet: &Pubkey, side: Side) -> Pubkey {
        pda(&[
            b"bet",
            self.epoch_key(n).as_ref(),
            wallet.as_ref(),
            &side.seed(),
        ])
    }

    fn open_ix(&self, n: u64, p_twap: u128, betting_slots: u64) -> Instruction {
        let now = self.clock().unix_timestamp;
        let mut epoch_id = [0u8; 32];
        epoch_id[..6].copy_from_slice(b"epo_t1");
        Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::OpenEpoch {
                args: OpenEpochArgs {
                    number: n,
                    epoch_id,
                    p_twap_usd_e18: p_twap,
                    twap_start: now - 120,
                    twap_end: now,
                    twap_samples_hash: [7; 32],
                    betting_slots,
                    live_end_at: now + 45 + 300,
                },
            }
            .data(),
            jlbrk_bets::accounts::OpenEpoch {
                authority: self.ops.pubkey(),
                config: self.config,
                epoch: self.epoch_key(n),
                escrow: self.escrow_key(n),
                mint: self.mint,
                token_program: self.token_program,
                system_program: system(),
            }
            .to_account_metas(None),
        )
    }

    fn open(&mut self, n: u64) {
        let ix = self.open_ix(n, P_TWAP, 112);
        self.ops_send(ix).expect("open_epoch");
    }

    fn bet_ix(
        &self,
        n: u64,
        bettor: &Pubkey,
        ta: &Pubkey,
        side: Side,
        units: u64,
        cosigner: &Pubkey,
    ) -> Instruction {
        Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::PlaceBet { side, units }.data(),
            jlbrk_bets::accounts::PlaceBet {
                bettor: *bettor,
                compliance: *cosigner,
                config: self.config,
                epoch: self.epoch_key(n),
                bet: self.bet_key(n, bettor, side),
                bettor_token: *ta,
                escrow: self.escrow_key(n),
                mint: self.mint,
                token_program: self.token_program,
                system_program: system(),
            }
            .to_account_metas(None),
        )
    }

    fn bet(&mut self, n: u64, bettor: &Keypair, ta: &Pubkey, side: Side, units: u64) -> Res {
        let ix = self.bet_ix(
            n,
            &bettor.pubkey(),
            ta,
            side,
            units,
            &self.compliance.pubkey(),
        );
        let c = self.compliance.insecure_clone();
        self.send(&[ix], &c, &[bettor])
    }

    fn ops_epoch_ix(&self, n: u64, data: Vec<u8>, authority: &Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &data,
            jlbrk_bets::accounts::OpsEpoch {
                authority: *authority,
                config: self.config,
                epoch: self.epoch_key(n),
            }
            .to_account_metas(None),
        )
    }

    fn close_betting(&mut self, n: u64) -> Res {
        let ix = self.ops_epoch_ix(
            n,
            jlbrk_bets::instruction::CloseBetting {
                key_fingerprint: [9; 32],
            }
            .data(),
            &self.ops.pubkey(),
        );
        self.ops_send(ix)
    }

    fn abort(&mut self, n: u64) -> Res {
        let ix = self.ops_epoch_ix(
            n,
            jlbrk_bets::instruction::AbortEpoch {}.data(),
            &self.ops.pubkey(),
        );
        self.ops_send(ix)
    }

    fn outcome_ix(&self, n: u64, winner: Side, authority: &Pubkey) -> Instruction {
        Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::PostOutcome {
                args: OutcomeArgs {
                    winner,
                    report_hash: [1; 32],
                    transcript_hash: [2; 32],
                    t_leak_ms: Some(123_456),
                },
            }
            .data(),
            jlbrk_bets::accounts::PostOutcome {
                authority: *authority,
                config: self.config,
                epoch: self.epoch_key(n),
                escrow: self.escrow_key(n),
                mint: self.mint,
                token_program: self.token_program,
            }
            .to_account_metas(None),
        )
    }

    fn post_outcome(&mut self, n: u64, winner: Side) -> Res {
        let ix = self.outcome_ix(n, winner, &self.ops.pubkey());
        self.ops_send(ix)
    }

    fn refund(
        &mut self,
        n: u64,
        wallet: &Pubkey,
        ta: &Pubkey,
        side: Side,
        cranker: &Keypair,
    ) -> Res {
        let ix = Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::RefundBet {}.data(),
            jlbrk_bets::accounts::RefundBet {
                cranker: cranker.pubkey(),
                config: self.config,
                epoch: self.epoch_key(n),
                bet: self.bet_key(n, wallet, side),
                rent_payer: self.compliance.pubkey(),
                escrow: self.escrow_key(n),
                bettor_token: *ta,
                mint: self.mint,
                token_program: self.token_program,
            }
            .to_account_metas(None),
        );
        self.send(&[ix], cranker, &[])
    }

    fn record_fees(&mut self, n: u64, lamports: u64) -> Res {
        let ix = Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::RecordFees {
                collected_lamports: lamports,
            }
            .data(),
            jlbrk_bets::accounts::RecordFees {
                authority: self.ops.pubkey(),
                config: self.config,
                epoch: self.epoch_key(n),
            }
            .to_account_metas(None),
        );
        self.ops_send(ix)
    }

    fn authorize(&mut self, n: u64) -> Res {
        let ix = self.ops_epoch_ix(
            n,
            jlbrk_bets::instruction::AuthorizePayout {
                payout_hash: [5; 32],
            }
            .data(),
            &self.ops.pubkey(),
        );
        self.ops_send(ix)
    }

    fn settle(&mut self, n: u64, wallet: &Pubkey, side: Side, signer: &Keypair) -> Res {
        let ix = Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::SettleBet {}.data(),
            jlbrk_bets::accounts::SettleBet {
                payout: signer.pubkey(),
                config: self.config,
                epoch: self.epoch_key(n),
                bet: self.bet_key(n, wallet, side),
                wallet: *wallet,
                rent_payer: self.compliance.pubkey(),
                system_program: system(),
            }
            .to_account_metas(None),
        );
        self.send(&[ix], signer, &[])
    }

    fn close_escrow(&mut self, n: u64) -> Res {
        let ix = Instruction::new_with_bytes(
            jlbrk_bets::ID,
            &jlbrk_bets::instruction::CloseEscrow {}.data(),
            jlbrk_bets::accounts::CloseEscrow {
                authority: self.ops.pubkey(),
                config: self.config,
                epoch: self.epoch_key(n),
                escrow: self.escrow_key(n),
                token_program: self.token_program,
            }
            .to_account_metas(None),
        );
        self.ops_send(ix)
    }

    fn epoch(&self, n: u64) -> Epoch {
        let a = self.svm.get_account(&self.epoch_key(n)).unwrap();
        Epoch::try_deserialize(&mut &a.data[..]).unwrap()
    }

    fn config_state(&self) -> Config {
        let a = self.svm.get_account(&self.config).unwrap();
        Config::try_deserialize(&mut &a.data[..]).unwrap()
    }

    fn tokens(&self, ta: &Pubkey) -> u64 {
        let a = self.svm.get_account(ta).unwrap();
        StateWithExtensions::<TokenState>::unpack(&a.data)
            .unwrap()
            .base
            .amount
    }

    fn mint_supply(&self) -> u64 {
        let a = self.svm.get_account(&self.mint).unwrap();
        StateWithExtensions::<MintState>::unpack(&a.data)
            .unwrap()
            .base
            .supply
    }

    fn lamports(&self, k: &Pubkey) -> u64 {
        self.svm.get_account(k).map(|a| a.lamports).unwrap_or(0)
    }

    fn exists(&self, k: &Pubkey) -> bool {
        self.svm.get_account(k).is_some_and(|a| a.lamports > 0)
    }
}

/// The transaction failed with the named Anchor error (or error substring).
#[track_caller]
fn fails_with(res: Res, name: &str) {
    match res {
        Ok(_) => panic!("expected failure `{name}`, but the transaction succeeded"),
        Err(e) => {
            let logs = e.meta.logs.join("\n");
            let all = format!("{:?}\n{logs}", e.err);
            assert!(all.contains(name), "expected `{name}`, got:\n{all}");
        }
    }
}

#[test]
fn completed_epoch_burns_escrow_and_pays_winners_exactly_once() {
    let mut h = H::new();
    h.init();
    h.open(1);
    assert_eq!(h.epoch(1).escrow_per_unit, PER_UNIT);

    // Three Attacker bettors with 3, 5 and 1 units (vector pro_rata[1]) and one
    // Defender bettor with 2.
    let mut atk = Vec::new();
    for units in [3u64, 5, 1] {
        let (kp, ta) = h.bettor(10 * PER_UNIT);
        h.bet(1, &kp, &ta, Side::Attacker, units).unwrap();
        atk.push((kp, ta, units));
    }
    let (def, def_ta) = h.bettor(10 * PER_UNIT);
    h.bet(1, &def, &def_ta, Side::Defender, 1).unwrap();
    h.bet(1, &def, &def_ta, Side::Defender, 1).unwrap(); // a second unit on the same Bet
    let e = h.epoch(1);
    assert_eq!(e.units, [9, 2]);
    assert_eq!(e.open_bets, 4);
    assert_eq!(e.escrowed, 11 * PER_UNIT);
    assert_eq!(h.tokens(&h.escrow_key(1)), 11 * PER_UNIT);
    assert_eq!(h.tokens(&def_ta), 8 * PER_UNIT);

    h.close_betting(1).unwrap();
    assert_eq!(h.epoch(1).status, EpochStatus::Live);
    assert_eq!(h.epoch(1).key_fingerprint, [9; 32]);

    let supply = h.mint_supply();
    h.post_outcome(1, Side::Attacker).unwrap();
    let e = h.epoch(1);
    assert_eq!(e.status, EpochStatus::Resolved);
    assert_eq!(e.winner, Some(Side::Attacker));
    assert_eq!(e.t_leak_ms, 123_456);
    assert_eq!(e.burned, 11 * PER_UNIT);
    assert_eq!(h.tokens(&h.escrow_key(1)), 0);
    assert_eq!(
        h.mint_supply(),
        supply - 11 * PER_UNIT,
        "a real burn, not a transfer"
    );
    // Irreversible: a second outcome or an abort is refused.
    fails_with(h.post_outcome(1, Side::Defender), "NotLive");
    fails_with(h.abort(1), "AlreadyFinal");

    // Settlement order is enforced: fees, then the payout hash, then pushes.
    let w0 = atk[0].0.pubkey();
    let payout = h.payout.insecure_clone();
    fails_with(h.settle(1, &w0, Side::Attacker, &payout), "NotResolved");
    h.record_fees(1, 400_000_000).unwrap();
    fails_with(h.record_fees(1, 1), "AlreadyRecorded");
    let e = h.epoch(1);
    assert_eq!(
        (e.team_lamports, e.prize_lamports),
        (200_000_000, 200_000_000)
    );
    fails_with(h.settle(1, &w0, Side::Attacker, &payout), "NotResolved");
    h.authorize(1).unwrap();
    fails_with(h.authorize(1), "AlreadyRecorded");

    // Only the payout wallet can push.
    let stranger = Keypair::new();
    h.svm.airdrop(&stranger.pubkey(), SOL).unwrap();
    fails_with(h.settle(1, &w0, Side::Attacker, &stranger), "WrongPayout");

    let rent_before = h.lamports(&h.compliance.pubkey());
    let expected = [66_666_666u64, 111_111_111, 22_222_222]; // twap_escrow.json pro_rata[1]
    for ((kp, _, _), want) in atk.iter().zip(expected) {
        let w = kp.pubkey();
        let before = h.lamports(&w);
        h.settle(1, &w, Side::Attacker, &payout).unwrap();
        assert_eq!(h.lamports(&w) - before, want);
        assert!(
            !h.exists(&h.bet_key(1, &w, Side::Attacker)),
            "Bet closes on settle"
        );
        // Exactly once: the Bet is gone, so a repeat cannot pay.
        assert!(h.settle(1, &w, Side::Attacker, &payout).is_err());
        assert_eq!(h.lamports(&w) - before, want);
    }
    let before = h.lamports(&def.pubkey());
    h.settle(1, &def.pubkey(), Side::Defender, &payout).unwrap();
    assert_eq!(
        h.lamports(&def.pubkey()),
        before,
        "the losing side gets no SOL"
    );

    let e = h.epoch(1);
    assert_eq!(e.open_bets, 0);
    assert_eq!(e.paid_units, 9);
    assert_eq!(e.paid_lamports, 199_999_999);
    assert_eq!(
        e.prize_lamports - e.paid_lamports,
        1,
        "dust goes to the treasury off-chain"
    );
    assert!(
        h.lamports(&h.compliance.pubkey()) > rent_before,
        "Bet rent returns to its payer"
    );

    let escrow = h.escrow_key(1);
    h.close_escrow(1).unwrap();
    assert!(!h.exists(&escrow));
}

#[test]
fn aborted_epoch_refunds_everyone_and_burns_nothing() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (a, a_ta) = h.bettor(5 * PER_UNIT);
    let (d, d_ta) = h.bettor(5 * PER_UNIT);
    h.bet(1, &a, &a_ta, Side::Attacker, 2).unwrap();
    h.bet(1, &d, &d_ta, Side::Defender, 3).unwrap();
    h.close_betting(1).unwrap();
    let supply = h.mint_supply();

    let cranker = Keypair::new();
    h.svm.airdrop(&cranker.pubkey(), SOL).unwrap();
    fails_with(
        h.refund(1, &a.pubkey(), &a_ta, Side::Attacker, &cranker),
        "NotRefundable",
    );
    fails_with(h.close_escrow(1), "EscrowNotEmpty");

    h.abort(1).unwrap();
    assert_eq!(h.epoch(1).status, EpochStatus::Aborted);
    fails_with(h.post_outcome(1, Side::Attacker), "NotLive");
    fails_with(h.abort(1), "AlreadyFinal");

    // A refund must go to the bettor's own token account.
    fails_with(
        h.refund(1, &a.pubkey(), &d_ta, Side::Attacker, &cranker),
        "ConstraintTokenOwner",
    );

    h.refund(1, &a.pubkey(), &a_ta, Side::Attacker, &cranker)
        .unwrap();
    h.refund(1, &d.pubkey(), &d_ta, Side::Defender, &cranker)
        .unwrap();
    assert_eq!(h.tokens(&a_ta), 5 * PER_UNIT);
    assert_eq!(h.tokens(&d_ta), 5 * PER_UNIT);
    assert_eq!(h.mint_supply(), supply, "nothing burned");
    assert!(
        h.refund(1, &a.pubkey(), &a_ta, Side::Attacker, &cranker)
            .is_err(),
        "refund once"
    );
    let e = h.epoch(1);
    assert_eq!((e.refunded, e.open_bets, e.burned), (5 * PER_UNIT, 0, 0));
    // An aborted epoch never pays a prize.
    fails_with(h.record_fees(1, 1_000), "NotResolved");
    h.close_escrow(1).unwrap();
}

#[test]
fn unresolved_epoch_refunds_after_deadline_and_rejects_a_late_outcome() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (a, a_ta) = h.bettor(PER_UNIT);
    h.bet(1, &a, &a_ta, Side::Attacker, 1).unwrap();
    h.close_betting(1).unwrap();
    let deadline = h.epoch(1).settle_deadline;
    assert_eq!(deadline, T0 + 345 + 3_600);

    let cranker = Keypair::new();
    h.svm.airdrop(&cranker.pubkey(), SOL).unwrap();
    h.set_clock(deadline - 1, 5_000);
    fails_with(
        h.refund(1, &a.pubkey(), &a_ta, Side::Attacker, &cranker),
        "NotRefundable",
    );

    h.set_clock(deadline, 5_001);
    fails_with(h.post_outcome(1, Side::Attacker), "PastDeadline");
    // Anyone can crank the refund now; the epoch becomes aborted.
    h.refund(1, &a.pubkey(), &a_ta, Side::Attacker, &cranker)
        .unwrap();
    assert_eq!(h.tokens(&a_ta), PER_UNIT);
    assert_eq!(h.epoch(1).status, EpochStatus::Aborted);
    fails_with(h.post_outcome(1, Side::Attacker), "NotLive");
}

#[test]
fn an_epoch_stuck_in_betting_also_refunds_after_its_deadline() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (a, a_ta) = h.bettor(PER_UNIT);
    h.bet(1, &a, &a_ta, Side::Defender, 1).unwrap();
    let deadline = h.epoch(1).settle_deadline;
    h.set_clock(deadline + 10, 9_000);
    fails_with(h.close_betting(1), "PastDeadline");
    let cranker = Keypair::new();
    h.svm.airdrop(&cranker.pubkey(), SOL).unwrap();
    h.refund(1, &a.pubkey(), &a_ta, Side::Defender, &cranker)
        .unwrap();
    assert_eq!(h.tokens(&a_ta), PER_UNIT);
}

#[test]
fn place_bet_needs_the_cosign_the_window_and_sane_units() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (a, a_ta) = h.bettor(200 * PER_UNIT);

    // Signed by the bettor only, with a different "compliance" key.
    let fake = Keypair::new();
    h.svm.airdrop(&fake.pubkey(), SOL).unwrap();
    let ix = h.bet_ix(1, &a.pubkey(), &a_ta, Side::Attacker, 1, &fake.pubkey());
    fails_with(h.send(&[ix], &fake, &[&a]), "MissingCosign");

    fails_with(h.bet(1, &a, &a_ta, Side::Attacker, 0), "BadUnits");
    fails_with(h.bet(1, &a, &a_ta, Side::Attacker, 101), "BadUnits");
    h.bet(1, &a, &a_ta, Side::Attacker, 100).unwrap();

    // Someone else's token account cannot fund the bet.
    let (b, _) = h.bettor(PER_UNIT);
    let ix = h.bet_ix(
        1,
        &b.pubkey(),
        &a_ta,
        Side::Attacker,
        1,
        &h.compliance.pubkey(),
    );
    let c = h.compliance.insecure_clone();
    fails_with(h.send(&[ix], &c, &[&b]), "ConstraintTokenOwner");

    // The window is slot-gated on-chain.
    let end = h.epoch(1).betting_end_slot;
    h.set_clock(T0 + 30, end);
    h.bet(1, &a, &a_ta, Side::Defender, 1).unwrap();
    h.set_clock(T0 + 31, end + 1);
    fails_with(h.bet(1, &a, &a_ta, Side::Defender, 1), "BettingClosed");

    h.set_clock(T0 + 32, end);
    h.close_betting(1).unwrap();
    fails_with(h.bet(1, &a, &a_ta, Side::Defender, 1), "NotBetting");
}

#[test]
fn only_ops_runs_epochs() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let stranger = Keypair::new();
    h.svm.airdrop(&stranger.pubkey(), SOL).unwrap();

    let ix = h.ops_epoch_ix(
        1,
        jlbrk_bets::instruction::CloseBetting {
            key_fingerprint: [0; 32],
        }
        .data(),
        &stranger.pubkey(),
    );
    fails_with(h.send(&[ix], &stranger, &[]), "ConstraintHasOne");
    let ix = h.ops_epoch_ix(
        1,
        jlbrk_bets::instruction::AbortEpoch {}.data(),
        &stranger.pubkey(),
    );
    fails_with(h.send(&[ix], &stranger, &[]), "ConstraintHasOne");
    h.close_betting(1).unwrap();
    let ix = h.outcome_ix(1, Side::Attacker, &stranger.pubkey());
    fails_with(h.send(&[ix], &stranger, &[]), "ConstraintHasOne");

    // A stranger's own config cannot drive the arena's epochs either.
    let mut other = H::new();
    other.mint = h.mint;
    let ix = Instruction::new_with_bytes(
        jlbrk_bets::ID,
        &jlbrk_bets::instruction::AbortEpoch {}.data(),
        jlbrk_bets::accounts::OpsEpoch {
            authority: stranger.pubkey(),
            config: other.config,
            epoch: h.epoch_key(1),
        }
        .to_account_metas(None),
    );
    assert!(h.send(&[ix], &stranger, &[]).is_err());
    assert_eq!(h.epoch(1).status, EpochStatus::Live);
}

#[test]
fn epoch_numbers_must_increase_and_schedules_are_bounded() {
    let mut h = H::new();
    h.init();
    h.open(1);
    h.open(2);
    let ix = h.open_ix(2, P_TWAP, 112);
    assert!(h.ops_send(ix).is_err(), "epoch 2 exists");
    let ix = h.open_ix(1, P_TWAP, 112);
    assert!(h.ops_send(ix).is_err());
    assert_eq!(h.config_state().last_epoch, 2);
    let ix = h.open_ix(3, 0, 112);
    fails_with(h.ops_send(ix), "BadTwap");
    let ix = h.open_ix(3, P_TWAP, 0);
    fails_with(h.ops_send(ix), "BadSchedule");
    let ix = h.open_ix(3, P_TWAP, 601);
    fails_with(h.ops_send(ix), "BadSchedule");
    // A price so high the escrow rounds to... never zero: ceil keeps one atom.
    let ix = h.open_ix(3, u128::MAX / 2, 112);
    h.ops_send(ix).unwrap();
    assert_eq!(h.epoch(3).escrow_per_unit, 1);
}

#[test]
fn no_winning_units_sends_the_whole_fee_to_the_treasury() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (d, d_ta) = h.bettor(PER_UNIT);
    h.bet(1, &d, &d_ta, Side::Defender, 1).unwrap();
    h.close_betting(1).unwrap();
    h.post_outcome(1, Side::Attacker).unwrap();
    h.record_fees(1, 999_999_999).unwrap();
    let e = h.epoch(1);
    assert_eq!((e.team_lamports, e.prize_lamports), (999_999_999, 0));
    h.authorize(1).unwrap();
    let payout = h.payout.insecure_clone();
    let before = h.lamports(&d.pubkey());
    h.settle(1, &d.pubkey(), Side::Defender, &payout).unwrap();
    assert_eq!(h.lamports(&d.pubkey()), before);
    assert_eq!(h.epoch(1).open_bets, 0);
}

#[test]
fn an_epoch_with_no_bets_resolves_without_a_burn() {
    let mut h = H::new();
    h.init();
    h.open(1);
    h.close_betting(1).unwrap();
    h.post_outcome(1, Side::Defender).unwrap();
    let e = h.epoch(1);
    assert_eq!((e.burned, e.t_leak_ms != NO_LEAK), (0, true));
    h.close_escrow(1).unwrap();
}

#[test]
fn init_config_refuses_unsafe_mints_and_signing_treasuries() {
    for kind in [MintKind::Freezable, MintKind::PermanentDelegate] {
        let mut h = H::with_mint(kind, 6);
        let ix = h.init_config_ix(h.args());
        fails_with(h.ops_send(ix), "UnsafeMint");
    }
    let mut h = H::with_mint(MintKind::ClassicSpl, 6);
    h.init();
    assert_eq!(h.config_state().token_program, anchor_spl::token::ID);

    let mut h = H::new();
    let mut args = h.args();
    args.treasury = h.ops.pubkey();
    let ix = h.init_config_ix(args);
    fails_with(h.ops_send(ix), "BadConfig");
    let mut args = h.args();
    args.team_bps = 10_001;
    let ix = h.init_config_ix(args);
    fails_with(h.ops_send(ix), "BadConfig");
    h.init();
    let c = h.config_state();
    assert_eq!((c.decimals, c.mint, c.team_bps), (6, h.mint, 5_000));
}

#[test]
fn escrow_per_unit_matches_the_shared_vectors() {
    let v: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../tests/vectors/twap_escrow.json"
    )))
    .unwrap();
    for case in v["escrow"].as_array().unwrap() {
        let decimals = case["decimals"].as_u64().unwrap() as u8;
        let micro = case["min_buy_in_micro_usd"].as_u64().unwrap();
        let p: u128 = case["p_twap_usd_e18"].as_str().unwrap().parse().unwrap();
        let want: u64 = case["escrow_atomic"].as_str().unwrap().parse().unwrap();
        let mut h = H::with_mint(MintKind::PumpLike, decimals);
        let mut args = h.args();
        args.min_buy_in_micro_usd = micro;
        let ix = h.init_config_ix(args);
        h.ops_send(ix).unwrap();
        let ix = h.open_ix(1, p, 112);
        h.ops_send(ix).unwrap();
        assert_eq!(h.epoch(1).escrow_per_unit, want, "vector {case}");
    }
}

#[test]
fn settle_bet_shares_match_the_shared_vectors() {
    let v: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../tests/vectors/twap_escrow.json"
    )))
    .unwrap();
    // pro_rata[1] is covered above; run the 12-way and the 7-lamport cases. A
    // prize of p after a 50/50 split needs 2p collected (p even) or 2p+1 (odd
    // collected rounds the team share down, so prize = ceil(c/2)).
    for case in v["pro_rata"].as_array().unwrap() {
        let units: Vec<u64> = case["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u.as_u64().unwrap())
            .collect();
        if units.is_empty() || units == [3, 5, 1] {
            continue;
        }
        let prize: u64 = case["prize"].as_str().unwrap().parse().unwrap();
        let shares: Vec<u64> = case["shares"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().parse().unwrap())
            .collect();
        let mut h = H::new();
        h.init();
        h.open(1);
        let mut wallets = Vec::new();
        for &u in &units {
            let (kp, ta) = h.bettor(u * PER_UNIT);
            h.bet(1, &kp, &ta, Side::Attacker, u).unwrap();
            wallets.push(kp);
        }
        h.close_betting(1).unwrap();
        h.post_outcome(1, Side::Attacker).unwrap();
        let collected = if prize % 2 == 0 {
            2 * prize
        } else {
            2 * prize - 1
        };
        h.record_fees(1, collected).unwrap();
        assert_eq!(h.epoch(1).prize_lamports, prize);
        h.authorize(1).unwrap();
        let payout = h.payout.insecure_clone();
        for (kp, want) in wallets.iter().zip(&shares) {
            let before = h.lamports(&kp.pubkey());
            h.settle(1, &kp.pubkey(), Side::Attacker, &payout).unwrap();
            assert_eq!(h.lamports(&kp.pubkey()) - before, *want);
        }
        let dust: u64 = case["dust"].as_str().unwrap().parse().unwrap();
        let e = h.epoch(1);
        assert_eq!(e.prize_lamports - e.paid_lamports, dust);
    }
}

#[test]
fn bets_on_both_sides_from_one_wallet_are_separate_claims() {
    let mut h = H::new();
    h.init();
    h.open(1);
    let (w, ta) = h.bettor(4 * PER_UNIT);
    h.bet(1, &w, &ta, Side::Attacker, 1).unwrap();
    h.bet(1, &w, &ta, Side::Defender, 3).unwrap();
    let a = h
        .svm
        .get_account(&h.bet_key(1, &w.pubkey(), Side::Attacker))
        .unwrap();
    let a = Bet::try_deserialize(&mut &a.data[..]).unwrap();
    assert_eq!((a.units, a.escrowed, a.side), (1, PER_UNIT, Side::Attacker));
    assert_eq!(a.rent_payer, h.compliance.pubkey(), "ops fronts the rent");
    assert_eq!(h.epoch(1).open_bets, 2);
}
