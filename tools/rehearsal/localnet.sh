#!/usr/bin/env bash
# Local validator for the rehearsal: the real pump.fun programs and accounts
# cloned read-only from devnet, plus jlbrk-bets from programs/jlbrk-bets.
# Ledger lives in data/localnet/ledger (gitignored). RPC on 127.0.0.1:8899.
#
#   tools/rehearsal/localnet.sh          # fresh ledger
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"

SO=programs/jlbrk-bets/target/deploy/jlbrk_bets.so
[ -f "$SO" ] || { echo "build the program first: (cd programs/jlbrk-bets && anchor build)" >&2; exit 1; }
BETS_ID=$(grep -A1 '^\[programs.localnet\]' programs/jlbrk-bets/Anchor.toml | sed -n 's/^jlbrk_bets = "\(.*\)"/\1/p')
OPS=$(solana-keygen pubkey tools/rehearsal/keys/ops.json)

args=(--reset --quiet --ledger data/localnet/ledger --bind-address 127.0.0.1 --rpc-port 8899
      --url https://api.devnet.solana.com
      --upgradeable-program "$BETS_ID" "$SO" "$OPS")
while read -r kind key; do
  case "$kind" in
    program) args+=(--clone-upgradeable-program "$key") ;;
    account) args+=(--maybe-clone "$key") ;;
  esac
done < <(grep -v '^#' tools/rehearsal/clones.txt)

mkdir -p data/localnet
exec solana-test-validator "${args[@]}"
