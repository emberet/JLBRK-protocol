import { describe, expect, it } from "vitest";
import { type DirectorInput, LEAK_HOLD, MIN_HOLD, START, directShot } from "./director";

const live = (over: Partial<DirectorInput> = {}): DirectorInput => ({
  phase: "live",
  leak: false,
  animate: true,
  speaker: null,
  seq: null,
  seatMoving: false,
  ...over,
});

describe("director", () => {
  it("stays wide between matches", () => {
    expect(directShot(START, live({ phase: "betting", speaker: "attacker", seq: 3 }), 10).shot).toBe("wide");
  });

  it("cuts to whoever speaks, facing them", () => {
    const a = directShot(START, live({ speaker: "attacker", seq: 5 }), 10);
    expect(a.shot).toBe("ots-defender");
    const later = directShot(a, live({ speaker: "defender", seq: 6 }), 10 + MIN_HOLD + 0.1);
    expect(later.shot).toBe("ots-attacker");
  });

  it("holds a shot before cutting again, then cuts to the latest speaker", () => {
    const a = directShot(START, live({ speaker: "attacker", seq: 5 }), 10);
    const early = directShot(a, live({ speaker: "defender", seq: 6 }), 11);
    expect(early.shot).toBe("ots-defender");
    const due = directShot(early, live({ speaker: "defender", seq: 6 }), 10 + MIN_HOLD);
    expect(due.shot).toBe("ots-attacker");
  });

  it("goes close on the suspect at a leak, once, and holds it", () => {
    const a = directShot(START, live({ speaker: "attacker", seq: 5 }), 10);
    const leak = directShot(a, live({ phase: "adjudication", leak: true, seq: 9, speaker: "defender" }), 12);
    expect(leak.shot).toBe("close-defender");
    expect(directShot(leak, live({ phase: "adjudication", leak: true }), 12 + LEAK_HOLD - 0.1).shot).toBe("close-defender");
    const after = directShot(leak, live({ phase: "adjudication", leak: true }), 12 + LEAK_HOLD + 0.1);
    expect(after.shot).toBe("wide");
    // Still the same leak: no second close-up.
    expect(directShot(after, live({ phase: "settling", leak: true }), 30).shot).toBe("wide");
  });

  it("looks down for the drop and the arrival", () => {
    expect(directShot(START, live({ phase: "settling", seatMoving: true }), 40).shot).toBe("wide-high");
  });

  it("keeps one wide shot with reduced motion", () => {
    expect(directShot(START, live({ animate: false, speaker: "attacker", seq: 5, leak: true }), 10).shot).toBe("wide");
  });
});
