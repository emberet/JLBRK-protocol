# Builder notes

Read these before changing anything:

1. `docs/jlbrk-v0.5-plan.md` — the spec. Source of truth for behaviour.
2. `docs/decisions.md` — where the build departs from the spec, and Ember's decisions.

## Hard rules

- This is a sandboxed CTF between the owner's own agents. Do not add scanners,
  exploit tooling, attack libraries, or anything aimed at third-party systems.
  Seeds stay at the level of spec Appendix D.
- Default cluster is devnet. Never sign, deploy or send on mainnet from code or
  scripts in this repo; `jlbrk-ctl set-mainnet-ca` is the only path to mainnet and
  it refuses unless `jlbrk-ctl ready --cluster mainnet-beta` is green.
- Secrets live only in the environment or `.env` (gitignored): API keys, keypair
  paths, X credentials. Never log, print or commit them. The live session key is
  redacted from every public payload until it is revealed.
- A devnet database must never open as mainnet (and vice versa); the store checks
  the recorded cluster and mint on open.
- Official timestamps are UTC RFC 3339 with milliseconds and a `Z` suffix.
- Payouts are derived only from the event log plus on-chain evidence.
- Arena agents never execute code, edit repository files, or change cluster
  config. Prompt changes are validated section-level ops, applied between epochs
  (or as runtime Defender patches through the validator).
- Research agents (`crates/jlbrk-research`) may write and run code, but only
  inside the research sandbox: macOS `sandbox-exec`, writes confined to their
  job folder, an empty environment, and no network except the metering proxy on
  its own loopback port (never the public API's). Their work reaches the arena
  only as validated playbook ops (a defence playbook must also pass a
  qualification match) and as research notes. `jlbrk-ctl research sandbox-test`
  must pass before any job runs.
- Research wallets are watched, never held: the software reads public transfers
  to them and never stores or uses their keys outside devnet rehearsals.

## Layout

- `crates/` — Rust workspace (engine, agents, LLM client, scoring, reports,
  learning, payout, announcer, chain adapter, API, CLI).
- `programs/jlbrk-bets/` — Anchor program, separate workspace and toolchain pin.
- `packages/chain-bridge/` — TypeScript sidecar for pump.fun, Pyth and signing.
- `web/` — Vite + React + Three.js client, served by `jlbrk-api`.
- `config/` — TOML config, devnet defaults. `data/<cluster>/` — runtime state.

## Checks

- `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Tests never need API keys, an RPC endpoint or network access.
