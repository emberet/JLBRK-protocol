# Devnet rehearsal, 2026-11-26

Throwaway wallets only (`tools/rehearsal/keys/`, gitignored). Offline demo model
(`--demo --fast`: 15 s betting, 90 s live); real chain. Nothing here has value.

| What | Address |
|---|---|
| `jlbrk-bets` program (devnet, upgrade authority = rehearsal ops) | `8iSt9P9yy5LNHe4RozcX8NY6e9f9Ynv9KXTTzr4vNavB` |
| Bets config (PDA of ops) | `JDj6o2fR1fJcd5FzCunKfNmk8sfYd3yVSbLGuYon67ui` |
| Rehearsal $JLBRK (pump.fun `create_v2`, devnet) | `5sBeT1PFqNzbTL1xcZMV6W7T2WXqFJKun99umaAJ99W6` |
| Ops / creator / payout / treasury | `CS5M7hYD…ULSUh` / `3JqWk8ns…YEYSM` / `J5PYtDF6…vqvDm` / `4ZZjxcWv…o48Fyc` |

SOL/USD came from the live Pyth feed account on devnet ($70.59–$70.91).

## Results

Seven epochs; `jlbrk-ctl verify-log` reports every one OK (hash chains, key
commitment, detector re-run, outcome). Five completed (four Attacker wins, one
Defender win), two aborted. No Bet account is left open on-chain.

**Completed epoch with bets** (`epo_01M8BB0CD9XWXE9HX3BGY8CC3H`, on-chain epoch 3,
Attacker win, 1 unit each side, 25,682,376,387,452 atomic per unit):

| Step | Effect | Transaction |
|---|---|---|
| `open_epoch` (TWAP of 12 samples) | betting open | `2C362ptn…pdkwFLLY` |
| 2 × `place_bet` (wallet-signed, ops co-signed) | 2 units escrowed | — |
| `close_betting` (key fingerprint) | live may start | `3ZZUy7bw…dWWkhbG` |
| `post_outcome` | supply −51,364,752,774,904 (both units burned) | `2TwMPYmX…Q7vJ6EFB` |
| sweep + collect creator fees | 355,039 lamports, creator signed nothing | `mRDJ16o9…sg4zvU4` |
| split | treasury +177,519; payout wallet +177,520 | `fAFfVPo2…bhpfXA` |
| `settle_bet` × 2 | winner +177,520; loser 0; both Bets closed | `daqTdYyn…Nt12pj` |

The creator wallet ended at its baseline; the payout wallet lost only fees.

**Crash mid-match** (`epo_01M8BCMF1VAGGGMZ4779JFR4S5`, on-chain epoch 7): two bets
escrowed, server killed during the live phase, restarted. Recovery aborted the
epoch on-chain and refunded both bets to the atom; supply unchanged
(`2F3qN9ZM…n9UmWj`).

## Found on devnet and fixed

- The public devnet RPC rate-limits (HTTP 429): the RPC client now retries with
  backoff, and the confirm loop polls less often.
- Opening an epoch can take many seconds there, while the on-chain slot window
  starts when `open_epoch` executes. The slot gate is a backstop only
  (`close_betting`, confirmed before the live phase, is the cutoff), so it now
  allows the engine's window plus 90 s, capped at 600 slots.
- `verify-log` reported aborted epochs as failures; it now reports them as
  aborted.

With the 15-second fast-mode window, bets that took longer than the window on
the rate-limited RPC were refused (`NotBetting` after `close_betting`). That is
the intended cutoff; the production window is 45 s.
