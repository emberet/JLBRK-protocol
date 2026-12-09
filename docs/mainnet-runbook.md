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
`operator_public` (your own wallet; the operator panel is not built yet). Put the paid RPC URL in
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
- Ops: fees, Bet rent (returned when each bet settles) and **match rent**:
  each match locks about 0.0039 SOL in its Epoch account, which `jlbrk-bets`
  does not close yet, so a match every 6.5 minutes costs about 0.85 SOL a day,
  bets or not. `ready` warns below a day's worth and prints the hours left.
- Creator: at least 0.00089 SOL (`jlbrk-api --chain` refuses to start below
  the rent floor; `ready` checks it). After go-live send it nothing else: any
  SOL that lands in the creator wallet is split as creator fees.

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
funding wallet's fee reserve), the creator wallet's rent floor, that
`JLBRK_CLUSTER` / `JLBRK_CLUSTER_CONFIG` are not set (either would keep the
arena off `config/cluster.toml`), that the RPC the arena will use is not the
public endpoint, that `web/dist` carries the current Terms, and (as warnings)
roster models that will not play and why, betting switched off, an empty buy
link, low ops SOL and the character pool for agent faces. `--offline` skips
the network checks and is never green.

## 5b. Before the flip: things `ready` cannot check

- **Agent faces on the serving machine.** Run `python3 -I tools/fetch-avatars.py`
  where `jlbrk-api` will run (about 0.6 GB into `assets/avatars/`). `ready`
  warns if the pool is missing or incomplete; without it agents share nine
  faces.
- **A real wallet bet, by you, on devnet.** The bet flow is tested end to end
  through the API with throwaway keys (`jlbrk-ctl rehearsal bet`, last run
  2026-12-06) and in the browser with a dev-only mock wallet, but not yet from
  a real wallet. Follow the checklist in "Wallets: what they warn about" below.
- **Wallet warnings.** Read the table below and do the parts marked yours.
- **Live-model balance (the hand-off).** Under the original game the Defender
  won all 12 live matches; the hand-off (docs/decisions.md, 2026-12-06)
  replaced it. Before opening real bets, run the live lab in stages, each with
  its own cap: `jlbrk-ctl lab --level 12 --matches 3 --live-secs 120 --usd-cap 2`
  (do the interrogators play?), then a sweep of five levels, then full-length
  matches at two levels. Go live only if the two ends of the dial bracket 50%,
  no contest stays under 10%, and the informant hands off in most matches.
  A match's worst-case cap is $2.54 for Opus against Haiku ($2.74 without a
  model profile); measured matches cost about $0.55–1.30. The session cap
  (`[budget.launch] session_usd_cap`, $120) is a running total for the data
  directory, not per 12 hours: when it is reached the arena pauses (the site
  says so) until `jlbrk-ctl budget set-session <usd>` raises it.
  `[betting] enabled = false` lets mainnet open display-only first.
- **The public address.** `jlbrk.com` reaches whatever listens on this
  machine's port 8787 (the Cloudflare tunnel). On this Mac that is the launchd
  agent `com.jlbrk.api`, which runs the demo with `JLBRK_CLUSTER_CONFIG` set:
  step 8 replaces it, because that variable would keep serving devnet after
  the flip.
- **Pre-launch creator fees.** The first settled match pays out every creator
  fee earned since the coin was created. To keep the pre-launch fees for the
  team, claim them on pump.fun before step 8.

## 5c. Wallets: what they warn about, and the real-wallet pass

Visitors connect from the top bar (any Wallet Standard wallet: Phantom,
Solflare, Backpack, MetaMask's Solana, Ledger through a wallet app; Mobile
Wallet Adapter on Android Chrome; "Open in Phantom / Solflare / Backpack" on
other phones). Connecting shares the address only; the Terms message and each
$1 entry are separate clicks and separate wallet approvals; nothing is asked
while `betting_enabled` is false (docs/decisions.md, 2026-12-07).

| Warning a visitor may see | Cause | What the build does | Yours |
|---|---|---|---|
| Phantom: "This dApp could be malicious" | The transaction fails in simulation, or another key signed before the wallet | The wallet signs first; ops co-signs after. `build_bet` checks the entry first (already entered, no token account, too few tokens, too little SOL, betting closed) and simulates unsigned, so a bet that would fail is refused with a sentence before the wallet sees it | Nothing, unless it appears anyway: then note the wallet, the page and the time and check the server log |
| Phantom: "This domain is new or has not been reviewed yet" | jlbrk.com is new to Phantom's blocklist service | Nothing to do in code | If it still shows a week after launch, file Phantom's review form: https://docs.google.com/forms/d/1JgIxdmolgh_80xMfQKBKx9-QPC7LRdN6LHpFFW8BlKM/viewform |
| "Unknown program" / unverified program in the transaction view | `jlbrk-bets` has no verified build or published IDL | Nothing to do in code | Publish a verified build and the IDL for the bets program on mainnet |
| Wallet adds its own fee or "Lighthouse" checks | Phantom (and reportedly Solflare) append Lighthouse asserts and priority fees | The server sets the fee itself (`[bets] priority_fee_micro_lamports`) so wallets leave it; it co-signs only `place_bet` plus Compute Budget settings (fee at most 0.001 SOL) plus at most four read-only Lighthouse asserts, with the same writable accounts (`jlbrk-chain::wallet_bet`). Anything else is refused and nothing moves. Every changed shape is logged (`wallet modified the bet transaction`) | Choose `[bets] lighthouse_on_cosigner` (below) |
| "Signing a message" for the Terms | The Terms acceptance is a signed text message, not a transaction | The text says what it is; no fee, no transaction. A wallet that signs a different message is refused with a hint | Ledger and other hardware accounts often cannot sign messages: they can connect but not enter (known gap) |
| Wallet on the wrong network | The wallet is on mainnet while the site is on devnet (or the reverse) | The site says "Switch your wallet to devnet" and does not ask for a signature | Nothing |

**`lighthouse_on_cosigner`.** A Lighthouse assert that names the ops account
inherits ops' signature. "auto" (default) allows that only while Lighthouse's
upgrade authority is none on the cluster (checked at start-up and logged);
"never" refuses such bets; "always" allows them. Before go-live, check
Lighthouse's program on mainnet (`L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95`)
and pick one. Wallets normally assert on the bettor's own accounts, which is
always allowed.

**The real-wallet pass (devnet, yours, before real money).**
1. Start the devnet rehearsal server with `[betting] enabled = true` and open
   it in a desktop browser with Phantom set to devnet, holding a little devnet
   SOL and the devnet token.
2. Top bar: Connect wallet. Phantom shows only a connection request. Reload:
   the address comes back without a popup.
3. Wager slip: Sign Terms acceptance. Phantom shows the text message; no fee.
4. When the 45-second window opens: Enter $1 on one side. Phantom's preview
   should show the token leaving and no warning banner. Approve. The entry
   appears on the slip and in the log (`BetEscrowed`).
5. Check the API log for `wallet modified the bet transaction` and note the
   shape (which programs Phantom added).
6. Repeat 2-4 with Solflare and Backpack, and once on a phone through "Open in
   Phantom". On Android Chrome, try "Mobile Wallet Adapter".
7. Disconnect from the top bar; reload: stays disconnected.

## 5d. The self-funded launch (watch-only first)

Chosen 2026-12-09: the coin goes live before any wallet is funded or the bets
program is deployed. jlbrk.com runs real matches on mainnet with betting off
while creator fees build up in the creator wallet; once they cover the launch
cost (2.95 SOL: about 2.45 for the program deposit and deploy, 0.35 ops, 0.1
payout, 0.01 treasury, the rest left in the creator wallet) they pay for it,
and betting opens.

1. Fund only the creator wallet (about 0.05 SOL) and create the coin from it
   (step 6).
2. `tools/set-mainnet-ca.sh --display-only --dry-run <CA>`, then without
   `--dry-run`. The checklist needs what the matches and the site need; keys,
   balances, the bets program and the price oracle only warn ("needed before
   betting"). Nothing is signed or sent.
3. `tools/mac/install-service.sh mainnet-watch` (runs `--launch`, no `--chain`).
   The site shows mainnet, the contract address, and says betting is not open.
4. `jlbrk-ctl fees` (read-only, no keys) shows the creator wallet plus unclaimed
   creator fees against the 2.95 SOL target.
5. When it is reached: claim the creator fees on pump.fun (so they land in the
   creator wallet), send the launch funding from the creator wallet, deploy the
   bets program (step 3), set `[bets].program_id`.
6. `jlbrk-ctl open-betting --dry-run`, then `jlbrk-ctl open-betting`: the full
   checklist on the active mainnet config, the coin checked again, a warning
   if creator fees are still unclaimed, then the bets config on chain (ops
   signs, about 0.003 SOL).
7. `tools/mac/install-service.sh mainnet`. The creator wallet's balance at this
   first `--chain` start becomes the fee baseline: from now on never move SOL
   out of the creator wallet (later fees would silently refill the gap instead
   of paying winners) and never send SOL into it (it would be split as fees).

Creator fees earned before betting first opens are kept by the team for these
costs (Terms, version 2026-12-09-2). Fees earned between the claim in step 5
and the restart in step 7 go to the first betting match's prize: keep that
gap short.

After the coin graduates, pump.fun pays creator fees as wrapped SOL; each
settlement unwraps them into the creator wallet and hands ops back the token
account's rent, so the creator wallet grows by exactly the fees.

## 6. Create the coin on pump.fun

From the **creator** wallet, on the pump.fun UI or the SDK: name Jailbreak,
symbol JLBRK, SOL-quoted, **not** holder-rewards, **not** mayhem or cashback,
no fee-sharing config. Use a creator wallet that has made no other coin
(fee collection sweeps the creator's whole vault). Do this last, once `ready`
is green: the bets config is tied to one mint per ops key, so a wrong coin is
expensive. The app never mints a mainnet coin by itself.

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

It also sets an empty `token.buy_url` to `https://pump.fun/coin/<CA>`, which
the site shows next to the contract address. If step 1 fails, nothing is
written and the arena stays on devnet.

Never commit the switched `config/cluster.toml`: CI and the tests expect the
devnet file there (the tests read the kept `config/cluster.devnet.toml` on
this machine). Hide it from `git commit -a` with
`git update-index --skip-worktree config/cluster.toml`.

## 8. Restart live

```bash
npm run build && cargo build --release -p jlbrk-api -p jlbrk-ctl
tools/mac/install-service.sh mainnet
```

This stops the demo agent (saved as `~/Library/LaunchAgents/com.jlbrk.api.plist.demo`)
and starts `jlbrk-api --launch --chain` under launchd, which restarts it after
a crash. On another machine: `tools/run-local.sh --launch --chain`.

On mainnet-beta the server refuses `--demo`, `--fast` and any run without
`--launch` (so a small rehearsal cap is never stored in `data/mainnet`).
`--launch` uses the session cap from `config/budget.toml`. To open
display-only first, set `[betting] enabled = false` in `config/arena.toml`
(and drop `--chain`), then enable escrows later. That is a config change, not
a second go-live.

Check, in `~/Library/Logs/jlbrk/api.log`: "on-chain betting enabled
(mainnet-beta)", "creator fee baseline recorded", "serving ... (cluster
mainnet-beta)", and no "demo mode" or "capped at". Then `/api/health` and
`/api/config/public` say mainnet-beta, no rehearsal banner, betting on and the
mint; jlbrk.com shows the contract address; betting opens within about two
minutes (the price sampler needs 12 samples); and the first report shows
cluster mainnet-beta with settlement signatures (`jlbrk-ctl verify-log`).

**Stopping and restarting.** SIGTERM or Ctrl-C finishes the match in
progress and its settlement, then exits (up to about 11 minutes; a second
signal stops at once, and that match is recovered as aborted and refunded on
the next start). `launchctl kickstart -k` kills after launchd's timeout, so
use `tools/mac/install-service.sh mainnet` again, or
`launchctl kill SIGTERM gui/$(id -u)/com.jlbrk.api` and let launchd restart it.

**Rollback to devnet.** Stop the server, `cp config/cluster.devnet.toml
config/cluster.toml`, then `tools/mac/install-service.sh demo`. Keep
`data/mainnet/`.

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
