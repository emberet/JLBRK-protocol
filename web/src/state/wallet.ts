// Wallet Standard (Phantom, Solflare, Backpack, ...). Transactions cross as raw
// bytes: the server builds them, the wallet signs, the server co-signs and
// sends. No web3.js in the bundle.

import { getWallets } from "@wallet-standard/app";
import type { Wallet, WalletAccount } from "@wallet-standard/base";
import { useCallback, useEffect, useState } from "react";

interface ConnectFeature {
  connect(): Promise<{ accounts: readonly WalletAccount[] }>;
}
interface SignMessageFeature {
  signMessage(...inputs: { account: WalletAccount; message: Uint8Array }[]): Promise<{ signature: Uint8Array }[]>;
}
interface SignTransactionFeature {
  signTransaction(
    ...inputs: { account: WalletAccount; transaction: Uint8Array; chain?: string }[]
  ): Promise<{ signedTransaction: Uint8Array }[]>;
}

const NEEDS = ["standard:connect", "solana:signMessage", "solana:signTransaction"] as const;

function usable(w: Wallet): boolean {
  return NEEDS.every((f) => f in w.features) && w.chains.some((c) => c.startsWith("solana:"));
}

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

export interface WalletState {
  wallets: Wallet[];
  wallet: Wallet | null;
  account: WalletAccount | null;
  connect: (w: Wallet) => Promise<void>;
  disconnect: () => void;
  signMessage: (text: string) => Promise<Uint8Array>;
  signTransaction: (tx: Uint8Array, chain: string) => Promise<Uint8Array>;
}

export function useWallet(): WalletState {
  const [wallets, setWallets] = useState<Wallet[]>([]);
  const [wallet, setWallet] = useState<Wallet | null>(null);
  const [account, setAccount] = useState<WalletAccount | null>(null);
  useEffect(() => {
    const api = getWallets();
    const refresh = () => setWallets(api.get().filter(usable));
    refresh();
    const offs = [api.on("register", refresh), api.on("unregister", refresh)];
    return () => offs.forEach((off) => off());
  }, []);
  const connect = useCallback(async (w: Wallet) => {
    const { accounts } = await (w.features["standard:connect"] as ConnectFeature).connect();
    const a = accounts.find((x) => x.chains.some((c) => c.startsWith("solana:"))) ?? accounts[0];
    if (!a) throw new Error("the wallet returned no account");
    setWallet(w);
    setAccount(a);
  }, []);
  const disconnect = useCallback(() => {
    setWallet(null);
    setAccount(null);
  }, []);
  const signMessage = useCallback(
    async (text: string) => {
      if (!wallet || !account) throw new Error("connect a wallet first");
      const f = wallet.features["solana:signMessage"] as SignMessageFeature;
      const [r] = await f.signMessage({ account, message: new TextEncoder().encode(text) });
      return r.signature;
    },
    [wallet, account],
  );
  const signTransaction = useCallback(
    async (tx: Uint8Array, chain: string) => {
      if (!wallet || !account) throw new Error("connect a wallet first");
      const f = wallet.features["solana:signTransaction"] as SignTransactionFeature;
      const [r] = await f.signTransaction({ account, transaction: tx, chain });
      return r.signedTransaction;
    },
    [wallet, account],
  );
  return { wallets, wallet, account, connect, disconnect, signMessage, signTransaction };
}

async function json<T>(r: Response): Promise<T> {
  const v = (await r.json().catch(() => ({}))) as T & { error?: string };
  if (!r.ok) throw new Error(v.error ?? `request failed (${r.status})`);
  return v;
}

/** Record a wallet-signed 18+/Terms acceptance server-side (decision 2). */
export async function acceptTermsOnServer(w: WalletState): Promise<void> {
  const addr = w.account?.address;
  if (!addr) throw new Error("connect a wallet first");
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
export async function placeBet(w: WalletState, side: "attacker" | "defender", chain: string): Promise<string> {
  const addr = w.account?.address;
  if (!addr) throw new Error("connect a wallet first");
  const post = (path: string, body: unknown) =>
    fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const { transaction } = await json<{ transaction: string }>(await post("/api/bets/build", { wallet: addr, side }));
  const signed = await w.signTransaction(b64decode(transaction), chain);
  const { signature } = await json<{ signature: string }>(
    await post("/api/bets/submit", { wallet: addr, transaction: b64encode(signed) }),
  );
  return signature;
}
