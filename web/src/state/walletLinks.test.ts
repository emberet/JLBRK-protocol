import { describe, expect, it } from "vitest";
import { blockedReason, deepLinks, platform } from "./walletLinks";
import { wantsMobileAdapter } from "./walletMobile";

describe("walletLinks", () => {
  it("encodes both the page and the ref in each wallet's link", () => {
    const [phantom, solflare, backpack] = deepLinks("https://jlbrk.com/live?x=1&y=2", "https://jlbrk.com");
    expect(phantom.href).toBe("https://phantom.com/ul/browse/https%3A%2F%2Fjlbrk.com%2Flive%3Fx%3D1%26y%3D2?ref=https%3A%2F%2Fjlbrk.com");
    expect(solflare.href).toBe("https://solflare.com/ul/v1/browse/https%3A%2F%2Fjlbrk.com%2Flive%3Fx%3D1%26y%3D2?ref=https%3A%2F%2Fjlbrk.com");
    expect(backpack.href).toBe("https://backpack.app/ul/v1/browse/https%3A%2F%2Fjlbrk.com%2Flive%3Fx%3D1%26y%3D2?ref=https%3A%2F%2Fjlbrk.com");
  });

  it("tells phones from desktops, including iPadOS", () => {
    expect(platform("Mozilla/5.0 (Linux; Android 14; Pixel 8) Chrome/131.0 Mobile")).toBe("android");
    expect(platform("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)")).toBe("ios");
    expect(platform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", 5)).toBe("ios");
    expect(platform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", 0)).toBe("desktop");
  });

  it("explains pages where wallets cannot connect", () => {
    expect(blockedReason({ protocol: "https:", hostname: "jlbrk.com", framed: false })).toBeNull();
    expect(blockedReason({ protocol: "http:", hostname: "localhost", framed: false })).toBeNull();
    expect(blockedReason({ protocol: "http:", hostname: "jlbrk.com", framed: false })).toMatch(/https/);
    expect(blockedReason({ protocol: "https:", hostname: "jlbrk.com", framed: true })).toMatch(/embedded/);
  });

  it("loads the Android adapter only in Android Chrome itself, on a secure page", () => {
    const chrome = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/131.0 Mobile Safari/537.36";
    const webview = "Mozilla/5.0 (Linux; Android 14; Pixel 8; wv) AppleWebKit/537.36 Chrome/131.0 Mobile Safari/537.36";
    expect(wantsMobileAdapter(chrome, true)).toBe(true);
    expect(wantsMobileAdapter(chrome, false)).toBe(false);
    expect(wantsMobileAdapter(webview, true)).toBe(false);
    expect(wantsMobileAdapter("Mozilla/5.0 (iPhone)", true)).toBe(false);
  });
});
