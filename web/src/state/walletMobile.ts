// Android Chrome: Solana's Mobile Wallet Adapter lets a phone browser reach
// wallet apps installed on the same phone (it appears in the wallet list as
// "Mobile Wallet Adapter"). Loaded only there, as its own chunk.

import { chainId } from "./wallet";

/** Android Chrome itself (not a wallet's in-app browser, which injects its wallet), on a secure page. */
export function wantsMobileAdapter(ua: string, secure: boolean): boolean {
  return secure && /android/i.test(ua) && /chrome\//i.test(ua) && !/; wv\)/i.test(ua);
}

let registered = false;

export async function registerMobileWallet(cluster: string | undefined): Promise<void> {
  if (registered || typeof window === "undefined") return;
  if (!wantsMobileAdapter(navigator.userAgent, window.isSecureContext)) return;
  registered = true;
  const m = await import("@solana-mobile/wallet-standard-mobile");
  m.registerMwa({
    appIdentity: { name: "Jailbreak", uri: window.location.origin, icon: "/brand/icon-192.png" },
    authorizationCache: m.createDefaultAuthorizationCache(),
    chains: [chainId(cluster) as `${string}:${string}`],
    chainSelector: m.createDefaultChainSelector(),
    onWalletNotFound: m.createDefaultWalletNotFoundHandler(),
  });
}
