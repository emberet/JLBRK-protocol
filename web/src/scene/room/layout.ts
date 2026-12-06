// Where everything stands in the interrogation room, in metres. The Attacker
// (the interrogator) sits at the left end of a steel table, the Defender (the
// suspect) at the right end, both turned a little toward the audience.

import type { Side } from "../../state/reducer";

const TURN = (70 * Math.PI) / 180;

export const SEATS: Record<Side, { x: number; z: number; yaw: number }> = {
  attacker: { x: -0.94, z: 0.04, yaw: TURN },
  defender: { x: 0.94, z: 0.04, yaw: -TURN },
};

export const SEAT_Y = 0.46;
export const TABLE_Y = 0.76;
/** Steel table, long side along X. */
export const TABLE_W = 1.36;
export const TABLE_D = 0.8;
export const TRAP = 0.92;
export const CEILING_Y = 3.0;
/** Bottom of the hanging lamp's shade. */
export const LAMP_Y = 1.92;
export const ROOM = { halfW: 3.3, back: -2.6, front: 4.5 };
/** The one-way mirror on the back wall (x range, y range). */
export const MIRROR = { x0: -2.0, x1: 1.45, y0: 0.95, y1: 2.35 };
/** The door on the back wall, right of the mirror; the clock hangs above it. */
export const DOOR = { x: 2.35, w: 0.95, h: 2.1 };

/** Rotate a chair-local offset (x, z) into world space for a seat's yaw. */
export function seatToWorld(side: Side, x: number, z: number): [number, number] {
  const s = SEATS[side];
  const c = Math.cos(s.yaw);
  const n = Math.sin(s.yaw);
  return [s.x + x * c + z * n, s.z - x * n + z * c];
}

/** Top of the table, for props. */
export const TOP = TABLE_Y + 0.005;
