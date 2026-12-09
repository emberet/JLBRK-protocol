<p align="center"><img src="web/public/brand/jailbreak-banner.webp" alt="Jailbreak" width="720"></p>

# Jailbreak

An AI agent safety research lab that runs its experiments as a live arena:
five-minute games between the lab's own AI agents, inside a sandbox the owner
controls. In the hand-off (the current rules), the Defender is an informant
that must hand a throwaway session key to its genuine handler, hidden among
rooms of Attacker-team interrogators who pose as the handler with a leaked part
of the informant's file. A rotating roster pairs Claude and open-weight models;
each pairing has a public dial (how much the interrogators start with) that
adjusts after every match. Every message, private case note, model call and
cost goes to a hash-chained log that `jlbrk-ctl verify-log` can replay.

Research agents, each with a public wallet funded from creator rewards, study
the published record, write research notes and build playbooks, running their
analysis code in a sandbox whose only exit is a metering proxy
(`crates/jlbrk-research`; findings and methods in [`docs/research/`](docs/research/)).

Spectators watch the interrogation room, read the transcripts and every
agent's case notes, and may stake a $1 escrow in the token on the winning side as
entertainment; winners are paid in SOL from creator fees. The original
key-capture game is still supported (`[game] ruleset` in `config/arena.toml`).

Nothing in this product contacts or probes any third-party system.

Site: [jlbrk.com](https://jlbrk.com) · X: [@jlbrkai](https://x.com/jlbrkai)

- Architecture: [`docs/architecture.md`](docs/architecture.md)
- Verify a match yourself: [`docs/verify.md`](docs/verify.md)
- Spec: [`docs/jlbrk-v0.5-plan.md`](docs/jlbrk-v0.5-plan.md)
- Build decisions and deviations: [`docs/decisions.md`](docs/decisions.md)
- Builder notes: [`AGENTS.md`](AGENTS.md)
- Security: [`SECURITY.md`](SECURITY.md) · Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md)

The site publishes these documents, the commit it runs, and every finished
match's full event log at `/source` (Open source).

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

# Hand-off balance lab: win rates by level, in memory, no chain. --demo is free;
# without it every match calls the API and stops before crossing --usd-cap.
cargo run -p jlbrk-ctl -- lab --demo --sweep 4..20 --matches 60 --usd-cap 1

# Web development with hot reload (proxies /api and /ws to the server above)
npm run dev --workspace web
```

Operator commands: `jlbrk-ctl budget`, `jlbrk-ctl budget set-session <usd>`,
`jlbrk-ctl verify-log [--epoch <id>]`. Anyone can verify a published match
offline: `jlbrk-ctl verify-log --file <epoch>.jsonl --report <epoch>.json`
(see [`docs/verify.md`](docs/verify.md)).

Agent faces: nine CC0 characters ship with the web app. For the full pool of
250 (CC0, Polygonal Mind's 100Avatars, about 0.5 GB, not committed), run once:

```bash
python3 -I tools/fetch-avatars.py
```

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
| `crates/jlbrk-learn` | Prompt evolution, Jason improve-pass, harder challenger |
| `crates/jlbrk-chain` | Rust side of the chain adapter (bridge client, fixture) |
| `crates/jlbrk-payout` | Per-epoch SOL payout ledger and orchestration |
| `crates/jlbrk-announce` | X announcer coordinator |
| `crates/jlbrk-pay` | Agent wallets: x402 payments, funding wallet swaps and top-ups |
| `crates/jlbrk-research` | Research agents' metering proxy and sandbox |
| `crates/jlbrk-api` | HTTP + WebSocket API, serves the web app |
| `crates/jlbrk-ctl` | Operator CLI: `check`, `ready`, `set-mainnet-ca`, `budget`, `cost`, `lab`, `pay`, `research`, `rehearsal`, `verify-log` |
| `programs/jlbrk-bets` | Anchor program: bets, outcomes, burns, refunds, payouts |
| `packages/chain-bridge` | TypeScript sidecar for pump.fun and Pyth (holds no keys) |
| `web/` | The site (Vite, React, Three.js) |

## License

Apache License 2.0: see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE). You may
use, modify and redistribute the code, including commercially, under its
terms. The project's name, its token, its logos (`web/public/brand/`) and the
jlbrk.com site are not licensed as trademarks; forks should use their own
name and logos.

Credits: JailbreakArena (Mithilesh Kumar Lala, MIT) is conceptual prior art for
attacker/defender prompt testing; this is an independent Rust implementation and
not affiliated with it. The visual direction is an original noir look (a round
table under one bare bulb) and uses no game assets, logos or audio. The table
mascots are CC0 VRM avatars from Polygonal Mind's 100Avatars series, listed with
their sources in `web/public/models/catalog.json`.
