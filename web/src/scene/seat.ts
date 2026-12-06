// What a chair does when the agent meant to sit in it changes. Pure, so the
// choreography is unit-tested; TableScene's Seat plays the result.

export type Occupant = { agentId: string; url: string } | null;
export type SeatAnim = "drop" | "arrive" | "lift" | null;

export type SeatStep =
  /** Nothing to do: the right agent is already seated and settled. */
  | { kind: "none" }
  /** Swap at once (no animation). */
  | { kind: "show"; occ: Occupant }
  /** Seat `occ` arriving on chains (the chair was empty). */
  | { kind: "arrive"; occ: Occupant }
  /** Send the sitter away (`drop` through the floor, or `lift` on chains);
   * `occ` arrives once it has gone. */
  | { kind: "leave"; how: "drop" | "lift"; occ: Occupant }
  /** A departure is already playing: `occ` arrives once it ends. */
  | { kind: "queue"; occ: Occupant };

export function seatStep(shown: Occupant, occ: Occupant, playing: SeatAnim, animate: boolean): SeatStep {
  if (!animate) return shown?.agentId === occ?.agentId ? { kind: "none" } : { kind: "show", occ };
  // While someone is going down or up, whoever is meant to sit next waits
  // for it to finish, even the same agent coming back (a hand-off loser keeps
  // its identity, so it is seated again right after it drops). Skipping that
  // left the chair empty for the whole next match.
  if (playing === "drop" || playing === "lift") return { kind: "queue", occ };
  if (shown?.agentId === occ?.agentId) return { kind: "none" };
  if (shown) return { kind: "leave", how: occ ? "lift" : "drop", occ };
  return occ ? { kind: "arrive", occ } : { kind: "none" };
}
