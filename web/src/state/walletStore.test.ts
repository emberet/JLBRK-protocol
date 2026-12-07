import type { Wallet, WalletAccount } from "@wallet-standard/base";
import { describe, expect, it, vi } from "vitest";
import { type KV, REMEMBER_KEY, type Registry, createWalletStore } from "./walletStore";

type Change = (p: { accounts?: readonly WalletAccount[] }) => void;

function account(address: string): WalletAccount {
  return { address, publicKey: new Uint8Array(32), chains: ["solana:devnet"], features: [] } as unknown as WalletAccount;
}

/** A scriptable wallet that records every call. */
function fakeWallet(name: string, opts: { silent?: "ok" | "empty" | "hang"; signedMessage?: Uint8Array; chains?: string[] } = {}) {
  const calls: string[] = [];
  const listeners = new Set<Change>();
  const acct = account(`${name}-addr`);
  const wallet = {
    name,
    version: "1.0.0",
    icon: "data:image/svg+xml;base64,",
    chains: opts.chains ?? ["solana:devnet", "solana:mainnet"],
    accounts: [],
    features: {
      "standard:connect": {
        connect: async (input?: { silent?: boolean }) => {
          calls.push(input?.silent ? "connect:silent" : "connect:prompt");
          if (input?.silent) {
            if (opts.silent === "hang") return new Promise(() => {});
            return { accounts: opts.silent === "ok" ? [acct] : [] };
          }
          return { accounts: [acct] };
        },
      },
      "standard:disconnect": { disconnect: async () => void calls.push("disconnect") },
      "standard:events": {
        on: (_e: string, l: Change) => {
          listeners.add(l);
          return () => listeners.delete(l);
        },
      },
      "solana:signMessage": {
        signMessage: async ({ message }: { message: Uint8Array }) => {
          calls.push("signMessage");
          return [{ signature: new Uint8Array(64), signedMessage: opts.signedMessage ?? message }];
        },
      },
      "solana:signTransaction": {
        signTransaction: async ({ transaction }: { transaction: Uint8Array }) => {
          calls.push("signTransaction");
          return [{ signedTransaction: transaction }];
        },
      },
    },
  } as unknown as Wallet;
  return { wallet, calls, emit: (p: { accounts?: readonly WalletAccount[] }) => listeners.forEach((l) => l(p)) };
}

function registry(ws: Wallet[]): Registry & { add: (w: Wallet) => void } {
  const list = [...ws];
  const on = new Map<string, Set<(...w: Wallet[]) => void>>([
    ["register", new Set()],
    ["unregister", new Set()],
  ]);
  return {
    get: () => list,
    on: (e, l) => {
      on.get(e)!.add(l);
      return () => on.get(e)!.delete(l);
    },
    add: (w) => {
      list.push(w);
      on.get("register")!.forEach((l) => l(w));
    },
  };
}

function memory(init: Record<string, string> = {}): KV & { data: Record<string, string> } {
  const data = { ...init };
  return {
    data,
    getItem: (k) => data[k] ?? null,
    setItem: (k, v) => void (data[k] = v),
    removeItem: (k) => void delete data[k],
  };
}

describe("walletStore", () => {
  it("restores the remembered wallet with a silent connect only", async () => {
    const f = fakeWallet("Phantom", { silent: "ok" });
    const s = createWalletStore({ registry: registry([f.wallet]), storage: memory({ [REMEMBER_KEY]: "Phantom" }) });
    await s.restore();
    expect(s.getSnapshot().status).toBe("connected");
    expect(s.getSnapshot().account?.address).toBe("Phantom-addr");
    expect(f.calls).toEqual(["connect:silent"]);
    await s.restore(); // once per page
    expect(f.calls).toEqual(["connect:silent"]);
  });

  it("does nothing on load without a remembered wallet, and stays out when the wallet declines", async () => {
    const f = fakeWallet("Phantom", { silent: "empty" });
    const none = createWalletStore({ registry: registry([f.wallet]), storage: memory() });
    await none.restore();
    expect(f.calls).toEqual([]);
    const declined = createWalletStore({ registry: registry([f.wallet]), storage: memory({ [REMEMBER_KEY]: "Phantom" }) });
    await declined.restore();
    expect(declined.getSnapshot().status).toBe("idle");
    expect(f.calls).toEqual(["connect:silent"]);
  });

  it("waits for a wallet that registers late", async () => {
    const f = fakeWallet("Solflare", { silent: "ok" });
    const reg = registry([]);
    const s = createWalletStore({ registry: reg, storage: memory({ [REMEMBER_KEY]: "Solflare" }), restoreMs: 200 });
    const p = s.restore();
    reg.add(f.wallet);
    await p;
    expect(s.getSnapshot().status).toBe("connected");
  });

  it("leaves the visitor disconnected when a wallet ignores silent mode", async () => {
    vi.useFakeTimers();
    try {
      const f = fakeWallet("Phantom", { silent: "hang" });
      const s = createWalletStore({ registry: registry([f.wallet]), storage: memory({ [REMEMBER_KEY]: "Phantom" }), restoreMs: 3000 });
      const p = s.restore();
      await vi.advanceTimersByTimeAsync(3001);
      await p;
      expect(s.getSnapshot().status).toBe("idle");
      expect(s.getSnapshot().account).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("connects on a click, remembers it, follows account changes and disconnects", async () => {
    const f = fakeWallet("Backpack");
    const kv = memory();
    const s = createWalletStore({ registry: registry([f.wallet]), storage: kv });
    await s.connect(f.wallet);
    expect(f.calls).toEqual(["connect:prompt"]);
    expect(kv.data[REMEMBER_KEY]).toBe("Backpack");
    f.emit({ accounts: [account("other")] });
    expect(s.getSnapshot().account?.address).toBe("other");
    f.emit({ accounts: [] }); // disconnected inside the wallet
    expect(s.getSnapshot().status).toBe("idle");
    expect(kv.data[REMEMBER_KEY]).toBeUndefined();

    await s.connect(f.wallet);
    await s.disconnect();
    expect(f.calls.at(-1)).toBe("disconnect");
    expect(s.getSnapshot().wallet).toBeNull();
    expect(kv.data[REMEMBER_KEY]).toBeUndefined();
  });

  it("refuses every signature while signing is off", async () => {
    const f = fakeWallet("Phantom");
    const s = createWalletStore({ registry: registry([f.wallet]), storage: memory() });
    await s.connect(f.wallet);
    await expect(s.signMessage("hi")).rejects.toThrow(/Signing is off/);
    await expect(s.signTransaction(new Uint8Array([1]))).rejects.toThrow(/Signing is off/);
    expect(f.calls).toEqual(["connect:prompt"]);
    s.setSigningAllowed(true);
    await s.signMessage("hi");
    await s.signTransaction(new Uint8Array([1]));
    expect(f.calls).toEqual(["connect:prompt", "signMessage", "signTransaction"]);
  });

  it("refuses a signature over a message other than the one shown", async () => {
    const f = fakeWallet("Ledger", { signedMessage: new TextEncoder().encode("not the terms") });
    const s = createWalletStore({ registry: registry([f.wallet]), storage: memory() });
    s.setSigningAllowed(true);
    await s.connect(f.wallet);
    await expect(s.signMessage("the terms")).rejects.toThrow(/different message/);
  });

  it("refuses to sign an entry on a wallet without the site's network", async () => {
    const f = fakeWallet("MainnetOnly", { chains: ["solana:mainnet"] });
    const s = createWalletStore({ registry: registry([f.wallet]), storage: memory(), chain: "solana:devnet" });
    s.setSigningAllowed(true);
    await s.connect(f.wallet);
    await expect(s.signTransaction(new Uint8Array([1]))).rejects.toThrow(/Switch your wallet to devnet/);
    expect(f.calls).not.toContain("signTransaction");
  });
});
