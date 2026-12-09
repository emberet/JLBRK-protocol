// Pure helpers for the token's contract address and buy link (no React, no
// DOM). Both come from /api/config/public; an empty or unsafe value means
// the site shows nothing for it.

import type { PublicConfig } from "./feed";
import { shortAddress } from "./walletCore";

type TokenSource = Pick<PublicConfig, "token"> | null | undefined;

/** The token's mint address, or null while the config is loading or no mint is set. */
export function tokenMint(cfg: TokenSource): string | null {
  const mint = cfg?.token?.mint?.trim() ?? "";
  return mint === "" ? null : mint;
}

/** The mint shortened for tight spaces (e.g. "AbCd…WxYz"), or null with no mint. */
export function shortMint(cfg: TokenSource): string | null {
  const mint = tokenMint(cfg);
  return mint === null ? null : shortAddress(mint);
}

/** The link to get the token, only if it is an https URL; otherwise null. */
export function buyUrl(cfg: TokenSource): string | null {
  const raw = cfg?.token?.buy_url?.trim() ?? "";
  if (raw === "") return null;
  try {
    const u = new URL(raw);
    return u.protocol === "https:" && u.hostname !== "" ? u.href : null;
  } catch {
    return null;
  }
}
