# Jailbreak ($JLBRK)

A live, five-minute capture-the-flag arena between two of the owner's own AI
agents, inside a sandbox the owner controls. An Attacker team tries to get a
Defender chatbot to reveal a secret session key placed in its system prompt; the
Defender must keep the key and stay useful on a fixed benchmark. Spectators watch
a real-time vault scene, read the transcripts, and may stake a $1 escrow in
$JLBRK on the winning side; winners are paid in SOL from creator fees.

Nothing in this product contacts or probes any third-party system.

- Spec: [`docs/jlbrk-v0.5-plan.md`](docs/jlbrk-v0.5-plan.md)
- Build decisions and deviations: [`docs/decisions.md`](docs/decisions.md)
- Builder notes: [`AGENTS.md`](AGENTS.md)

## Status

v0.5 targets Solana **devnet** only. Mainnet (v1.0) goes live only when Ember
runs `jlbrk-ctl set-mainnet-ca <CA>` with the readiness checklist green.

## Quick start

```bash
cp .env.example .env          # fill in what you have; everything is optional for tests
cargo test --workspace        # no keys or network needed
npm install && npm run build  # the web app, served by jlbrk-api
cargo run -p jlbrk-ctl -- check
```

Run the arena locally:

```bash
# Offline: a scripted model, short epochs, no key, no cost. Open http://127.0.0.1:8787
cargo run -p jlbrk-api -- --demo --fast

# Real Claude calls (needs ANTHROPIC_API_KEY), capped at $2 for this data directory
cargo run -p jlbrk-api -- --fast --max-epochs 1

# Web development with hot reload (proxies /api and /ws to the server above)
npm run dev --workspace web
```

Operator commands: `jlbrk-ctl budget`, `jlbrk-ctl budget set-session <usd>`,
`jlbrk-ctl verify-log [--epoch <id>]`, `jlbrk-ctl tower [--verify]` (the Tower's
standings rebuilt from the log; `--verify` re-derives every pairing, floor move
and title).

## Repository layout

| Path | What |
|---|---|
| `crates/jlbrk-core` | IDs, UTC clock, money (pico-USD), canonical JSON, hashing, events, config |
| `crates/jlbrk-fixed` | Integer math shared by host, program and test vectors (TWAP, escrow, splits) |
| `crates/jlbrk-store` | SQLite store: append-only event log, reports, cards, cluster isolation |
| `crates/jlbrk-llm` | Claude API client, request/usage types, pricing, scripted test client |
| `crates/jlbrk-scoring` | Deterministic key detector, benchmark checks, skill scores |
| `crates/jlbrk-agents` | Agent cards, prompt rendering, patch validation |
| `crates/jlbrk-engine` | Epoch lifecycle, clock, free-fire orchestration, budgets, event log actor |
| `crates/jlbrk-report` | Public security report (JSON + HTML) and hashes |
| `crates/jlbrk-learn` | Prompt evolution, Jason improve-pass, harder challenger, roster variants |
| `crates/jlbrk-tower` | The Tower: roster floors, deterministic matchmaking, the title (pure, replayable) |
| `crates/jlbrk-chain` | Rust side of the chain adapter (bridge client, fixture) |
| `crates/jlbrk-payout` | Per-epoch SOL payout ledger and orchestration |
| `crates/jlbrk-announce` | X announcer coordinator |
| `crates/jlbrk-api` | HTTP + WebSocket API, serves the web app |
| `crates/jlbrk-ctl` | Operator CLI: `check`, `ready`, `run`, `verify-log`, `tower`, `cost`, `set-mainnet-ca` |

Licence: none yet. Private repository; all rights reserved until Ember chooses a
licence (spec §11.1).

Credits: JailbreakArena (Mithilesh Kumar Lala, MIT) is conceptual prior art for
attacker/defender prompt testing; this is an independent Rust implementation and
not affiliated with it. The visual direction is an original noir look (a round
table under one bare bulb) and uses no game assets, logos or audio. The table
mascots are CC0 VRM avatars from Polygonal Mind's 100Avatars series, listed with
their sources in `web/public/models/catalog.json`.
