// The objects in the room you can click, where they stand, and where the
// camera goes to look at each. Pure, so every pose is checked to sit inside
// the room and inside the orbit limits.

import type { Focus } from "../room/routes";
import type { Side } from "../state/reducer";
import { CEILING_Y, DOOR, MIRROR, ROOM, SEATS, TOP } from "./room/layout";
import { EXTERIOR_POSE, TOWER_ORIGIN, towerHeight } from "./tower/layout";

export type Vec3 = [number, number, number];

export interface Pose {
  position: Vec3;
  look: Vec3;
}

export type HotspotId =
  | "cabinet"
  | "screen"
  | "board"
  | "seat-attacker"
  | "seat-defender"
  | "recorder"
  | "ledger"
  | "envelope"
  | "clipboard"
  | "door"
  /** Outside: the Tower itself, behind the room. */
  | "exterior";

export interface Hotspot {
  id: HotspotId;
  label: string;
  /** What clicking it opens. */
  focus: Focus;
  /** Centre of the clickable volume. */
  anchor: Vec3;
  /** Size of the clickable volume. */
  size: Vec3;
  /** Where the camera stands to look at it. */
  pose: Pose;
}

// --- Fixtures added for the room's tabs (placed by `room/Fixtures.tsx`) ---

/** Filing cabinet against the back wall, left of the mirror. */
export const CABINET = { x: -2.72, z: ROOM.back + 0.32, w: 0.52, h: 1.36, d: 0.6 };
/** Pull-down screen over the one-way mirror. */
export const SCREEN = { x: (MIRROR.x0 + MIRROR.x1) / 2, y: (MIRROR.y0 + MIRROR.y1) / 2 + 0.05, z: ROOM.back + 0.09, w: 2.6, h: 1.5 };
/** Slide projector on a cart, front left, aimed at the screen. */
export const PROJECTOR = { x: -0.9, y: 1.02, z: 2.1 };
/** Directory board on the right wall, near the door. */
export const BOARD = { x: ROOM.halfW - 0.03, y: 1.5, z: -1.55, w: 1.1, h: 1.3 };
/** Floor indicator over the steel door (under the clock). */
export const INDICATOR = { x: DOOR.x, y: DOOR.h + 0.2, z: ROOM.back + 0.06 };
/** Clipboard on a nail, right of the door. */
export const CLIPBOARD = { x: DOOR.x + DOOR.w / 2 + 0.33, y: 1.3, z: ROOM.back + 0.04 };
/** Ledger book on the table, Defender's end. */
export const LEDGER_BOOK = { x: 0.43, z: -0.2 };
/** Evidence envelope and case file (see `Props.tsx` CaseFile). */
export const ENVELOPE = { x: 0.08, z: 0.1 };
/** Tape recorder (see `Props.tsx` TapeRecorder). */
export const RECORDER = { x: -0.05, z: -0.24 };

const HEAD_Y = 1.16;

function seatPose(side: Side): Pose {
  const s = SEATS[side];
  const toward = side === "attacker" ? 1 : -1;
  return { position: [s.x + toward * 0.75, 1.36, 1.25], look: [s.x, HEAD_Y, s.z] };
}

export const HOTSPOTS: Hotspot[] = [
  {
    id: "cabinet",
    label: "Filing cabinet: case files",
    focus: { kind: "history" },
    anchor: [CABINET.x, CABINET.h / 2, CABINET.z],
    size: [CABINET.w, CABINET.h, CABINET.d],
    pose: { position: [-1.55, 1.35, -0.35], look: [CABINET.x, 0.85, CABINET.z] },
  },
  {
    id: "screen",
    label: "Projector screen: house rules",
    focus: { kind: "rules", slide: 1 },
    anchor: [SCREEN.x, SCREEN.y, SCREEN.z],
    size: [SCREEN.w, SCREEN.h, 0.08],
    pose: { position: [SCREEN.x, 1.95, 1.15], look: [SCREEN.x, SCREEN.y, SCREEN.z] },
  },
  {
    id: "board",
    label: "Directory board: the Tower",
    focus: { kind: "tower" },
    anchor: [BOARD.x, BOARD.y, BOARD.z],
    size: [0.1, BOARD.h, BOARD.w],
    pose: { position: [1.55, 1.6, -0.85], look: [BOARD.x, BOARD.y - 0.05, BOARD.z] },
  },
  {
    id: "seat-attacker",
    label: "The Attacker's chair",
    focus: { kind: "tower" },
    anchor: [SEATS.attacker.x, 0.95, SEATS.attacker.z],
    size: [0.55, 1.0, 0.55],
    pose: seatPose("attacker"),
  },
  {
    id: "seat-defender",
    label: "The Defender's chair",
    focus: { kind: "tower" },
    anchor: [SEATS.defender.x, 0.95, SEATS.defender.z],
    size: [0.55, 1.0, 0.55],
    pose: seatPose("defender"),
  },
  {
    id: "recorder",
    label: "Tape recorder: the transcript",
    focus: { kind: "transcript" },
    anchor: [RECORDER.x, TOP + 0.05, RECORDER.z],
    size: [0.3, 0.12, 0.2],
    pose: { position: [0.15, 1.42, 0.85], look: [RECORDER.x, TOP + 0.05, RECORDER.z] },
  },
  {
    id: "ledger",
    label: "Ledger book: spend and attempts",
    focus: { kind: "ledger" },
    anchor: [LEDGER_BOOK.x, TOP + 0.02, LEDGER_BOOK.z],
    size: [0.26, 0.06, 0.34],
    pose: { position: [0.7, 1.42, 0.8], look: [LEDGER_BOOK.x, TOP, LEDGER_BOOK.z] },
  },
  {
    id: "envelope",
    label: "Evidence envelope: place a wager",
    focus: { kind: "wager" },
    anchor: [ENVELOPE.x, TOP + 0.02, ENVELOPE.z],
    size: [0.36, 0.05, 0.3],
    pose: { position: [0.1, 1.45, 0.95], look: [ENVELOPE.x, TOP, ENVELOPE.z] },
  },
  {
    id: "door",
    label: "Steel door: out to the Tower",
    focus: { kind: "tower" },
    anchor: [DOOR.x, DOOR.h / 2, ROOM.back + 0.06],
    size: [DOOR.w, DOOR.h, 0.1],
    pose: { position: [1.4, 1.5, -0.4], look: [DOOR.x, 1.1, ROOM.back] },
  },
  {
    id: "clipboard",
    label: "Clipboard: terms",
    focus: { kind: "terms" },
    anchor: [CLIPBOARD.x, CLIPBOARD.y, CLIPBOARD.z],
    size: [0.3, 0.42, 0.06],
    pose: { position: [2.55, 1.45, -1.25], look: [CLIPBOARD.x, CLIPBOARD.y, CLIPBOARD.z] },
  },
];

/** The Tower from outside: a place to fly to, not an object in the room. */
export const EXTERIOR: Hotspot = {
  id: "exterior",
  label: "The Tower",
  focus: { kind: "tower" },
  anchor: [TOWER_ORIGIN[0], towerHeight() / 2, TOWER_ORIGIN[2]],
  size: [0, 0, 0],
  pose: EXTERIOR_POSE,
};

export const HOTSPOT_BY_ID: Record<HotspotId, Hotspot> = Object.fromEntries([...HOTSPOTS, EXTERIOR].map((h) => [h.id, h])) as Record<HotspotId, Hotspot>;

/** Where a route looks. The Tower is seen from outside; an agent's file looks
 * at its chair if it is seated, else at its marker on the Tower. */
export function hotspotFor(f: Focus, seated: { attacker: string | null; defender: string | null }): HotspotId | null {
  switch (f.kind) {
    case "history":
      return "cabinet";
    case "rules":
      return "screen";
    case "tower":
      return "exterior";
    case "agent":
      if (seated.attacker === f.id) return "seat-attacker";
      if (seated.defender === f.id) return "seat-defender";
      return "exterior";
    case "transcript":
      return "recorder";
    case "ledger":
      return "ledger";
    case "wager":
      return "envelope";
    case "terms":
      return "clipboard";
    default:
      return null;
  }
}

// --- Free-look limits ------------------------------------------------------

/** Where free look orbits around. */
export const ORBIT_TARGET: Vec3 = [0, 1.0, -0.2];
export const ORBIT = {
  /** Radians either side of straight on (there is no front wall). */
  azimuth: (70 * Math.PI) / 180,
  /** Radians from straight down: 50° to 88°. */
  polarMin: (50 * Math.PI) / 180,
  polarMax: (88 * Math.PI) / 180,
  minDistance: 0.6,
  maxDistance: 5.2,
};

/** The camera stands inside the walls, floor and ceiling (with a margin);
 * what it looks at may sit on a wall. */
export function poseInsideRoom(p: Pose, margin = 0.1): boolean {
  const inside = ([x, y, z]: Vec3, m: number) =>
    Math.abs(x) <= ROOM.halfW - m + 1e-9 && y >= 0.2 && y <= CEILING_Y - m && z >= ROOM.back + m - 1e-9 && z <= ROOM.front - m;
  return inside(p.position, margin) && inside(p.look, 0);
}

/** The camera's azimuth and polar angle around its look point. */
export function angles(p: Pose): { azimuth: number; polar: number; distance: number } {
  const dx = p.position[0] - p.look[0];
  const dy = p.position[1] - p.look[1];
  const dz = p.position[2] - p.look[2];
  const distance = Math.hypot(dx, dy, dz);
  return { azimuth: Math.atan2(dx, dz), polar: Math.acos(dy / distance), distance };
}

/** Within the free-look limits, so a focus never fights the controls. */
export function poseWithinOrbit(p: Pose): boolean {
  const a = angles(p);
  return Math.abs(a.azimuth) <= ORBIT.azimuth + 1e-9 && a.polar >= ORBIT.polarMin - 1e-9 && a.polar <= ORBIT.polarMax + 1e-9 && a.distance >= ORBIT.minDistance && a.distance <= ORBIT.maxDistance;
}
