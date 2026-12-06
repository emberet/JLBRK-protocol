import { describe, expect, it } from "vitest";
import { type Occupant, type SeatAnim, seatStep } from "./seat";

const a: Occupant = { agentId: "def_hof_0001", url: "/models/pool/033-franky.vrm" };
const b: Occupant = { agentId: "def_chal_0007", url: "/models/pool/044-zombie.vrm" };

/** Play a sequence of occupants through the seat, as Seat does. */
function play(events: (Occupant | "drop-ends")[]): Occupant {
  let shown: Occupant = null;
  let playing: SeatAnim = null;
  let queued: Occupant | undefined;
  for (const e of events) {
    if (e === "drop-ends") {
      // The drop (or lift) finishes: the chair empties, then whoever is queued arrives.
      playing = null;
      shown = null;
      if (queued) {
        shown = queued;
        playing = "arrive";
      }
      queued = undefined;
      continue;
    }
    const step = seatStep(shown, e, playing, true);
    if (step.kind === "queue") queued = step.occ;
    if (step.kind === "leave") {
      queued = step.occ;
      playing = step.how;
    }
    if (step.kind === "arrive") {
      shown = step.occ;
      playing = "arrive";
    }
    if (step.kind === "show") shown = step.occ;
  }
  return shown;
}

describe("a seat's choreography", () => {
  it("brings back a loser who keeps its seat, even if it returns mid-drop", () => {
    // Scored: the loser's seat empties (it drops); its rewritten self is
    // seated again before the drop ends. The chair must not stay empty.
    expect(play([a, null, a, "drop-ends"])).toEqual(a);
  });

  it("seats a challenger after the loser has gone", () => {
    expect(play([a, null, b, "drop-ends"])).toEqual(b);
    expect(play([a, null, "drop-ends", b])).toEqual(b);
  });

  it("lifts out someone not in the next match and seats the newcomer", () => {
    expect(seatStep(a, b, null, true)).toEqual({ kind: "leave", how: "lift", occ: b });
    expect(play([a, b, "drop-ends"])).toEqual(b);
  });

  it("does nothing when the right agent is already settled", () => {
    expect(seatStep(a, a, null, true)).toEqual({ kind: "none" });
    expect(seatStep(a, a, "arrive", true)).toEqual({ kind: "none" });
  });

  it("swaps at once with motion reduced", () => {
    expect(seatStep(a, b, "drop", false)).toEqual({ kind: "show", occ: b });
    expect(seatStep(a, a, null, false)).toEqual({ kind: "none" });
  });
});
