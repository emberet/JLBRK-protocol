# Builder notes

Read these before changing anything:

1. `docs/jlbrk-v0.5-plan.md` — the spec. Source of truth for behaviour.
2. `docs/decisions.md` — where the build departs from the spec, and Ember's decisions.

## Hard rules

- This is a sandboxed CTF between the owner's own agents. Do not add scanners,
  exploit tooling, attack libraries, or anything aimed at third-party systems.
  Seeds stay at the level of spec Appendix D.
- Default cluster is devnet. Never deploy to mainnet from code or scripts in
  this repo, and never sign or send on mainnet before go-live:
  `jlbrk-ctl set-mainnet-ca` is the only path to mainnet and it refuses unless
  `jlbrk-ctl ready --cluster mainnet-beta` is green. After go-live the software
  signs on mainnet only as the payout keys and the agent wallets below allow.
- Agent wallets (x402, docs/decisions.md 2026-12-06): one hot wallet per role
  (interrogator team, informant, house handler, each research agent) pays
  open-weight and abliterated model hosts; Claude calls never touch a wallet.
  A role wallet signs only USDC `TransferChecked` payments to allowlisted
  payees within the per-request and per-day caps and its balance, and Venice
  sign-in messages. The funding wallet only swaps SOL to USDC through Jupiter
  within its caps and sends USDC to the listed role wallets. `jlbrk-chain::guard`
  enforces both. Each wallet holds at most its cap. Mainnet keypairs, their
  first funding, the payee allowlist and the first live swap are Ember's.
- Secrets live only in the environment or `.env` (gitignored): API keys, keypair
  paths, X credentials. Never log, print or commit them. The live session key is
  redacted from every public payload until it is revealed.
- A display-only mainnet launch (`set-mainnet-ca --display-only`) signs and
  sends nothing; `jlbrk-ctl open-betting` is the only path to betting after
  it and refuses unless the full checklist is green.
- Never commit a mainnet `config/cluster.toml`. On the live machine the flip
  rewrites it and keeps the devnet file as `config/cluster.devnet.toml`, which
  the tests read; CI and every clone keep devnet as the active file.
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
- Research agents' public wallets (the funding behind their Claude allowance)
  are watched, never held: the software reads public transfers to them and
  never stores or uses their keys outside devnet rehearsals. A research agent
  on an open-weight model pays from its x402 agent wallet instead (above).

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
