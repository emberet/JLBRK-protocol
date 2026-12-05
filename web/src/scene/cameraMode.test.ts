import { describe, expect, it } from "vitest";
import { IDLE_RETURN_S, INITIAL, camReduce, transition } from "./cameraMode";

describe("camera modes", () => {
  it("a drag or zoom takes the camera; a click alone does not", () => {
    expect(camReduce(INITIAL, { type: "control", moved: false, now: 1 })).toEqual(INITIAL);
    const free = camReduce(INITIAL, { type: "control", moved: true, now: 1 });
    expect(free.mode).toBe("free");
  });
  it("an object route focuses, leaving it hands back to the director", () => {
    const f = camReduce(INITIAL, { type: "route", hotspot: "board", now: 2 });
    expect(f).toMatchObject({ mode: "focus", focus: "board" });
    expect(camReduce(f, { type: "route", hotspot: null, now: 3 }).mode).toBe("director");
    // Leaving a route while in free look keeps free look.
    const free = camReduce(INITIAL, { type: "control", moved: true, now: 1 });
    expect(camReduce(free, { type: "route", hotspot: null, now: 3 }).mode).toBe("free");
    // Dragging away from a focused object frees the camera.
    expect(camReduce(f, { type: "control", moved: true, now: 4 })).toMatchObject({ mode: "free", focus: null });
  });
  it("returns to the director after idling during a live match only", () => {
    const free = camReduce(INITIAL, { type: "control", moved: true, now: 10 });
    expect(camReduce(free, { type: "tick", now: 10 + IDLE_RETURN_S - 1, live: true }).mode).toBe("free");
    expect(camReduce(free, { type: "tick", now: 10 + IDLE_RETURN_S, live: false }).mode).toBe("free");
    expect(camReduce(free, { type: "tick", now: 10 + IDLE_RETURN_S, live: true }).mode).toBe("director");
    expect(camReduce(free, { type: "director" }).mode).toBe("director");
  });
  it("cuts instead of flying with reduced motion", () => {
    expect(transition(true)).toBe("cut");
    expect(transition(false)).toBe("flight");
  });
});
