#!/usr/bin/env bash
# Swap the Mac's jlbrk.com server (launchd agent com.jlbrk.api) between the
# devnet demo and mainnet. The tunnel (com.jlbrk.tunnel) is not touched.
#
#   tools/mac/install-service.sh mainnet         # real matches, betting on (--launch --chain)
#   tools/mac/install-service.sh mainnet-watch   # real matches, betting off (--launch)
#   tools/mac/install-service.sh demo            # put the saved demo agent back
#
# The running server is stopped gracefully first (SIGTERM: it finishes the
# match in progress and its settlement), which can take up to 11 minutes.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$(pwd)"
LABEL="com.jlbrk.api"
AGENTS="$HOME/Library/LaunchAgents"
PLIST="$AGENTS/$LABEL.plist"
DEMO_SAVED="$AGENTS/$LABEL.plist.demo"
DOMAIN="gui/$(id -u)"

stop() {
  if launchctl print "$DOMAIN/$LABEL" >/dev/null 2>&1; then
    echo "stopping $LABEL (the current match finishes first)..."
    launchctl bootout "$DOMAIN/$LABEL" || true
    for _ in $(seq 1 700); do
      launchctl print "$DOMAIN/$LABEL" >/dev/null 2>&1 || break
      sleep 1
    done
  fi
}

case "${1:-}" in
  mainnet|mainnet-watch)
    if [ "$1" = mainnet ]; then
      CHAIN_ARG='<string>--chain</string>'
      WHAT="mainnet-beta with betting on"
    else
      CHAIN_ARG=''
      WHAT="mainnet-beta, watch-only (betting off)"
    fi
    [ -x target/release/jlbrk-api ] || { echo "build first: cargo build --release -p jlbrk-api" >&2; exit 1; }
    [ -f web/dist/index.html ] || { echo "build the site first: npm run build" >&2; exit 1; }
    grep -q '^name = "mainnet-beta"' config/cluster.toml \
      || { echo "config/cluster.toml is not mainnet-beta: run tools/set-mainnet-ca.sh first" >&2; exit 1; }
    tmp="$(mktemp)"
    sed -e "s#__ROOT__#$ROOT#g" -e "s#__HOME__#$HOME#g" -e "s#__CHAIN_ARG__#$CHAIN_ARG#" \
      tools/mac/com.jlbrk.api.mainnet.plist > "$tmp"
    plutil -lint "$tmp" >/dev/null
    mkdir -p "$HOME/Library/Logs/jlbrk"
    stop
    if [ -f "$PLIST" ] && grep -q -- '--demo' "$PLIST"; then
      mv "$PLIST" "$DEMO_SAVED"
      echo "saved the demo agent as $DEMO_SAVED"
    fi
    mv "$tmp" "$PLIST"
    launchctl bootstrap "$DOMAIN" "$PLIST"
    echo "started $LABEL on $WHAT; log: $HOME/Library/Logs/jlbrk/api.log"
    ;;
  demo)
    [ -f "$DEMO_SAVED" ] || { echo "no saved demo agent at $DEMO_SAVED" >&2; exit 1; }
    stop
    cp "$DEMO_SAVED" "$PLIST"
    launchctl bootstrap "$DOMAIN" "$PLIST"
    echo "started the demo agent again"
    ;;
  *)
    echo "usage: $0 mainnet|mainnet-watch|demo" >&2
    exit 2
    ;;
esac
