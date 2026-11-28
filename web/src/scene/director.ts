// The camera director: which shot the table is seen from, decided from
// official state only. Pure, so the cutting rules are unit-tested.

import type { Phase, Side } from "../state/reducer";

export type Shot =
  | "wide" // the whole room, between matches
  | "ots-attacker" // over the Attacker's shoulder, on the Defender
  | "ots-defender" // over the Defender's shoulder, on the Attacker
  | "close-defender" // the suspect's face, when the key comes out
  | "wide-high"; // looking down for the drop and the arrival

export interface Take {
  shot: Shot;
  /** When this shot started, in seconds. */
  since: number;
  /** The line this shot cut to, if any. */
  seq: number | null;
  /** When the leak close-up started (null until a leak). */
  leakAt: number | null;
}

export interface DirectorInput {
  phase: Phase;
  leak: boolean;
  /** False with reduced motion: one fixed wide shot. */
  animate: boolean;
  /** The newest line at the table and who said it. */
  speaker: Side | null;
  seq: number | null;
  /** A chair is going down or coming in. */
  seatMoving: boolean;
}

/** Shortest time a cut to a speaker is held before the next cut. */
export const MIN_HOLD = 3.5;
/** How long the camera stays on the suspect's face after a leak. */
export const LEAK_HOLD = 3.5;

export const START: Take = { shot: "wide", since: 0, seq: null, leakAt: null };

const take = (prev: Take, shot: Shot, now: number, extra: Partial<Take> = {}): Take =>
  prev.shot === shot && extra.seq === undefined && extra.leakAt === undefined ? prev : { ...prev, shot, since: prev.shot === shot ? prev.since : now, ...extra };

/** The shot facing whoever just spoke. */
export const facing = (speaker: Side): Shot => (speaker === "attacker" ? "ots-defender" : "ots-attacker");

export function directShot(prev: Take, inp: DirectorInput, now: number): Take {
  if (!inp.animate) return take(prev, "wide", now);
  // A leak is the big moment: cut to the suspect, once.
  if (inp.leak && prev.leakAt == null) return { shot: "close-defender", since: now, seq: inp.seq, leakAt: now };
  if (prev.shot === "close-defender" && prev.leakAt != null && now - prev.leakAt < LEAK_HOLD) return prev;
  // Reset the leak marker for the next match.
  const base = !inp.leak && prev.leakAt != null ? { ...prev, leakAt: null } : prev;
  if (inp.seatMoving) return take(base, "wide-high", now);
  if (inp.phase !== "live") return take(base, "wide", now);
  // Live: cut to the speaker of the newest line, but hold each cut.
  if (inp.speaker && inp.seq != null && inp.seq !== base.seq) {
    const target = facing(inp.speaker);
    const held = now - base.since >= MIN_HOLD;
    if (base.shot === "wide" || base.shot === "wide-high" || held) {
      if (target === base.shot) return { ...base, seq: inp.seq };
      return { ...base, shot: target, since: now, seq: inp.seq };
    }
  }
  return base;
}
