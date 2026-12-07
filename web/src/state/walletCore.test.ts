import type { Wallet, WalletAccount } from "@wallet-standard/base";
import { describe, expect, it } from "vitest";
import { connectOnly, friendlyError, listable, pickAccount, sameBytes, shortAddress, sortWallets } from "./walletCore";

const wallet = (name: string, features: string[], chains = ["solana:devnet"]): Wallet =>
  ({ name, version: "1.0.0", icon: "data:image/svg+xml;base64,", chains, accounts: [], features: Object.fromEntries(features.map((f) => [f, {}])) }) as unknown as Wallet;
const acct = (address: string, chains: string[]): WalletAccount => ({ address, publicKey: new Uint8Array(), chains, features: [] }) as unknown as WalletAccount;

describe("walletCore", () => {
  it("lists any Solana wallet that can connect and tags connect-only ones", () => {
    const full = wallet("Phantom", ["standard:connect", "solana:signMessage", "solana:signTransaction"]);
    const mwa = wallet("Mobile Wallet Adapter", ["standard:connect", "solana:signMessage", "solana:signAndSendTransaction"]);
    expect(listable(full) && listable(mwa)).toBe(true);
    expect(listable(wallet("EVM", ["standard:connect"], ["eip155:1"]))).toBe(false);
    expect(listable(wallet("NoConnect", ["solana:signMessage"]))).toBe(false);
    expect(connectOnly(full)).toBe(false);
    expect(connectOnly(mwa)).toBe(true);
  });

  it("sorts the remembered wallet first, then Phantom, Solflare, Backpack, then by name", () => {
    const ws = ["Zeta", "Backpack", "Alpha", "Solflare", "Phantom"].map((n) => wallet(n, ["standard:connect"]));
    expect(sortWallets(ws, null).map((w) => w.name)).toEqual(["Phantom", "Solflare", "Backpack", "Alpha", "Zeta"]);
    expect(sortWallets(ws, "Zeta").map((w) => w.name)[0]).toBe("Zeta");
  });

  it("picks the account on the site's chain", () => {
    const a = [acct("evm", ["eip155:1"]), acct("main", ["solana:mainnet"]), acct("dev", ["solana:devnet"])];
    expect(pickAccount(a, "solana:devnet")?.address).toBe("dev");
    expect(pickAccount(a.slice(0, 2), "solana:devnet")?.address).toBe("main");
    expect(pickAccount([], "solana:devnet")).toBeNull();
  });

  it("turns wallet errors into sentences", () => {
    expect(friendlyError({ code: 4001, message: "x" }, "connect")).toMatch(/cancelled the connection/);
    expect(friendlyError(new Error("User rejected the request."), "bet")).toMatch(/Nothing was signed/);
    expect(friendlyError(new Error("Wallet is locked"), "bet")).toMatch(/Unlock it/);
    expect(friendlyError(new Error("Request timed out"), "connect")).toMatch(/did not answer/);
    expect(friendlyError(new Error("wrong network"), "bet", "solana:devnet")).toBe(
      "Your wallet is on another network. Switch your wallet to devnet and try again.",
    );
    expect(friendlyError({ code: -32601, message: "Method not found" }, "terms")).toMatch(/cannot sign messages/);
    expect(friendlyError(new Error("odd"), "bet")).toBe("odd");
  });

  it("compares bytes and shortens addresses", () => {
    expect(sameBytes(new Uint8Array([1, 2]), new Uint8Array([1, 2]))).toBe(true);
    expect(sameBytes(new Uint8Array([1, 2]), new Uint8Array([1, 3]))).toBe(false);
    expect(sameBytes(new Uint8Array([1]), new Uint8Array([1, 2]))).toBe(false);
    expect(shortAddress("ABCDEFGHIJKLMNOP")).toBe("ABCD…MNOP");
  });
});
