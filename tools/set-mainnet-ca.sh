#!/usr/bin/env bash
# Thin wrapper (spec §9.2): the go-live trigger is adding the mainnet CA.
#   tools/set-mainnet-ca.sh --dry-run <MAINNET_CA>   # preview, writes nothing
#   tools/set-mainnet-ca.sh <MAINNET_CA>             # the flip
# Refuses unless `jlbrk-ctl ready --cluster mainnet-beta` is green.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -q -p jlbrk-ctl
exec ./target/release/jlbrk-ctl set-mainnet-ca "$@"
