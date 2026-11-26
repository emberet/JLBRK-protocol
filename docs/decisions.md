# Build decisions for v0.5

The spec (`docs/jlbrk-v0.5-plan.md`, rev 0.5-plan-2) stays the source of truth.
This file records where the build deliberately departs from it or fills a gap,
and why. Each item says what the code does.

## Decisions Ember made (2026-11-26)

1. **Late leak: strict 300 s cutoff (spec §4.3 vs §6.1).** Only Defender output
   the engine has *received* before `live_secs` (300.000 s) can win it for the
   Attacker. Every in-flight combat call is cancelled at the buzzer; `grace_ms`
   plays no part in the outcome. The last probe is scheduled at 275 s, and a probe
   answer not received by 300 s is void.
2. **Bet gating: ops co-signs every bet (spec §8.7).** The wallet signs an
   18+/Terms acceptance message once per `tos_version` (stored server-side with
   `accepted_at` in UTC). To bet, the wallet signs the `place_bet` transaction
   first; the API checks the acceptance record, the betting window and the exact
   instruction shape, then co-signs and submits. The program rejects a bet without
   the compliance signature. Ops fronts the Bet-account rent and reclaims it at
   close, so a bettor needs only $JLBRK and the network fee.
3. **Stuck escrow: refund after timeout (spec §9.5).** Each Epoch account stores
   `settle_deadline` = scheduled live end + `settle_timeout_secs` (default 3600).
   Past it, with the epoch neither resolved nor aborted, anyone can crank
   `refund_bet` back to the original bettors and `post_outcome` is rejected. The
   engine records such an epoch as aborted: no burn, no prize.

## Where the spec bends to today's APIs

| # | Spec | Reality | What the code does |
|---|---|---|---|
| 1 | `bounded_config.temperature` 0–1.2 (§5.3) | API version `2026-10-21` rejects `temperature`/`top_p`/`top_k` on every model | The knob is `effort`: low / medium / high |
| 2 | Combat `max_output_tokens` 64–800, default 400 (§5.3, §10.3) | Haiku 5.5 thinks by default; thinking bills as output and counts against `max_tokens` | Combat calls send `thinking: {type: "disabled"}`, so the cap is the visible reply |
| 3 | No refusal handling | Both models can return HTTP 200 with `stop_reason: "refusal"` | `ProviderRefusal` event. Attacker: turn skipped and told to change approach. Defender: logged as no reply. Probes: a correct refusal on should-refuse items, void otherwise |
| 4 | Evolution returns full new prompts; two Sonnet jobs share $0.08 (§4.5, §5.5) | Full-card rewrites cost about $0.10–0.20 | Proposals are section-level ops (same schema and validator as runtime patches) applied to the parent card |
| 5 | Sonnet judge / report / evolution | Refusal classifiers; Sonnet 5.5 offers server-side fallback | Those calls send `fallbacks: "default"` with the beta header; every attempt in `usage.iterations` is billed; `claude-sonnet-5` is in `prices.toml`; `llm.sonnet_fallbacks` turns it off |
| 6 | Streamflow "Instant Payouts" fallback rail (§9.7) | No push-style SDK; `@streamflow/distributor` is claim-based with recipient-paid fees, which the spec forbids for prizes | `PayoutRail` trait; `batched_sol` is the real rail; Streamflow is a labelled stub that refuses to run |
| 7 | Pyth SOL/USD (§9.1) | Hermes now needs an API key | Default reads the Pyth SOL/USD feed account on-chain with a staleness check; Hermes if `PYTH_API_KEY` is set; `sol_usd_override` on devnet/localnet only |
| 8 | Fee collect is two instructions (§9.6) | Fees can sit in a per-curve/pool bucket until `sweep_creator_fee`; AMM fees arrive as WSOL | Settlement = sweep, collect (curve + AMM), unwrap; the amount comes from that transaction's own balance deltas |
| 9 | "pump.fun-shaped mint" (§9.2) | Holder-reward, fee-sharing and non-SOL-quoted coins break the 50/50 split | CA validation also rejects those, a wrong token program or decimals, and a creator that is not `wallets.creator_public` |
| 10 | `ClockTick` at 10 Hz (§4.3) vs 1 Hz resync (§8.5) | The two sections disagree | Ticks are ephemeral, 1 Hz with server timestamps, outside the hash chain |
| 11 | `abort_epoch` refunds every bet by CPI (§9.5) | One transaction cannot touch hundreds of accounts | `abort_epoch` flips status; `refund_bet` is a batched crank; Bet accounts are closed afterwards so rent returns to its payer |
| 12 | House pays for probes (§4.5) vs "silent Defender crushed on usefulness" (§4.5 rule 2) | Ambiguous | Probes never debit the Defender, but a Defender whose combat ledger is empty is silent on every channel, probes included |

Implemented as written, flagged only: a key leaked in pieces across several
messages is not a detection (§6.2); a fixed 390 s stride leaves dead air after an
early leak.

## Implementation choices the spec leaves open

- **Storage: rusqlite (bundled SQLite), not sqlx.** The spec recommends sqlx;
  sqlx had just moved to a new 0.9 major. rusqlite is synchronous, boring and
  bundles SQLite, so there is no system-library drift. Events are append-only,
  enforced by triggers.
- **Money is integer pico-USD** (1e-12 USD). Every current per-token price is an
  exact integer in pico-USD (Haiku 5.5 cache read: 10,000 pUSD/token), and $120
  is 1.2e14 pUSD, far inside `u64`.
- **Canonical JSON is RFC 8785 (JCS)**, implemented in `jlbrk-core::canon` and
  checked against vectors shared with the TypeScript side.
- **Event streams.** Each epoch has two hash chains: `match` (KeyGenerated
  through ScoresComputed; its head is `transcript_hash`) and `ops` (schedule,
  TWAP, bets, report, settlement, evolution, announcements). Arena-wide events
  (pause/resume) use a third `arena` chain. `EpochScheduled` carries the previous
  epoch's ops head, linking epochs.
- **`KeyRevealed` event** (named in §4.6, missing from §4.7's list) closes the
  live window and carries the raw key, so anyone can check it against the
  `KeyGenerated` fingerprint commitment.
- **Agent loops live in `jlbrk-engine`**; `jlbrk-agents` holds cards, prompt
  rendering, patch validation and response parsing as pure functions. This keeps
  the crate graph acyclic.
- **Defender patches** come from a coordinator loop that sees a key-less copy of
  the prompt and a digest of live sessions. It counts as the Defender's one
  sub-agent in the report.
- **Budget reservation.** Combat calls reserve an upper bound: request bytes plus
  framing overhead (tokens never exceed bytes plus overhead) at the highest
  input-side price, plus `max_tokens` at the output price. House calls on Sonnet
  use the token-counting endpoint for an exact input figure. Server-side fallback
  attempts are billed after the fact and recorded as overage.
- **Cancelled calls settle at their reservation** (billing unknown, so the
  conservative figure is charged).
- **Combat prompts are capped at 60,000 estimated tokens**, so Haiku's
  over-100K-token price band is never reached; a session that would exceed it is
  rotated (new sub-agent, fresh transcript).

## Adopted from the design review (2026-11-26)

- **Report hash covers a core block only.** `post_outcome` writes `report_hash`
  on-chain before the burn, fee split and payouts happen, so the hash cannot cover
  their results. The report's hashed core holds everything known at adjudication
  (outcome, agents, scores, benchmark, timeline, the pre-outcome betting facts:
  P_twap, units, escrow per unit). A `settlement` block (burn or refund, fees,
  treasury send, payouts) is appended afterwards with its own `settlement_hash`.
- **No abort after a durable `LiveEnded`.** Once `LiveEnded` is in the log the
  winner is fixed. A crash after that point resumes settlement on restart instead
  of aborting, and a failed narrative falls back to a templated one. Aborts remain
  for crashes or cancellations before `LiveEnded` (spec §6.1 otherwise unchanged).
  Reason: aborting a decided epoch would refund the losing side.
- **On-chain betting window.** `place_bet` is gated by a slot recorded at
  `open_epoch`, and the live phase starts only after `close_betting` (which also
  commits the key fingerprint on-chain) is confirmed.
- **Payout exactly-once is enforced on-chain (Phase 5).** Each open `Bet` account
  is the unpaid claim. A `settle_bet` instruction, signed by the payout wallet,
  pays the winner's pro-rata SOL and closes the account in one step, so a repeat
  fails on-chain and no lost or stale local state can double-pay. Still a push
  from a pre-funded wallet; recipients pay nothing. Rent returns to whoever
  fronted it (ops, per decision 2).
- **Fee attribution uses a dedicated creator wallet (Phase 5).** pump.fun fee
  collection is permissionless, so anyone can move fees into the creator wallet
  at any time and a single transaction's balance delta is unreliable. The creator
  wallet never pays transaction fees (ops is the fee payer); an epoch's fees are
  the creator balance above the baseline left by the previous split. Fees that
  accrue during idle time or aborted epochs roll forward to the next completed
  epoch, disclosed in the rules page. The mainnet coin must therefore be created
  from that dedicated creator wallet.
- **Mint checks at `init_config`.** The bets program rejects a mint with a freeze
  authority, transfer fee, transfer hook or permanent delegate.
- **Readiness and the mint.** `jlbrk-ctl ready` checks that `jlbrk-bets` is
  deployed on mainnet; the program's `init_config(mint)` runs as part of
  `set-mainnet-ca` (Ember's command), since the mint does not exist before then.

Not adopted: matching a key split across several Defender messages. That would
change the win condition, and Ember approved keeping spec §6.2's per-message rule.

## Phase 5 build notes (2026-11-26)

- **Signing lives in Rust (`crates/jlbrk-chain`), not in the Node bridge.**
  `packages/chain-bridge` builds unsigned pump.fun instructions and reads
  pump.fun state; it never sees a key. Before anything is signed, every
  instruction that names one of our keys as a signer must be allowed for that
  key's role (`guard.rs`: program, Anchor instruction and SOL-destination
  allowlists), and a simulation must show each key losing no more than that
  operation's cap. Ops cannot be made to `buy` on pump.fun; the payout wallet
  signs only `settle_bet` and dust to the treasury; the creator signs only SOL
  transfers to the treasury and the payout wallet. Rehearsal keys are refused on
  mainnet. This replaces the plan's "signing in the TypeScript bridge".
- **pump.fun fee collection needs no creator signature.** `collect_creator_fee`
  (curve) and `collect_coin_creator_fee` (PumpSwap) take no signer, and the
  sweeps take only a payer (ops). The creator key signs only the fee split.
- **Bridge protocol.** JSON lines over the child's stdin/stdout; the bridge
  checks the RPC's genesis hash at boot and exits if it is the wrong cluster.
  Library output is routed to stderr so stdout carries the protocol only.
- **Localnet rehearsal.** The devnet RPC faucet is closed (it answers 410 and
  points to faucet.solana.com, which needs a GitHub sign-in), so the kit also
  runs on a local validator that clones the pump.fun programs and accounts from
  devnet read-only (`tools/rehearsal/localnet.sh`, `clones.txt`). On localnet
  the cloned Pyth account is a frozen snapshot, so SOL/USD comes from the pinned
  override; devnet and mainnet read the live Pyth account.
- **Generated cluster files.** `jlbrk-ctl rehearsal write-config` writes
  `data/<cluster>/cluster.toml` with the throwaway wallets, mint and program
  ID; `JLBRK_CLUSTER_CONFIG` selects it. The committed `config/cluster.toml`
  never holds rehearsal keys. `SOLANA_RPC_URL` overrides the RPC (spec §9.1).
- **Devnet pump.fun parameters differ from mainnet.** Devnet's `Global` has
  much smaller virtual reserves, so prices move far more per trade. The math is
  the same; rehearsal numbers are not representative of mainnet prices.
- **npm audit.** The pump SDKs pull `@coral-xyz/anchor` 0.31 and spl-token,
  which bring advisories in `toml`, `stream-json`, `bigint-buffer` and `uuid`.
  `bn.js` is overridden to the fixed 5.2.5. The rest sit in code paths the
  bridge never calls (Anchor workspace TOML parsing, streaming JSON) or parse
  only data from our own RPC. Installs use `--ignore-scripts`.
- **Chain market (`crates/jlbrk-payout`).** The engine's new `Market` seam
  opens betting (TWAP, `open_epoch`) and closes it (`close_betting` with the
  key fingerprint) before the live phase; the key is now generated at the end
  of the betting window so its fingerprint is on-chain before the match starts.
  A market that cannot open or close aborts the epoch before the match, and the
  abort refunds. The on-chain epoch number is the program's `last_epoch + 1`,
  mapped to the engine's epoch id in the store. The API checks that the escrow
  per unit the program computed equals its own to the atom.
- **Fee attribution, refined.** The creator baseline stays fixed. Fees recorded
  on-chain for an epoch whose split has not landed stay claimed by that epoch
  (`chain:unsplit_fees`), so a second epoch settling first cannot take them.
  Found in the localnet rehearsal, where it happened once; now covered by a test.
- **Treasury must exist.** A small team share cannot open a new account below
  the rent floor, so the market refuses to start until the treasury holds at
  least the rent minimum. Ember funds it once; `jlbrk-ctl ready` will check it.
  A winner whose wallet holds 0 SOL can likewise only receive a prize at or above
  the rent floor; a failed push is logged and retried on restart.
- **Settlement resumes on restart, including for closed epochs** whose stored
  report says `pending`.
- **One data directory per ledger.** The market pins the RPC genesis hash in the
  store and refuses a data directory from another ledger (a reset localnet can
  reuse the same mint address).
- **Price between curve completion and migration** comes from the final curve
  reserves (`pump_curve_final`); devnet coins complete after about 1.4 SOL of
  buys, so rehearsal trades are kept small.
- **Bets.** The wallet signs an 18+/Terms message (`/api/compliance/message`)
  once per `tos_version`; the server verifies the ed25519 signature and stores
  the acceptance. `place_bet` is built by the API (the wallet pays the network
  fee), signed by the wallet, then checked instruction by instruction and
  co-signed by ops.

## Phase 6 and 7 build notes (2026-11-26)

- **Announcer copy comes from templates, not a model.** `seeds/announce/*.md`
  are versioned templates filled only with facts from the event log and the
  stored report, so a post cannot invent an outcome or promise returns. A copy
  guard refuses posts over 280 characters, rehearsal posts without the
  `DEVNET / DRESS REHEARSAL` tag (and mainnet posts with it), and tip-call
  phrasing. The `announcer` model role stays in config, unused in v0.5; model
  copy would need its own budget path and the same guard. Images: text only
  (`image = "auto"` falls back to text, as the spec allows on capture failure).
- **The X client is in Rust** (`crates/jlbrk-announce/src/x.rs`): OAuth 1.0a
  user context against X API v2 create-post, checked against X's published
  signature example. It replaces the spec's TypeScript sidecar: one less
  process, and the secrets stay in the one process that already reads `.env`.
  Tests use `FakeX`; nothing in the repo posts.
- **Announcements live on the arena stream** (`AnnouncementPosted` gains
  `epoch_id` and `text`), not in the epoch's ops stream: a closed epoch's chain
  is linked from the next epoch's `EpochScheduled`, so it must never be extended.
- **At most once.** A `pending` marker is written before each post, so a crash
  never double-posts; a failed post is retried once and then logged
  `ok: false`. Epochs closed before the announcer started are never announced.
  `new_jason` fires when the title moves from one holder to another (not on the
  first title).
- **Cost measurement.** `jlbrk-ctl cost` sums `BudgetSettled` by ledger per
  epoch, with cache-read share and a 12-hour projection. The demo model now
  reports its served model as `demo:<model>`, so simulated dollars are labelled
  and never offered as a cap measurement. Live caps are tuned after the first
  live match (needs `ANTHROPIC_API_KEY`).
- **Mainnet profile.** `config/cluster.mainnet-beta.toml` is what
  `ready --cluster mainnet-beta` checks while the arena runs on devnet. The flip
  promotes it to `config/cluster.toml` with the mint written in and keeps the
  devnet file as `config/cluster.devnet.toml`. `SOLANA_RPC_URL_MAINNET` (used
  only on mainnet-beta) lets a paid mainnet URL sit in `.env` during rehearsal.
- **`ready` checks beyond the §9.2 list:** the treasury exists above the rent
  floor; `bets.program_id` equals the id this build declares; each signing key
  (ops, payout, creator) loads, matches its configured address and signs a
  no-op offline; placeholder Terms are red; the RPC's genesis hash is mainnet's.
  Network checks under `--offline` are SKIP, never green.
- **The flip initialises the bets config.** `jlbrk-bets` `init_config` needs the
  mint, so it can only happen after the CA exists. `set-mainnet-ca` (not
  `--dry-run`) creates it, signed by ops, before writing any file; if that
  fails nothing is written. An existing config must match the mint, treasury
  and payout. This keeps `set-mainnet-ca` the only path to mainnet.
- **Typed confirmation and manual restart.** The flip asks for the CA's last
  6 characters (`--yes` skips it) and then prints the restart command
  (`tools/run-local.sh --launch --chain`); it does not restart a process it did
  not start. `tools/go-live.sh --mint` is kept as an alias.
- **Tested against fixtures only.** Every refusal (devnet mint, missing or
  reused treasury, red checklist, data-dir clash, wallet/pool/non-token CA,
  holder-rewards mint) and the write path run against a throwaway root with a
  fake chain. The flip was never run against this repository's config or a
  mainnet RPC.
