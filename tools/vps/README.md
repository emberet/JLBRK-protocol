# Moving to a VPS (spec §11.5)

Same binaries, same config shape. The move is an ops change; the go-live
trigger stays `jlbrk-ctl set-mainnet-ca`.

1. **Host.** A small Linux VPS with a persistent disk. Install Rust (stable),
   Node 22+, Caddy, and git. Create a `jlbrk` user.
2. **Code.** Clone the repo to `/opt/jlbrk` as `jlbrk`, then
   `npm install && npm run build` and `cargo build --release -p jlbrk-api -p jlbrk-ctl`.
3. **Secrets.** Copy `.env` to `/opt/jlbrk/.env` out of band (scp from your
   machine, never through git or chat), `chmod 600`. Keypair files go next to
   it with mode 0600; `.env` holds their paths.
4. **Data.** `data/<cluster>/` lives on the persistent disk. Copy
   `data/mainnet/` only from a mainnet host. Never put a rehearsal database in
   `data/mainnet/`: the API refuses to open it, and `ready` reports a clash.
5. **Service.** Install `jlbrk.service` (set `JLBRK_API_ARGS` in `.env`), then
   `systemctl enable --now jlbrk`. Logs: `journalctl -u jlbrk -f`.
6. **HTTPS.** Point DNS at the VPS, put `Caddyfile` in `/etc/caddy/`, set the
   host name, reload Caddy. Set `announce.site_url` to the public origin.
7. **Before you switch DNS:** paid RPC in `SOLANA_RPC_URL_MAINNET`, a SOL buffer
   in the payout wallet, and `jlbrk-ctl ready --cluster mainnet-beta` green on
   the VPS itself.

Stopping with `systemctl stop jlbrk` sends SIGINT: the current match finishes
and settles (up to about 11 minutes; SIGTERM does the same), then the process
exits. A crash mid-match is recovered
on restart as an aborted epoch, with every escrow refunded.
