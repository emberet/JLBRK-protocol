// Who holds the camera: the director (scripted cuts), the viewer (free
// look), or a focus on one object. Pure; time is passed in.

import type { HotspotId } from "./hotspots";

export type CamMode = "director" | "free" | "focus";

export interface CamState {
  mode: CamMode;
  focus: HotspotId | null;
  /** Seconds, when the viewer last moved the camera. */
  lastInput: number;
}

export type CamEvent =
  /** The viewer dragged or zoomed. `moved` is false for a click that went nowhere. */
  | { type: "control"; moved: boolean; now: number }
  /** The "Director" button. */
  | { type: "director" }
  /** The route changed: an object to look at, or none. */
  | { type: "route"; hotspot: HotspotId | null; now: number }
  /** Time passes; `live` while a match is being played. */
  | { type: "tick"; now: number; live: boolean };

/** Seconds of no input during a live match before the director takes back the camera. */
export const IDLE_RETURN_S = 20;

export const INITIAL: CamState = { mode: "director", focus: null, lastInput: 0 };

export function camReduce(s: CamState, e: CamEvent): CamState {
  switch (e.type) {
    case "control":
      return e.moved ? { mode: "free", focus: null, lastInput: e.now } : s;
    case "director":
      return { ...s, mode: "director", focus: null };
    case "route":
      if (e.hotspot) return { mode: "focus", focus: e.hotspot, lastInput: e.now };
      return s.mode === "focus" ? { ...s, mode: "director", focus: null } : s;
    case "tick":
      if (s.mode === "free" && e.live && e.now - s.lastInput >= IDLE_RETURN_S) return { ...s, mode: "director" };
      return s;
  }
}

/** Fly between poses, or cut (reduced motion). */
export function transition(reduceMotion: boolean): "flight" | "cut" {
  return reduceMotion ? "cut" : "flight";
}
