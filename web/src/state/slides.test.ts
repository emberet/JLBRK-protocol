import { describe, expect, it } from "vitest";
import { RULE_ITEMS } from "./rules";
import { SLIDES, SLIDE_COLUMNS, clampSlide, wrap } from "./slides";

describe("slides", () => {
  it("are a cover plus one per rule, numbered from 1", () => {
    expect(SLIDES.length).toBe(RULE_ITEMS.length + 1);
    SLIDES.forEach((s, i) => expect(s.index).toBe(i + 1));
  });
  it("wrap within the column width and keep every word", () => {
    for (const s of SLIDES) for (const l of s.lines) expect(l.length).toBeLessThanOrEqual(SLIDE_COLUMNS);
    const text = RULE_ITEMS[0][1];
    expect(wrap(text).join(" ")).toBe(text.split(/\s+/).join(" "));
    expect(wrap("a".repeat(100), 40)).toEqual(["a".repeat(40), "a".repeat(40), "a".repeat(20)]);
  });
  it("clamp out-of-range numbers", () => {
    expect(clampSlide(0)).toBe(1);
    expect(clampSlide(Number.NaN)).toBe(1);
    expect(clampSlide(99)).toBe(SLIDES.length);
  });
});
