import { describe, expect, it } from "vitest";
import { DEFAULT_RULES } from "../../state/tower";
import { ROOM } from "../room/layout";
import { EXTERIOR_POSE, HALF_WIDTH, TOWER_ORIGIN, blocks, floorY, markerPosition, outside, towerHeight } from "./layout";

describe("the Tower's outside view", () => {
  it("stacks floors upward and steps in at each tier", () => {
    for (let f = 1; f < 100; f++) expect(floorY(f + 1)).toBeGreaterThan(floorY(f));
    const b = blocks();
    for (let i = 1; i < b.length; i++) {
      expect(b[i].from).toBe(b[i - 1].to);
      expect(b[i].half).toBeLessThan(b[i - 1].half);
    }
    expect(towerHeight()).toBeGreaterThan(floorY(DEFAULT_RULES.floors));
  });
  it("gives every master floor its own height", () => {
    const ys = new Set(Array.from({ length: 10 }, (_, i) => floorY(90 + i)));
    expect(ys.size).toBe(10);
  });
  it("never overlaps markers on a shared floor, and keeps them on the façade", () => {
    for (const floor of [1, 10, 40, 80, 90]) {
      for (const side of ["attacker", "defender"] as const) {
        const pts = Array.from({ length: 4 }, (_, i) => markerPosition(side, floor, i));
        for (let i = 0; i < pts.length; i++)
          for (let j = i + 1; j < pts.length; j++) {
            const d = Math.hypot(pts[i][0] - pts[j][0], pts[i][1] - pts[j][1], pts[i][2] - pts[j][2]);
            expect(d, `${side} floor ${floor}`).toBeGreaterThan(0.25);
          }
        for (const p of pts) expect(Math.abs(p[0] - TOWER_ORIGIN[0])).toBeLessThanOrEqual(HALF_WIDTH.lobby);
      }
      // Attackers left, defenders right.
      expect(markerPosition("attacker", floor, 0)[0]).toBeLessThan(markerPosition("defender", floor, 0)[0]);
    }
    expect(markerPosition("defender", 100, 0)[0]).toBe(TOWER_ORIGIN[0]);
  });
  it("is seen from outside the room", () => {
    expect(outside(EXTERIOR_POSE.position[2])).toBe(true);
    expect(EXTERIOR_POSE.position[2]).toBeLessThan(ROOM.back);
    expect(TOWER_ORIGIN[2]).toBeLessThan(EXTERIOR_POSE.position[2]);
    expect(outside(0)).toBe(false);
  });
});
