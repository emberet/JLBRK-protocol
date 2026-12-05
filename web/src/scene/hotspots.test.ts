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
    const seated = { attacker: "atk_a", defender: "def_a" };
    for (const path of ["/history", "/rules", "/rules/3", "/tower", "/live/transcript", "/live/ledger", "/live/wager", "/legal/terms"]) {
      const id = hotspotFor(parseRoute(path).focus, seated);
      expect(id, path).not.toBeNull();
      expect(HOTSPOT_BY_ID[id!]).toBeDefined();
    }
    expect(hotspotFor({ kind: "live" }, seated)).toBeNull();
  });
  it("look at a seated agent's chair, else at the Tower outside", () => {
    const seated = { attacker: "atk_a", defender: "def_a" };
    expect(hotspotFor({ kind: "agent", id: "def_a" }, seated)).toBe("seat-defender");
    expect(hotspotFor({ kind: "agent", id: "atk_a" }, seated)).toBe("seat-attacker");
    expect(hotspotFor({ kind: "agent", id: "atk_b" }, seated)).toBe("exterior");
    expect(hotspotFor({ kind: "tower" }, seated)).toBe("exterior");
  });
});
