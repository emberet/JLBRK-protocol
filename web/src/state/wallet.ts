// Wallet Standard (Phantom, Solflare, Backpack, Android's Mobile Wallet
// Adapter, ...). Transactions cross as raw bytes: the server builds them, the
// wallet signs, the server co-signs and sends. No web3.js in the bundle.
//
// The connection itself lives in one store for the whole site
// (walletStore.ts); this file is the React view of it and the calls to the
// server that use it.

import type { Wallet, WalletAccount } from "@wallet-standard/base";
import { useSyncExternalStore } from "react";
import { type WalletSnapshot, type WalletStore, walletStore } from "./walletStore";

export function b64encode(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s);
}

export function b64decode(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function chainId(cluster: string | undefined): string {
  return cluster === "mainnet-beta" ? "solana:mainnet" : cluster === "localnet" ? "solana:localnet" : "solana:devnet";
}

export interface WalletState extends WalletSnapshot {
  connect: (w: Wallet) => Promise<void>;
  disconnect: () => Promise<void>;
  signMessage: (text: string) => Promise<Uint8Array>;
  signTransaction: (tx: Uint8Array) => Promise<Uint8Array>;
}

export function useWallet(store: WalletStore = walletStore()): WalletState {
  const snap = useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
  return {
    ...snap,
    connect: store.connect,
    disconnect: store.disconnect,
    signMessage: store.signMessage,
    signTransaction: store.signTransaction,
  };
}

/** A server refusal: `code` (when given) names the fix, e.g. "insufficient_tokens". */
export class ApiError extends Error {
  constructor(
    message: string,
    readonly code: string | null,
  ) {
    super(message);
  }
}

async function json<T>(r: Response): Promise<T> {
  const v = (await r.json().catch(() => ({}))) as T & { error?: string; code?: string };
  if (!r.ok) throw new ApiError(v.error ?? `request failed (${r.status})`, v.code ?? null);
  return v;
}

function address(w: { account: WalletAccount | null }): string {
  const a = w.account?.address;
  if (!a) throw new Error("Connect a wallet first.");
  return a;
}

/** Record a wallet-signed 18+/Terms acceptance server-side (decision 2). */
export async function acceptTermsOnServer(w: WalletState): Promise<void> {
  const addr = address(w);
  const { message } = await json<{ message: string }>(await fetch(`/api/compliance/message/${addr}`));
  const sig = await w.signMessage(message);
  await json(
    await fetch("/api/compliance/accept", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ wallet: addr, message, signature: b64encode(sig) }),
    }),
  );
}

export async function serverAccepted(addr: string): Promise<boolean> {
  const v = await json<{ accepted: boolean }>(await fetch(`/api/compliance/${addr}`));
  return v.accepted;
}

/** One fixed $1 entry: built on the server, signed in the wallet, co-signed and sent on the server. */
export async function placeBet(w: WalletState, side: "attacker" | "defender"): Promise<string> {
  const addr = address(w);
  const post = (path: string, body: unknown) =>
    fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const { transaction } = await json<{ transaction: string }>(await post("/api/bets/build", { wallet: addr, side }));
  const signed = await w.signTransaction(b64decode(transaction));
  const { signature } = await json<{ signature: string }>(
    await post("/api/bets/submit", { wallet: addr, transaction: b64encode(signed) }),
  );
  return signature;
}
