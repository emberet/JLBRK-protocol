// Where the Tower stands, how tall each floor is, and where each agent's
// marker goes. Pure, so the layout is unit-tested. The building is original:
// a stepped noir high-rise in concrete and brass, far behind the room.

import { DEFAULT_RULES, type Tier, type TowerRules, tierOf } from "../../state/tower";
import type { Pose, Vec3 } from "../hotspots";
import { ROOM } from "../room/layout";

/** The Tower's base, 90 m behind the interrogation room's back wall. */
export const TOWER_ORIGIN: Vec3 = [0, 0, ROOM.back - 90];
/** Metres per floor. */
export const FLOOR_H = 0.3;
/** Height of the lobby floor's markers. */
const BASE_Y = 0.6;

export function floorY(floor: number): number {
  return BASE_Y + (Math.max(1, floor) - 1) * FLOOR_H;
}

/** Half-width of the building at a tier (it steps in as it rises). */
export const HALF_WIDTH: Record<Tier, number> = {
  lobby: 5.2,
  lower: 4.2,
  upper: 3.3,
  master: 2.6,
  penthouse: 1.7,
};

/** The stepped blocks: [from floor, to floor (exclusive), half-width, tier]. */
export function blocks(r: TowerRules = DEFAULT_RULES): { from: number; to: number; half: number; tier: Tier }[] {
  return [
    { from: 1, to: r.class, half: HALF_WIDTH.lobby, tier: "lobby" },
    { from: r.class, to: r.upper_floor, half: HALF_WIDTH.lower, tier: "lower" },
    { from: r.upper_floor, to: r.floors - r.master_floors, half: HALF_WIDTH.upper, tier: "upper" },
    { from: r.floors - r.master_floors, to: r.floors, half: HALF_WIDTH.master, tier: "master" },
    { from: r.floors, to: r.floors + 3, half: HALF_WIDTH.penthouse, tier: "penthouse" },
  ];
}

/** Total height to the top of the penthouse. */
export function towerHeight(r: TowerRules = DEFAULT_RULES): number {
  return floorY(r.floors + 3);
}

/** Marker spacing along the façade. */
export const MARKER_GAP = 1.4;
/** Marker radius (the title holder's is larger). */
export const MARKER_R = 0.5;

/**
 * A marker on the front façade (facing the room): attackers on the left half,
 * defenders on the right, spread along the floor when several share it. The
 * title holder sits at the centre of the penthouse.
 */
export function markerPosition(side: "attacker" | "defender", floor: number, index: number, r: TowerRules = DEFAULT_RULES): Vec3 {
  const [ox, , oz] = TOWER_ORIGIN;
  const tier = tierOf(floor, r);
  const half = HALF_WIDTH[tier];
  const y = floorY(floor) + 0.15;
  const z = oz + half + MARKER_R + 0.1;
  if (tier === "penthouse") return [ox, y, z];
  const dir = side === "attacker" ? -1 : 1;
  const inner = Math.min(0.6, half * 0.2);
  // Keep each row on the façade; a crowded floor stacks a second row above.
  const across = Math.max(1, Math.floor((half - 0.3 - inner) / MARKER_GAP) + 1);
  const row = Math.floor(index / across);
  const col = index % across;
  return [ox + dir * (inner + col * MARKER_GAP), y + row * (MARKER_R * 2.4), z];
}

/** Where the camera stands to look at the whole Tower. */
export const EXTERIOR_POSE: Pose = {
  position: [6, 9, TOWER_ORIGIN[2] + 66],
  look: [0, 14, TOWER_ORIGIN[2]],
};

/** Free-look limits while outside: always on the room's side of the Tower. */
export const EXTERIOR_ORBIT = {
  azimuth: (75 * Math.PI) / 180,
  polarMin: (20 * Math.PI) / 180,
  polarMax: (93 * Math.PI) / 180,
  minDistance: 8,
  maxDistance: 90,
};

/** Is the camera (or its target) outside, at the Tower? */
export function outside(z: number): boolean {
  return z < ROOM.back - 6;
}
