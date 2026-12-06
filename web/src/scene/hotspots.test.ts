import { describe, expect, it } from "vitest";
import { parseRoute } from "../room/routes";
import { HOTSPOTS, HOTSPOT_BY_ID, angles, hotspotFor, poseInsideRoom, poseWithinOrbit } from "./hotspots";

describe("hotspots", () => {
  it("have unique ids", () => {
    expect(new Set(HOTSPOTS.map((h) => h.id)).size).toBe(HOTSPOTS.length);
  });
  it("put every camera pose inside the room and inside the free-look limits", () => {
    for (const h of HOTSPOTS) {
      expect(poseInsideRoom(h.pose), h.id).toBe(true);
      expect(poseWithinOrbit(h.pose), `${h.id} ${JSON.stringify(angles(h.pose))}`).toBe(true);
    }
  });
  it("cover every object route", () => {
    for (const path of ["/history", "/rules", "/rules/3", "/leaderboard", "/live/transcript", "/live/ledger", "/live/wager", "/legal/terms"]) {
      const id = hotspotFor(parseRoute(path).focus);
      expect(id, path).not.toBeNull();
      expect(HOTSPOT_BY_ID[id!]).toBeDefined();
    }
    expect(hotspotFor({ kind: "live" })).toBeNull();
  });
});
