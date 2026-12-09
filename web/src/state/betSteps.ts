// What the wager slip asks of the visitor next. Pure, so every state is tested.

import { BETTING_OFF_NOTICE } from "./bettingCopy";

export type BetStep =
  /** Betting is off on this site: connect only, never a signature. */
  | "display_only"
  | "age"
  | "terms_page"
  | "connect"
  /** The connected wallet cannot sign what an entry needs. */
  | "cannot_sign"
  | "sign_terms"
  | "wait_window"
  /** This match takes no entries (the site's betting is on). */
  | "epoch_display_only"
  | "ready";

export interface BetInputs {
  /** `betting_enabled` from the public config (undefined while it loads). */
  bettingEnabled: boolean | undefined;
  ageOk: boolean | null;
  tosAccepted: boolean;
  connected: boolean;
  canSign: boolean;
  /** The server holds this wallet's signed Terms acceptance. */
  signed: boolean;
  windowOpen: boolean;
  epochBetting: boolean;
}

export function betStep(i: BetInputs): BetStep {
  if (i.bettingEnabled !== true) return "display_only";
  if (i.ageOk !== true) return "age";
  if (!i.tosAccepted) return "terms_page";
  if (!i.connected) return "connect";
  if (!i.canSign) return "cannot_sign";
  // The Terms can be signed any time, before the betting window opens.
  if (!i.signed) return "sign_terms";
  if (!i.windowOpen) return "wait_window";
  if (!i.epochBetting) return "epoch_display_only";
  return "ready";
}

export const STEP_TEXT: Record<BetStep, string> = {
  display_only: `${BETTING_OFF_NOTICE} You can connect a wallet to show your address; this site will not ask it to sign anything.`,
  age: "Wallets and entries are for adults (18+).",
  terms_page: "Read and accept the current Terms first.",
  connect: "Connect a wallet to enter.",
  cannot_sign: "This wallet can connect but cannot sign an entry. Try Phantom, Solflare or Backpack.",
  sign_terms: "Sign the Terms acceptance with this wallet (a message, not a transaction: no fee).",
  wait_window: "Entries open for 45 seconds before each match.",
  epoch_display_only: "Display-only match: no entries this round.",
  ready: "",
};

/** The fix for a server error code, when the slip can offer one. */
export function fixFor(code: string | null): "buy" | "sol" | "terms" | null {
  if (code === "no_token_account" || code === "insufficient_tokens") return "buy";
  if (code === "insufficient_sol") return "sol";
  if (code === "terms_needed") return "terms";
  return null;
}
