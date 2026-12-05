import { describe, expect, it } from "vitest";
import { type Focus, atTable, inRoom, parseRoute, pathFor } from "./routes";

const ALL: Focus[] = [
  { kind: "landing" },
  { kind: "live" },
  { kind: "wager" },
  { kind: "transcript" },
  { kind: "ledger" },
  { kind: "history" },
  { kind: "tower" },
  { kind: "agent", id: "atk_seed_0002" },
  { kind: "rules", slide: 1 },
  { kind: "rules", slide: 4 },
  { kind: "terms" },
  { kind: "systems" },
  { kind: "stadium-full" },
];

describe("routes", () => {
  it("round-trips every focus", () => {
    for (const f of ALL) expect(parseRoute(pathFor(f)).focus).toEqual(f);
  });
  it("redirects the old leaderboard path to the Tower", () => {
    expect(parseRoute("/leaderboard")).toEqual({ focus: { kind: "tower" }, redirect: "/tower" });
  });
  it("sends unknown or malformed paths to the landing", () => {
    expect(parseRoute("/nope").focus).toEqual({ kind: "landing" });
    expect(parseRoute("/tower/agent/%3Cscript%3E").focus).toEqual({ kind: "landing" });
    expect(parseRoute("/live/").focus).toEqual({ kind: "live" });
  });
  it("clamps slide numbers", () => {
    expect(parseRoute("/rules/0").focus).toEqual({ kind: "rules", slide: 1 });
    expect(parseRoute("/rules/999").focus.kind).toBe("rules");
  });
  it("knows which routes are in the room and at the table", () => {
    expect(inRoom({ kind: "history" })).toBe(true);
    expect(inRoom({ kind: "systems" })).toBe(false);
    expect(atTable({ kind: "wager" })).toBe(true);
    expect(atTable({ kind: "tower" })).toBe(false);
  });
});
