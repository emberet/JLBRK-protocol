import { describe, expect, it } from "vitest";
import {
  BETTING_OFF_NOTICE,
  RULES_BETTING_LATER,
  abortCaption,
  abortedSays,
  bettingCaption,
  handoffNoContest,
  noContestSub,
  phaseLabel,
  wagerCountdown,
} from "./bettingCopy";
import { BETTING_RULE_TITLES, FIRST_BETTING_RULE, RULE_ITEMS } from "./rules";
import { SLIDES } from "./slides";

const REFUND = /refund|escrow/i;

describe("betting open: today's words", () => {
  it("names the phases as before", () => {
    expect(phaseLabel("betting", true, true)).toBe("Wagers open");
    expect(phaseLabel("betting", true, false)).toBe("Wagers open");
    expect(phaseLabel("aborted", true, true)).toBe("Aborted — escrow refunded");
    expect(phaseLabel("live", true, true)).toBe("Live");
    expect(phaseLabel("lock_in", true, true)).toBe("Lock-in");
    expect(phaseLabel("something_new", true, true)).toBe("something_new");
  });

  it("counts down the betting window", () => {
    expect(bettingCaption(true, "0:42")).toEqual({ title: "Wagers open", sub: "Betting closes in 0:42" });
    expect(wagerCountdown("betting", true)).toBe(true);
    expect(wagerCountdown("live", true)).toBe(false);
  });

  it("promises refunds only for a match that took entries", () => {
    expect(abortCaption(true)).toEqual({ title: "Epoch aborted", sub: "Every escrow is refunded in full." });
    expect(noContestSub("handler_inactive", true)).toBe("The handler stopped answering. Every escrow is refunded in full.");
    expect(noContestSub("attacker_inactive", true)).toBe("The interrogators stopped playing. Every escrow is refunded in full.");
    expect(abortedSays(false, true)).toBe("The epoch was aborted; every escrow was refunded.");
    expect(abortedSays(true, true)).toBe("Too little play to judge; every escrow was refunded.");
    expect(handoffNoContest(true)).toMatch(/no contest and every entry is refunded\.$/);
  });
});

describe("betting off: watch-only", () => {
  it("calls the betting window the next match", () => {
    expect(phaseLabel("betting", false, false)).toBe("Next match");
    expect(bettingCaption(false, "0:42")).toEqual({ title: "Next match", sub: "Next match in 0:42" });
    expect(phaseLabel("live", false, false)).toBe("Live");
  });

  it("never counts down or pulses the Wager tab", () => {
    for (const phase of ["betting", "lock_in", "live", "idle"]) expect(wagerCountdown(phase, false)).toBe(false);
  });

  it("never mentions refunds when nothing was escrowed", () => {
    expect(phaseLabel("aborted", false, false)).toBe("Aborted");
    // Per-match data wins in the live view: a match without betting is not refunded.
    expect(phaseLabel("aborted", true, false)).toBe("Aborted");
    expect(abortCaption(false)).toEqual({ title: "Epoch aborted", sub: null });
    expect(noContestSub("handler_inactive", false)).toBe("The handler stopped answering.");
    expect(noContestSub("attacker_inactive", false)).toBe("The interrogators stopped playing.");
    expect(abortedSays(false, false)).toBe("The epoch was aborted.");
    expect(abortedSays(true, false)).toBe("Too little play to judge; no contest.");
    expect(handoffNoContest(false)).toMatch(/the match is no contest\.$/);
    for (const text of [noContestSub("x", false), abortedSays(false, false), abortedSays(true, false), handoffNoContest(false)]) {
      expect(text).not.toMatch(REFUND);
    }
  });

  it("has the agreed notices", () => {
    expect(BETTING_OFF_NOTICE).toBe("Betting isn't open yet. Matches are live now; entries open once the arena's betting goes live.");
    expect(RULES_BETTING_LATER).toBe("Betting opens later; these rules apply from then.");
  });
});

describe("betting rules", () => {
  it("flags the entry, escrow and prize rules, in the list and on the slides", () => {
    for (const t of BETTING_RULE_TITLES) expect(RULE_ITEMS.some(([title]) => title === t)).toBe(true);
    expect(FIRST_BETTING_RULE).toBeGreaterThan(0);
    expect(RULE_ITEMS[FIRST_BETTING_RULE][0]).toBe("One $1 entry");
    expect(SLIDES.filter((s) => s.betting).map((s) => s.index)).toEqual(
      RULE_ITEMS.flatMap(([t], i) => (BETTING_RULE_TITLES.has(t) ? [i + 2] : [])),
    );
    expect(SLIDES[0].betting).toBeFalsy();
  });
});
