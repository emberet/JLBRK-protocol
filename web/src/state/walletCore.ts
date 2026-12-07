// Pure helpers for the wallet connection (no React, no DOM): which wallets to
// list, which account to use, and plain sentences for wallet errors.

import type { Wallet, WalletAccount } from "@wallet-standard/base";

/** Wallets shown first, in this order, after the one the visitor used last. */
export const PREFERRED = ["Phantom", "Solflare", "Backpack"];

/** Any wallet that can connect and speaks Solana is listed. */
export function listable(w: Wallet): boolean {
  return "standard:connect" in w.features && w.chains.some((c) => c.startsWith("solana:"));
}

/** Entering needs the wallet to sign a transaction without sending it. */
export function canSignTransaction(w: Wallet): boolean {
  return "solana:signTransaction" in w.features;
}

/** The Terms acceptance is a signed message. */
export function canSignMessage(w: Wallet): boolean {
  return "solana:signMessage" in w.features;
}

/** "Connect only": the wallet can show its address but cannot enter. */
export function connectOnly(w: Wallet): boolean {
  return !canSignTransaction(w) || !canSignMessage(w);
}

/** Does the wallet say it works on this chain (e.g. "solana:devnet")? */
export function onChain(w: Wallet, chain: string): boolean {
  return w.chains.includes(chain as `${string}:${string}`);
}

/** The account to use: one on `chain`, else any Solana account, else the first. */
export function pickAccount(accounts: readonly WalletAccount[], chain?: string): WalletAccount | null {
  return (
    (chain ? accounts.find((a) => a.chains.includes(chain as `${string}:${string}`)) : undefined) ??
    accounts.find((a) => a.chains.some((c) => c.startsWith("solana:"))) ??
    accounts[0] ??
    null
  );
}

/** Remembered wallet first, then Phantom, Solflare, Backpack, then the rest by name. */
export function sortWallets(ws: readonly Wallet[], remembered: string | null): Wallet[] {
  const rank = (w: Wallet) => {
    if (remembered && w.name === remembered) return -1;
    const i = PREFERRED.indexOf(w.name);
    return i === -1 ? PREFERRED.length : i;
  };
  return [...ws].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

export function shortAddress(a: string): string {
  return a.length > 10 ? `${a.slice(0, 4)}…${a.slice(-4)}` : a;
}

export function networkName(chain: string): string {
  return chain.replace(/^solana:/, "");
}

export type WalletStep = "connect" | "terms" | "bet" | "restore";

/** A wallet error as a sentence a visitor can act on. */
export function friendlyError(e: unknown, step: WalletStep, chain = "solana:devnet"): string {
  const err = e as { code?: unknown; message?: unknown; name?: unknown } | null;
  const code = err?.code;
  const msg = String(err?.message ?? e ?? "").trim();
  const lower = msg.toLowerCase();
  if (code === 4001 || /reject|cancel|denied|declined|closed the|user abort/.test(lower)) {
    return step === "connect" ? "You cancelled the connection in your wallet." : "You cancelled in your wallet. Nothing was signed.";
  }
  if (/locked|unlock/.test(lower)) return "Your wallet is locked. Unlock it and try again.";
  if (/timed? ?out|timeout/.test(lower)) return "Your wallet did not answer. Open it and try again.";
  if (/chain|network|cluster/.test(lower) && !/signing is off/.test(lower)) {
    return `Your wallet is on another network. Switch your wallet to ${networkName(chain)} and try again.`;
  }
  if (code === -32601 || /not supported|unsupported|not implemented|method not found/.test(lower)) {
    return step === "terms"
      ? "This wallet cannot sign messages, so it cannot sign the Terms. Try Phantom, Solflare or Backpack."
      : "This wallet cannot do that. Try Phantom, Solflare or Backpack.";
  }
  return msg || "Something went wrong in the wallet.";
}
