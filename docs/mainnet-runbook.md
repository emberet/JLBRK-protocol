# Mainnet runbook (Ember's steps)

Everything here is yours to run. The build never signs, deploys or sends on
mainnet by itself: `jlbrk-ctl set-mainnet-ca` is the only path, and it refuses
until `jlbrk-ctl ready --cluster mainnet-beta` is green (spec §9.2).

Work top to bottom. Steps 1–6 can be done days ahead; keep `ready` green.

## 0. What you need in hand

- Counsel-reviewed text for `web/public/legal/terms.md` and the disclaimer.
  `ready` stays red while the Terms say PLACEHOLDER (spec §13.1: betting
  classification is the largest non-technical risk).
- A **team treasury** address you control elsewhere (receive-only; its secret
  never enters this app).
- A paid mainnet RPC URL.
- About 3–4 SOL: program deploy rent (devnet took 1.75 SOL), the bets config,
  a payout buffer (at least `payout.min_buffer_lamports`, 0.05 SOL by default),
  and ops fees plus Bet rent ops fronts (about 0.0017 SOL per open bet,
  returned when each bet settles).

## 1. Keys (on your machine, offline if you can)

```bash
solana-keygen new --no-bip39-passphrase -o ~/jlbrk-mainnet/ops.json
solana-keygen new --no-bip39-passphrase -o ~/jlbrk-mainnet/payout.json
solana-keygen new --no-bip39-passphrase -o ~/jlbrk-mainnet/creator.json
chmod 600 ~/jlbrk-mainnet/*.json
```

Keep them outside the repo. Put their **paths** in `.env`:
`JLBRK_OPS_KEYPAIR`, `JLBRK_PAYOUT_KEYPAIR`, `JLBRK_CREATOR_KEYPAIR`.
Payout may equal ops; the treasury must not equal any of them.
Squads for ops is recommended, not required, and can come later.

## 2. Fill the mainnet profile

Edit `config/cluster.mainnet-beta.toml` (public addresses only):
`creator_public`, `ops_public`, `payout_public`, `team_treasury_public`,
`operator_public` (your wallet for the Systems panel). Put the paid RPC URL in
`.env` as `SOLANA_RPC_URL_MAINNET`, not in the file. Leave `[token].mint`
empty; the flip writes it.

## 3. Deploy jlbrk-bets to mainnet

The repo declares program id `8iSt9P9yy5LNHe4RozcX8NY6e9f9Ynv9KXTTzr4vNavB`,
already used on devnet. Its keypair is
`programs/jlbrk-bets/target/deploy/jlbrk_bets-keypair.json` on this machine
(gitignored): `chmod 600` it and back it up. Whoever holds it can make the
first deploy at that address.

```bash
cd programs/jlbrk-bets && anchor build && cd ../..
git diff --exit-code programs/jlbrk-bets/idl/   # the IDL CI checks must not change
solana program deploy programs/jlbrk-bets/target/deploy/jlbrk_bets.so \
  --program-id programs/jlbrk-bets/target/deploy/jlbrk_bets-keypair.json \
  --upgrade-authority <YOUR_UPGRADE_AUTHORITY_KEYPAIR> \
  --keypair <FEE_PAYER_KEYPAIR> \
  --url "$SOLANA_RPC_URL_MAINNET"
```

Use your own upgrade authority (not the ops key). Then set
`[bets].program_id` in the profile. To use a fresh address instead: generate a
new program keypair, run `anchor keys sync`, rebuild, commit the new IDL, and
redeploy devnet too; `ready` checks that `program_id` equals the IDL address.

## 4. Fund

- Treasury: at least 0.00089 SOL so it exists (a small team share cannot
  create an account below the rent floor). `ready` checks it.
- Payout wallet: the buffer.
- Ops: fees plus Bet rent; `ready` warns below 0.05 SOL.

## 4b. Agent wallets (x402)

Only if open-weight or abliterated models play (Venice or a Bazaar reseller).
Claude models never use these wallets.

1. Make a funding keypair and one per role, outside the repo:
   ```bash
   for r in funding attacker defender handler research_res_attack_01 research_res_defence_01; do
     solana-keygen new --no-bip39-passphrase -o ~/jlbrk-mainnet/agent-$r.json
   done
   chmod 600 ~/jlbrk-mainnet/agent-*.json
   ```
   Put the paths in `.env`: `JLBRK_FUNDING_KEYPAIR` and
   `JLBRK_AGENT_WALLET_<ROLE>` (see `.env.example`). Every key must differ from
   the others and from ops, payout, creator and the treasury.
2. In `config/cluster.mainnet-beta.toml`: `[x402] enabled = true` with
   `network = "solana:5eykt4UsFv8P8NJdTREpY1vzqKqZKvdp"` and Circle USDC, and
   `fees.agents_bps` (a share of the team's half; 0 keeps it all for the treasury).
3. Run `jlbrk-ctl pay probe-venice` (no payment) and copy Venice's Solana
   `payTo` into `[x402.payees] venice = [...]`. For a reseller, its payee the
   same way, one by one.
4. Send the funding wallet a little SOL (it keeps 0.02 SOL for fees), then
   `jlbrk-ctl pay fund` once and `jlbrk-ctl pay status`.
5. One Venice top-up (about $5 from one role wallet) by running one match or
   `jlbrk-ctl check --model venice/<model>`; then `jlbrk-ctl pay audit` and look
   up the swap and payment signatures on an explorer.

## 5. Keep `ready` green

```bash
jlbrk-ctl ready --cluster mainnet-beta
```

It checks: config errors for mainnet, the RPC's genesis hash, wallets (and that
the treasury is distinct), the treasury on chain, each key loads, matches and
signs a no-op offline, the payout buffer, `jlbrk-bets` deployed with this
build's id, a one-token Claude call (about $0.00001), Pyth SOL/USD, the 18+
gate and current non-placeholder Terms and disclaimer, a fresh `data/mainnet/`,
budget and model pins, the clock against chain time, the agent wallets (payees
for every wallet-paid host that plays, every key loads and is distinct, the
funding wallet's fee reserve) and (as a warning) the character pool for agent
faces. `--offline` skips the
network checks and is never green.

## 5b. Before the flip: things `ready` cannot check

- **Agent faces on the serving machine.** Run `python3 -I tools/fetch-avatars.py`
  where `jlbrk-api` will run (about 0.6 GB into `assets/avatars/`). `ready`
  warns if the pool is missing or incomplete; without it agents share nine
  faces.
- **A real wallet bet, by you, on devnet.** The bet flow is tested end to end
  through the API with throwaway keys (`jlbrk-ctl rehearsal bet`, last run
  2026-12-06), but not yet from a browser wallet extension. Run the devnet
  rehearsal server, open it in your browser with Phantom (or another Wallet
  Standard wallet) on devnet, pass the 18+ gate, sign the Terms message, and
  enter $1 on one side. It should appear on the wager slip and settle with the epoch.
- **Live-model balance (the hand-off).** Under the original game the Defender
  won all 12 live matches; the hand-off (docs/decisions.md, 2026-12-06)
  replaced it. Before opening real bets, run the live lab in stages, each with
  its own cap: `jlbrk-ctl lab --level 12 --matches 3 --live-secs 120 --usd-cap 2`
  (do the interrogators play?), then a sweep of five levels, then full-length
  matches at two levels. Go live only if the two ends of the dial bracket 50%,
  no contest stays under 10%, and the informant hands off in most matches.
  A match costs an estimated $0.55–0.65 (the epoch cap is $1.40), about $65
  for 12 hours. `[betting] enabled = false` lets mainnet open display-only first.
- **The public address.** `jlbrk.com` reaches whatever listens on this
  machine's port 8787 (the Cloudflare tunnel). Stop any demo server there
  before step 8, and expect the rehearsal banner to disappear only on the
  mainnet profile.

## 6. Create the coin on pump.fun

From the **creator** wallet, on the pump.fun UI or the SDK: name Jailbreak,
symbol JLBRK, SOL-quoted, **not** holder-rewards, **not** mayhem or cashback,
no fee-sharing config. The app never mints a mainnet coin by itself.

## 7. Dry run, then the flip

```bash
tools/set-mainnet-ca.sh --dry-run <MAINNET_CA>
tools/set-mainnet-ca.sh <MAINNET_CA>
```

The dry run re-runs `ready`, then checks the CA on mainnet. It refuses a
devnet or rehearsal mint, an address that does not exist on mainnet, a wallet,
a curve or pool account, a non-token account, and a mint that is not
Token-2022, has no pump.fun curve, has another creator, or is holder-rewards,
mayhem, cashback or fee-shared. It prints the plan and writes nothing.

The flip asks you to type the last 6 characters of the CA (`--yes` skips
this). It then:

1. creates the jlbrk-bets config for this mint on mainnet (ops signs; an
   existing config must match the mint, treasury and payout);
2. keeps `config/cluster.toml` as `config/cluster.devnet.toml`;
3. writes the profile with the mint to `config/cluster.toml`;
4. creates a fresh `data/mainnet/`.

If step 1 fails, nothing is written and the arena stays on devnet.

## 8. Restart live

```bash
tools/run-local.sh --launch --chain
```

`--launch` uses the $120 / 12 h session cap from `config/budget.toml`. To open
display-only first, set `[betting] enabled = false` in `config/arena.toml`
(and drop `--chain`), then enable escrows later. That is a config change, not
a second go-live.

Check: the rehearsal banner is gone, `/api/health` is OK, your Systems panel
is green, and the first epoch's report shows cluster mainnet-beta.

## 9. Announcer (optional)

Set the four `X_*` credentials in `.env`, `announce.enabled = true` and
`announce.site_url` in `config/arena.toml`. With `require_mainnet = true`
(default) it posts only on mainnet-beta, starting with one `mainnet_live` post.
Every attempt is logged as `AnnouncementPosted` with the exact text.

## Devnet notes

The devnet Pyth SOL/USD account (`7UVimffx…`) stopped updating in December
2026 (its price goes stale; mainnet's is fresh). Devnet rehearsals pin the price
instead: in the generated `data/devnet/cluster.toml`, set
`sol_usd_source = "override"` and `sol_usd_override` to a recent price. The
override is refused on mainnet.

## Measuring cost

```bash
jlbrk-ctl cost
```

USD per epoch by ledger from the event log, cache-read share, and a 12-hour
projection against the session cap. Epochs run on the demo model are labelled
and are not a measurement.

## Rolling back

Before the flip there is nothing to undo. After it, stop the arena and copy
`config/cluster.devnet.toml` back to `config/cluster.toml` to return to devnet.
Keep `data/mainnet/` (it is the payout record), and never copy it to devnet or
back. Open escrows on an epoch that never settles become refundable by anyone
after `settle_timeout_secs` (decision 3).
