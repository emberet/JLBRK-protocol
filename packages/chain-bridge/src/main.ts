// jlbrk chain bridge: a JSON-lines RPC over stdin/stdout, spawned and owned by
// crates/jlbrk-chain. It builds unsigned pump.fun instructions and reads
// pump.fun state. It never sees a secret key; the Rust side checks every
// instruction it returns against a per-role program allowlist before signing.
//
//   node src/main.ts --rpc <url> --expect-genesis <hash>
//
// Request:  {"id": 1, "method": "pump.price", "params": {...}}
// Response: {"id": 1, "result": {...}}  or  {"id": 1, "error": {"code": "...", "message": "..."}}

import "./quiet.ts";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";
import { Connection } from "@solana/web3.js";
import { Pump } from "./pump.ts";
import { BadRequest } from "./wire.ts";

const VERSION = "0.5.0";

const { values } = parseArgs({
  options: { rpc: { type: "string" }, "expect-genesis": { type: "string" } },
});
if (!values.rpc || !values["expect-genesis"]) {
  process.stderr.write("usage: main.ts --rpc <url> --expect-genesis <hash>\n");
  process.exit(2);
}

const conn = new Connection(values.rpc, "confirmed");
const genesis = await conn.getGenesisHash();
if (genesis !== values["expect-genesis"]) {
  // Wrong cluster: refuse before answering anything.
  process.stderr.write(`genesis hash mismatch: rpc is ${genesis}, expected ${values["expect-genesis"]}\n`);
  process.exit(3);
}

const pump = new Pump(conn);
const methods: Record<string, (p: Record<string, unknown>) => Promise<unknown>> = {
  hello: async () => ({ version: VERSION, genesis_hash: genesis, slot: await conn.getSlot() }),
  "pump.create": (p) => pump.create(p),
  "pump.buy": (p) => pump.buy(p),
  "pump.sell": (p) => pump.sell(p),
  "pump.price": (p) => pump.price(p),
  "pump.inspect": (p) => pump.inspect(p),
  "pump.pending_fees": (p) => pump.pendingFees(p),
  "pump.collect": (p) => pump.collect(p),
  "pump.fee_recipients": () => pump.feeRecipients(),
};

function reply(msg: unknown) {
  process.stdout.write(`${JSON.stringify(msg)}\n`);
}

const pending = new Set<Promise<void>>();
const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", (line) => {
  let id: unknown = null;
  const job = (async () => {
    try {
      const req = JSON.parse(line) as { id?: unknown; method?: unknown; params?: unknown };
      id = req.id ?? null;
      const fn = typeof req.method === "string" ? methods[req.method] : undefined;
      if (!fn) throw new BadRequest(`unknown method ${String(req.method)}`);
      const params = req.params && typeof req.params === "object" ? (req.params as Record<string, unknown>) : {};
      reply({ id, result: await fn(params) });
    } catch (e) {
      const code = e instanceof BadRequest || e instanceof SyntaxError ? "bad_request" : "upstream";
      reply({ id, error: { code, message: e instanceof Error ? e.message : String(e) } });
    }
  })();
  pending.add(job);
  void job.finally(() => pending.delete(job));
});
// Answer everything already asked before exiting when the parent closes stdin.
rl.on("close", () => {
  void Promise.allSettled([...pending]).then(() => process.exit(0));
});
