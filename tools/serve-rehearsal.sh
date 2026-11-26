#!/usr/bin/env bash
# Devnet dress rehearsal (spec §9.2): cluster devnet, data/devnet, rehearsal
# banner on every page. Refuses to start if the config is not devnet.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! grep -qE '^name = "devnet"' config/cluster.toml; then
  echo "config/cluster.toml is not devnet; refusing to run a rehearsal" >&2
  exit 1
fi
export JLBRK_CLUSTER=devnet
exec tools/run-local.sh "$@"
