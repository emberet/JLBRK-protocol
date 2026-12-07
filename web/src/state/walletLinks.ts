// Where a visitor without a wallet in this browser can get one, and how a
// phone opens this page inside a wallet app's own browser (where the wallet is
// injected). Pure: everything it needs is passed in.

export type Platform = "android" | "ios" | "desktop";

export function platform(ua: string, maxTouchPoints = 0): Platform {
  if (/android/i.test(ua)) return "android";
  if (/iphone|ipad|ipod/i.test(ua)) return "ios";
  // iPadOS reports a Mac user agent; touch gives it away.
  if (/macintosh/i.test(ua) && maxTouchPoints > 1) return "ios";
  return "desktop";
}

export interface Link {
  name: string;
  href: string;
}

const enc = encodeURIComponent;

/** "Open in …" links: each wallet's universal link to its in-app browser. */
export function deepLinks(url: string, ref: string): Link[] {
  return [
    { name: "Phantom", href: `https://phantom.com/ul/browse/${enc(url)}?ref=${enc(ref)}` },
    { name: "Solflare", href: `https://solflare.com/ul/v1/browse/${enc(url)}?ref=${enc(ref)}` },
    { name: "Backpack", href: `https://backpack.app/ul/v1/browse/${enc(url)}?ref=${enc(ref)}` },
  ];
}

export const INSTALL_LINKS: Link[] = [
  { name: "Phantom", href: "https://phantom.com/download" },
  { name: "Solflare", href: "https://solflare.com/download" },
  { name: "Backpack", href: "https://backpack.app/downloads" },
];

/** Why wallets cannot connect on this page at all, if they cannot. */
export function blockedReason(p: { protocol: string; hostname: string; framed: boolean }): string | null {
  if (p.framed) return "Wallets do not work inside an embedded page. Open jlbrk.com directly.";
  const local = p.hostname === "localhost" || p.hostname === "127.0.0.1" || p.hostname === "[::1]";
  if (p.protocol !== "https:" && !local) return "Wallets only connect on a secure (https) page.";
  return null;
}

/** This page as seen by the browser (for the components). */
export function here(): { url: string; ref: string; framed: boolean; protocol: string; hostname: string; platform: Platform } {
  let framed = false;
  try {
    framed = window.self !== window.top;
  } catch {
    framed = true;
  }
  return {
    url: window.location.href,
    ref: window.location.origin,
    framed,
    protocol: window.location.protocol,
    hostname: window.location.hostname,
    platform: platform(navigator.userAgent, navigator.maxTouchPoints ?? 0),
  };
}
