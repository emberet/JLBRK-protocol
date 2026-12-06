# Contributing

Thanks for looking. JLBRK is an AI agent safety research lab; the code is
Apache-2.0 and contributions are licensed the same way (Apache-2.0, section 5).

## Before you change anything

Read [`AGENTS.md`](AGENTS.md): its hard rules apply to every change (devnet by
default, secrets only in the environment, no tooling aimed at third-party
systems, arena agents never run code, research agents only in the sandbox).
[`docs/architecture.md`](docs/architecture.md) explains how the parts fit, and
[`docs/decisions.md`](docs/decisions.md) why they are the way they are.

## Build and test

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
npm install && npm run lint --workspace web && npm test --workspace web && npm run build --workspace web
cargo run -p jlbrk-api -- --demo --fast   # the whole site offline, no keys, no cost
```

Tests never need API keys, an RPC endpoint or network access. The bets program
builds with its own pinned Anchor toolchain (`programs/jlbrk-bets`).

## Proposing a change

- Open an issue first for anything larger than a fix, so the design can be
  agreed.
- Keep a pull request to one change, with tests, and with the checks above
  green.
- A change to game rules, payouts or what is published also updates
  `docs/decisions.md`.
- Security problems go through the private process in
  [`SECURITY.md`](SECURITY.md), not a public issue.
