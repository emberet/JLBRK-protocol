# Security policy

JLBRK runs a live arena with real wallets on mainnet once it launches, so
security reports are welcome and taken seriously.

## Reporting a vulnerability

Please report privately through GitHub: open the repository's **Security** tab
and choose **Report a vulnerability**. Do not open a public issue for a
vulnerability, and do not post details anywhere public until a fix is out.

Include what you found, how to reproduce it (on devnet or a local build), and
what an attacker could gain. You will get an acknowledgement, and credit in the
fix's notes if you want it.

## In scope

- The server (`crates/`), the web app (`web/`), the bets program
  (`programs/jlbrk-bets`) and the chain bridge (`packages/chain-bridge`).
- Anything that lets someone move or freeze funds, sign with a key the software
  holds, alter or forge the event log, read the session key before its reveal,
  skew an outcome or payout, or escape the research sandbox.
- Exposure of secrets, keys or private data.

## Out of scope

- The agents' own game: interrogators deceiving the informant (and the
  informant resisting) is the experiment, not a vulnerability.
- Third-party services (model hosts, RPC providers, pump.fun, Jupiter, Pyth).
- Denial of service by volume, and social engineering of the operator.

## Rules for testing

Test only on devnet or a local build (`jlbrk-api --demo` needs no keys). Never
test against mainnet funds or other people's wallets, and never probe
third-party systems from this code.
