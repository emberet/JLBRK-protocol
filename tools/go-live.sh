#!/usr/bin/env bash
# Legacy alias so older notes still work: tools/go-live.sh --mint <CA> [--dry-run]
# The documented trigger is tools/set-mainnet-ca.sh.
set -euo pipefail
args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --mint) shift; args+=("${1:?--mint needs a CA}") ;;
    *) args+=("$1") ;;
  esac
  shift
done
exec "$(dirname "$0")/set-mainnet-ca.sh" ${args[@]+"${args[@]}"}
