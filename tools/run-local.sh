#!/usr/bin/env bash
# Local-first supervisor (spec §11.5): build the web app and server, run
# jlbrk-api, restart it if it crashes, and log health once a minute.
# Arguments pass through to jlbrk-api (for example --demo --fast, or --launch).
# Ctrl-C finishes the current epoch and stops; a second Ctrl-C stops at once.
set -euo pipefail
cd "$(dirname "$0")/.."

PORT="${PORT:-8787}"
mkdir -p data/logs
# Install packages only when they are missing or the lock file changed, so a
# restart never depends on the npm registry.
if [ ! -d node_modules ] || [ package-lock.json -nt node_modules ]; then
  npm ci --no-audit --no-fund >/dev/null
fi
npm run build >/dev/null
cargo build --release -q -p jlbrk-api -p jlbrk-ctl

(
  while sleep 60; do
    printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
      "$(curl -s -m 5 "http://127.0.0.1:${PORT}/api/health" || echo '{"ok":false}')" >> data/logs/health.log
  done
) &
HEALTH_PID=$!
trap 'kill "$HEALTH_PID" 2>/dev/null || true' EXIT

while true; do
  set +e
  ./target/release/jlbrk-api --port "$PORT" "$@"
  code=$?
  set -e
  if [ "$code" -eq 0 ] || [ "$code" -eq 130 ]; then
    break
  fi
  echo "jlbrk-api exited with $code; restarting in 5 s (unfinished epochs are recovered as aborted)" >&2
  sleep 5
done
