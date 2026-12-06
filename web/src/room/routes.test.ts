import { describe, expect, it } from "vitest";
import { type Focus, atTable, inRoom, parseRoute, pathFor } from "./routes";

const ALL: Focus[] = [
  { kind: "landing" },
  { kind: "live" },
  { kind: "wager" },
  { kind: "transcript" },
  { kind: "ledger" },
  { kind: "history" },
  { kind: "records" },
  { kind: "rules", slide: 1 },
  { kind: "rules", slide: 4 },
  { kind: "terms" },
  { kind: "source", doc: null },
  { kind: "source", doc: "verify" },
  { kind: "systems" },
  { kind: "stadium-full" },
];

describe("routes", () => {
  it("round-trips every focus", () => {
    for (const f of ALL) expect(parseRoute(pathFor(f)).focus).toEqual(f);
  });
  it("sends old Tower links to the records", () => {
    expect(parseRoute("/tower")).toEqual({ focus: { kind: "records" }, redirect: "/leaderboard" });
    expect(parseRoute("/tower/agent/atk_seed_0002")).toEqual({ focus: { kind: "records" }, redirect: "/leaderboard" });
  });
  it("opens documents, ignoring a query or an anchor", () => {
    expect(parseRoute("/source/architecture#keys-and-money").focus).toEqual({ kind: "source", doc: "architecture" });
    expect(parseRoute("/source?x=1").focus).toEqual({ kind: "source", doc: null });
    expect(parseRoute("/source/../etc").focus).toEqual({ kind: "landing" });
    expect(inRoom({ kind: "source", doc: null })).toBe(false);
  });
  it("sends unknown or malformed paths to the landing", () => {
    expect(parseRoute("/nope").focus).toEqual({ kind: "landing" });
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
    expect(atTable({ kind: "records" })).toBe(false);
  });
});
