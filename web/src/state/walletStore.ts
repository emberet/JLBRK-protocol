// One wallet connection for the whole site, shared by the top bar and the
// wager slip. Nothing here moves anything: connecting reveals the public
// address only, a reload restores the connection only through the wallet's
// silent mode (never a prompt, never a signature), and every signature is a
// separate call made from a click. While betting is off on the site, the
// store refuses to ask for any signature at all.

import { getWallets } from "@wallet-standard/app";
import type { Wallet, WalletAccount } from "@wallet-standard/base";
import { friendlyError, listable, pickAccount, sameBytes, sortWallets } from "./walletCore";

export const REMEMBER_KEY = "jlbrk.wallet";
const RESTORE_MS = 3000;

export type WalletStatus = "idle" | "restoring" | "connecting" | "connected";

export interface WalletSnapshot {
  wallets: Wallet[];
  wallet: Wallet | null;
  account: WalletAccount | null;
  status: WalletStatus;
  signingAllowed: boolean;
  /** The chain the site works on, e.g. "solana:devnet". */
  chain: string;
  error: string | null;
}

/** The parts of `@wallet-standard/app`'s registry the store uses. */
export interface Registry {
  get(): readonly Wallet[];
  on(event: "register" | "unregister", listener: (...wallets: Wallet[]) => void): () => void;
}

/** localStorage, or a fake in tests. */
export interface KV {
  getItem(k: string): string | null;
  setItem(k: string, v: string): void;
  removeItem(k: string): void;
}

interface ConnectFeature {
  connect(input?: { silent?: boolean }): Promise<{ accounts: readonly WalletAccount[] }>;
}
interface DisconnectFeature {
  disconnect(): Promise<void>;
}
interface EventsFeature {
  on(event: "change", listener: (p: { accounts?: readonly WalletAccount[]; chains?: readonly string[] }) => void): () => void;
}
interface SignMessageFeature {
  signMessage(
    ...inputs: { account: WalletAccount; message: Uint8Array }[]
  ): Promise<{ signature: Uint8Array; signedMessage?: Uint8Array }[]>;
}
interface SignTransactionFeature {
  signTransaction(
    ...inputs: { account: WalletAccount; transaction: Uint8Array; chain?: string }[]
  ): Promise<{ signedTransaction: Uint8Array }[]>;
}

export interface WalletStore {
  subscribe(listener: () => void): () => void;
  getSnapshot(): WalletSnapshot;
  /** Restore the remembered wallet silently (once per page). */
  restore(): Promise<void>;
  connect(w: Wallet): Promise<void>;
  disconnect(): Promise<void>;
  setSigningAllowed(allowed: boolean): void;
  setChain(chain: string): void;
  signMessage(text: string): Promise<Uint8Array>;
  signTransaction(tx: Uint8Array): Promise<Uint8Array>;
}

function safe(kv: KV | null): KV {
  const noop: KV = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
  if (!kv) return noop;
  return {
    getItem: (k) => {
      try {
        return kv.getItem(k);
      } catch {
        return null;
      }
    },
    setItem: (k, v) => {
      try {
        kv.setItem(k, v);
      } catch {
        // Private mode: the choice lasts for this page only.
      }
    },
    removeItem: (k) => {
      try {
        kv.removeItem(k);
      } catch {
        // ignore
      }
    },
  };
}

export function createWalletStore(opts: {
  registry: Registry;
  storage: KV | null;
  restoreMs?: number;
  chain?: string;
}): WalletStore {
  const storage = safe(opts.storage);
  const restoreMs = opts.restoreMs ?? RESTORE_MS;
  const listeners = new Set<() => void>();
  let snap: WalletSnapshot = {
    wallets: [],
    wallet: null,
    account: null,
    status: "idle",
    signingAllowed: false,
    chain: opts.chain ?? "solana:devnet",
    error: null,
  };
  /** Bumped by every connect/disconnect, so a late answer to an older one is ignored. */
  let generation = 0;
  let offEvents: (() => void) | null = null;
  let restoring: Promise<void> | null = null;

  const set = (patch: Partial<WalletSnapshot>) => {
    snap = { ...snap, ...patch };
    listeners.forEach((l) => l());
  };
  const refreshList = () =>
    set({ wallets: sortWallets(opts.registry.get().filter(listable), storage.getItem(REMEMBER_KEY)) });
  refreshList();
  opts.registry.on("register", refreshList);
  opts.registry.on("unregister", (...gone) => {
    refreshList();
    if (snap.wallet && gone.includes(snap.wallet)) forget(false);
  });

  function watch(w: Wallet) {
    offEvents?.();
    offEvents = null;
    const ev = w.features["standard:events"] as EventsFeature | undefined;
    if (!ev) return;
    offEvents = ev.on("change", (p) => {
      if (snap.wallet !== w || !p.accounts) return;
      const a = pickAccount(p.accounts, snap.chain);
      if (a) set({ account: a });
      else forget(true); // disconnected from inside the wallet
    });
  }

  function forget(clearRemembered: boolean) {
    generation++;
    offEvents?.();
    offEvents = null;
    if (clearRemembered) storage.removeItem(REMEMBER_KEY);
    set({ wallet: null, account: null, status: "idle" });
  }

  function attach(w: Wallet, a: WalletAccount) {
    set({ wallet: w, account: a, status: "connected", error: null });
    watch(w);
  }

  /** Wait until a wallet named `name` has registered, up to `ms`. */
  function whenRegistered(name: string, ms: number): Promise<Wallet | null> {
    const now = opts.registry.get().find((w) => w.name === name && listable(w));
    if (now) return Promise.resolve(now);
    return new Promise((resolve) => {
      const off = opts.registry.on("register", () => {
        const w = opts.registry.get().find((x) => x.name === name && listable(x));
        if (w) {
          off();
          clearTimeout(t);
          resolve(w);
        }
      });
      const t = setTimeout(() => {
        off();
        resolve(null);
      }, ms);
    });
  }

  async function restoreOnce() {
    const name = storage.getItem(REMEMBER_KEY);
    if (!name || snap.wallet) return;
    const gen = ++generation;
    const started = Date.now();
    set({ status: "restoring" });
    const w = await whenRegistered(name, restoreMs);
    if (gen !== generation) return;
    if (!w) {
      set({ status: "idle" });
      return;
    }
    const left = Math.max(0, restoreMs - (Date.now() - started));
    const silent = (w.features["standard:connect"] as ConnectFeature)
      .connect({ silent: true })
      .then((r) => r.accounts)
      .catch(() => [] as readonly WalletAccount[]);
    const timeout = new Promise<null>((r) => setTimeout(() => r(null), left));
    const accounts = await Promise.race([silent, timeout]);
    if (gen !== generation) return;
    // A wallet that ignores silent mode (it opened a prompt and is waiting)
    // times out here: the visitor stays disconnected, and a late answer is
    // dropped because the generation moved on.
    generation++;
    const a = accounts ? pickAccount(accounts, snap.chain) : null;
    if (a) attach(w, a);
    else set({ status: "idle" });
  }

  function requireSigning(): { wallet: Wallet; account: WalletAccount } {
    if (!snap.signingAllowed) throw new Error("Signing is off on this site: betting is not enabled.");
    if (!snap.wallet || !snap.account) throw new Error("Connect a wallet first.");
    return { wallet: snap.wallet, account: snap.account };
  }

  return {
    subscribe(l) {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    getSnapshot: () => snap,
    restore() {
      restoring ??= restoreOnce();
      return restoring;
    },
    async connect(w) {
      const gen = ++generation;
      set({ status: "connecting", error: null });
      try {
        const { accounts } = await (w.features["standard:connect"] as ConnectFeature).connect();
        if (gen !== generation) return;
        const a = pickAccount(accounts, snap.chain);
        if (!a) throw new Error("The wallet shared no account.");
        storage.setItem(REMEMBER_KEY, w.name);
        attach(w, a);
        refreshList();
      } catch (e) {
        if (gen !== generation) return;
        const error = friendlyError(e, "connect", snap.chain);
        set({ status: snap.wallet ? "connected" : "idle", error });
        throw new Error(error);
      }
    },
    async disconnect() {
      const w = snap.wallet;
      forget(true);
      set({ error: null });
      const f = w?.features["standard:disconnect"] as DisconnectFeature | undefined;
      await f?.disconnect().catch(() => {});
    },
    setSigningAllowed(allowed) {
      if (allowed !== snap.signingAllowed) set({ signingAllowed: allowed });
    },
    setChain(chain) {
      if (chain !== snap.chain) set({ chain });
    },
    async signMessage(text) {
      const { wallet, account } = requireSigning();
      const f = wallet.features["solana:signMessage"] as SignMessageFeature | undefined;
      if (!f) throw new Error(friendlyError(new Error("not supported"), "terms", snap.chain));
      const message = new TextEncoder().encode(text);
      let out;
      try {
        [out] = await f.signMessage({ account, message });
      } catch (e) {
        throw new Error(friendlyError(e, "terms", snap.chain));
      }
      if (!out?.signature) throw new Error("The wallet returned no signature.");
      if (out.signedMessage && !sameBytes(out.signedMessage, message)) {
        throw new Error(
          "Your wallet signed a different message than the one shown, so nothing was recorded. Hardware wallets often cannot sign plain messages.",
        );
      }
      return out.signature;
    },
    async signTransaction(tx) {
      const { wallet, account } = requireSigning();
      const f = wallet.features["solana:signTransaction"] as SignTransactionFeature | undefined;
      if (!f) throw new Error(friendlyError(new Error("not supported"), "bet", snap.chain));
      if (!wallet.chains.includes(snap.chain as `${string}:${string}`)) {
        throw new Error(friendlyError(new Error("wrong network"), "bet", snap.chain));
      }
      try {
        const [r] = await f.signTransaction({ account, transaction: tx, chain: snap.chain });
        return r.signedTransaction;
      } catch (e) {
        throw new Error(friendlyError(e, "bet", snap.chain));
      }
    },
  };
}

let shared: WalletStore | null = null;

/** The site's one store (created on first use, in the browser). */
export function walletStore(): WalletStore {
  shared ??= createWalletStore({
    registry: getWallets(),
    storage: typeof localStorage === "undefined" ? null : localStorage,
  });
  return shared;
}
