#!/usr/bin/env python3
"""List the devnet accounts a local validator must clone to run pump.fun.

Reads bridge responses (JSON lines with {"result": {"instructions": [...]}})
on stdin, looks every referenced account up on devnet, and prints one line per
account that exists there: "program <key>" for upgradeable programs and
"account <key>" otherwise. Keys that do not exist (PDAs a test will create)
and the keys passed with --skip are left out. Devnet reads only.

    python3 -I tools/rehearsal/discover_clones.py --skip <key> ... < responses.jsonl
"""
import argparse, json, sys, urllib.request

DEVNET = "https://api.devnet.solana.com"
BUILTINS = {
    "11111111111111111111111111111111", "ComputeBudget111111111111111111111111111111",
    "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA", "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb",
    "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL", "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr",
    "SysvarRent111111111111111111111111111111111", "Sysvar1nstructions1111111111111111111111111",
    "So11111111111111111111111111111111111111112",
}
UPGRADEABLE = "BPFLoaderUpgradeab1e11111111111111111111111"

def rpc(method, params):
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
    req = urllib.request.Request(DEVNET, body, {"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.load(r)["result"]

ap = argparse.ArgumentParser()
ap.add_argument("--skip", nargs="*", default=[])
args = ap.parse_args()
keys = []
for line in sys.stdin:
    m = json.loads(line)
    for ix in (m.get("result") or {}).get("instructions", []):
        for k in [ix["program_id"]] + [a["pubkey"] for a in ix["accounts"]]:
            if k not in keys and k not in BUILTINS and k not in args.skip:
                keys.append(k)
for i in range(0, len(keys), 100):
    chunk = keys[i:i + 100]
    vals = rpc("getMultipleAccounts", [chunk, {"encoding": "base64", "dataSlice": {"offset": 0, "length": 0}}])["value"]
    for k, v in zip(chunk, vals):
        if v is None:
            continue
        kind = "program" if v["executable"] and v["owner"] == UPGRADEABLE else "account"
        print(kind, k)
