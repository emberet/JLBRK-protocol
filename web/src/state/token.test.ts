import { describe, expect, it } from "vitest";
import { buyUrl, shortMint, tokenMint } from "./token";

const MINT = "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU";
const cfg = (mint: string, buy_url = "") => ({ token: { mint, buy_url } });

describe("token", () => {
  it("reads the mint from the config", () => {
    expect(tokenMint(cfg(MINT))).toBe(MINT);
    expect(tokenMint(cfg(`  ${MINT}\n`))).toBe(MINT);
  });

  it("has no mint while the config loads or when none is set", () => {
    expect(tokenMint(null)).toBeNull();
    expect(tokenMint(undefined)).toBeNull();
    expect(tokenMint(cfg(""))).toBeNull();
    expect(tokenMint(cfg("   "))).toBeNull();
    expect(shortMint(null)).toBeNull();
    expect(shortMint(cfg(""))).toBeNull();
  });

  it("shortens the mint for the footer", () => {
    expect(shortMint(cfg(MINT))).toBe("7xKX…gAsU");
  });

  it("keeps only https buy links", () => {
    expect(buyUrl(cfg(MINT, "https://pump.fun/coin/abc"))).toBe("https://pump.fun/coin/abc");
    expect(buyUrl(cfg(MINT, " https://jup.ag/swap?x=1 "))).toBe("https://jup.ag/swap?x=1");
    expect(buyUrl(cfg(MINT, ""))).toBeNull();
    expect(buyUrl(cfg(MINT, "http://pump.fun/coin/abc"))).toBeNull();
    expect(buyUrl(cfg(MINT, "javascript:alert(1)"))).toBeNull();
    expect(buyUrl(cfg(MINT, "//pump.fun/coin/abc"))).toBeNull();
    expect(buyUrl(cfg(MINT, "not a url"))).toBeNull();
    expect(buyUrl(null)).toBeNull();
  });

  it("offers the buy link even before a mint is set", () => {
    expect(buyUrl(cfg("", "https://pump.fun/"))).toBe("https://pump.fun/");
  });
});
