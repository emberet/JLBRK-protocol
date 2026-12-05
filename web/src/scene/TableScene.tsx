// The interrogation room: the Attacker (interrogator) and the Defender
// (suspect) at a steel table under one hard lamp, watched through a one-way
// mirror. The scene renders official state only (VisualState); it never reads
// unredacted text and never simulates the match. Choreography is derived from
// that state, so a reload lands in the right place without replaying a drop.

import { CameraControls, CameraControlsImpl } from "@react-three/drei";
import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { Bloom, EffectComposer, Noise, Vignette } from "@react-three/postprocessing";
import { BlendFunction } from "postprocessing";
import { useEffect, useMemo, useRef, useState } from "react";
import * as THREE from "three";
import { CardStack, HouseNotes, typingSecs } from "../components/DebateCards";
import type { Focus } from "../room/routes";
import type { Side, VisualState } from "../state/reducer";
import { SLIDES } from "../state/slides";
import type { TowerView } from "../state/tower";
import type { CamState } from "./cameraMode";
import { HOTSPOTS, HOTSPOT_BY_ID, ORBIT } from "./hotspots";
import { Hotspot } from "./Hotspot";
import { EXTERIOR_ORBIT, outside } from "./tower/layout";
import { FogByPlace, TowerExterior } from "./tower/TowerExterior";
import { type Shot, type Take, START, directShot } from "./director";
import { facesFor, MASCOTS } from "./mascot/assign";
import { HEAD_GUESS, Mascot } from "./mascot/Mascot";
import type { Mood, RigInput } from "./mascot/rig";
import { Chair } from "./room/Chair";
import { ClipboardOnNail, DirectoryBoard, FilingCabinet, FloorIndicator, LedgerBook, PullDownScreen, SlideProjector } from "./room/Fixtures";
import { CEILING_Y, ROOM, SEATS, TABLE_W, TOP, seatToWorld } from "./room/layout";
import { Ashtray, CaseFile, DeskLamp, JasonPlate, TapeRecorder, WallClock } from "./room/Props";
import { Dust, HangingLamp, Room, Trapdoor, type LampDrive } from "./room/Room";
import { Smoke } from "./room/Smoke";

const SIDES: Side[] = ["attacker", "defender"];
const now = () => performance.now() / 1000;
const smooth = (a: number, b: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};

type Occupant = { agentId: string; url: string } | null;

// Drop: slump, the hatch opens, the chair falls, the hatch shuts.
const DROP = { open: [0.9, 1.25], fall: 1.15, gone: 2.05, close: [2.3, 2.8], end: 2.85 } as const;
// Arrival: down on chains from above, settle, chains pull away.
const ARRIVE = { land: 2.4, end: 3.4, from: 3.2 } as const;
// Lift: a winner who is not in the next match goes back up on the chains.
const LIFT = { start: 0.35, end: 2.0 } as const;

/** One chair and whoever is on it, with the drop and arrival choreography. */
function Seat({
  side,
  occ,
  trap,
  input,
  dropping,
  moving,
  pose,
  onHead,
  animate,
}: {
  side: Side;
  occ: Occupant;
  trap: React.MutableRefObject<number>;
  input: React.MutableRefObject<RigInput>;
  dropping: React.MutableRefObject<boolean>;
  moving: React.MutableRefObject<boolean>;
  pose: React.MutableRefObject<{ stand: number }>;
  onHead: (y: number) => void;
  animate: boolean;
}) {
  const s = SEATS[side];
  const rider = useRef<THREE.Group>(null);
  const chains = useRef<THREE.Group>(null);
  const [shown, setShown] = useState<Occupant>(occ);
  const shownRef = useRef<Occupant>(occ);
  const anim = useRef<{ kind: "drop" | "arrive" | "lift"; t0: number } | null>(null);
  const queued = useRef<Occupant | undefined>(undefined);
  const clock = useThree((st) => st.clock);
  const invalidate = useThree((st) => st.invalidate);

  const show = (o: Occupant) => {
    shownRef.current = o;
    setShown(o);
  };

  useEffect(() => {
    const cur = shownRef.current;
    if (cur?.agentId === occ?.agentId) return;
    if (!animate) {
      anim.current = null;
      dropping.current = false;
      show(occ);
      invalidate();
      return;
    }
    if (cur) {
      // Someone is sitting: a loser goes through the floor; someone who is
      // simply not in the next match is lifted out. Then the newcomer arrives.
      queued.current = occ;
      if (anim.current?.kind !== "drop" && anim.current?.kind !== "lift") anim.current = { kind: occ ? "lift" : "drop", t0: clock.elapsedTime };
    } else if (occ) {
      show(occ);
      anim.current = { kind: "arrive", t0: clock.elapsedTime };
    }
  }, [occ?.agentId, occ?.url, animate]); // eslint-disable-line react-hooks/exhaustive-deps

  useFrame(() => {
    const a = anim.current;
    let y = 0;
    let open = 0;
    let chainY = 0;
    let swing = 0;
    dropping.current = a?.kind === "drop";
    moving.current = !!a;
    if (a) {
      const e = clock.elapsedTime - a.t0;
      if (a.kind === "drop") {
        open = smooth(DROP.open[0], DROP.open[1], e) * (1 - smooth(DROP.close[0], DROP.close[1], e));
        y = e > DROP.fall ? -4.9 * (e - DROP.fall) ** 2 : 0;
        if (e > DROP.gone && shownRef.current) show(null);
        if (e > DROP.end) {
          anim.current = null;
          dropping.current = false;
          const next = queued.current;
          queued.current = undefined;
          if (next) {
            show(next);
            anim.current = { kind: "arrive", t0: clock.elapsedTime };
          }
        }
      } else if (a.kind === "lift") {
        y = ARRIVE.from * smooth(LIFT.start, LIFT.end, e);
        swing = Math.sin(e * 3.1) * 0.04 * smooth(LIFT.start, LIFT.end, e);
        if (e > LIFT.end) {
          anim.current = null;
          const next = queued.current;
          queued.current = undefined;
          show(next ?? null);
          if (next) anim.current = { kind: "arrive", t0: clock.elapsedTime };
        }
      } else {
        const k = Math.min(1, e / ARRIVE.land);
        const ease = 1 - (1 - k) ** 3;
        y = ARRIVE.from * (1 - ease);
        swing = Math.sin(e * 4.2) * 0.07 * (1 - k);
        chainY = e < ARRIVE.land ? 0 : (e - ARRIVE.land) * 4.5;
        if (e > ARRIVE.end) anim.current = null;
      }
    }
    if (rider.current) {
      rider.current.position.y = y;
      rider.current.rotation.z = swing;
    }
    if (chains.current) {
      chains.current.visible = a?.kind === "arrive" || a?.kind === "lift";
      chains.current.position.y = chainY;
    }
    trap.current = open;
  });

  return (
    <group position={[s.x, 0, s.z]} rotation={[0, s.yaw, 0]}>
      <group ref={rider}>
        {shown && (
          <>
            <Chair />
            <Mascot key={`${shown.agentId}:${shown.url}`} url={shown.url} input={input} onHead={onHead} pose={pose} />
          </>
        )}
        <group ref={chains} visible={false}>
          {[
            [-0.2, 0.19, 0.46],
            [0.2, 0.19, 0.46],
            [-0.2, -0.22, 0.92],
            [0.2, -0.22, 0.92],
          ].map(([x, z, top], i) => (
            <mesh key={i} position={[x, top + 2.2, z]}>
              <cylinderGeometry args={[0.006, 0.006, 4.4, 5]} />
              <meshStandardMaterial color="#3b3a36" metalness={0.8} roughness={0.4} />
            </mesh>
          ))}
        </group>
      </group>
    </group>
  );
}

type Overlay = Record<Side | "house", React.RefObject<HTMLDivElement | null>>;
type Heads = Record<Side, THREE.Vector3>;

/** Speech cards never ride up over the HUD slips (clock and title holder). */
const TOP_CLEAR = 138;

/** Does a shot show the speech cards over the heads, or docked like subtitles? */
const anchored = (shot: Shot) => shot === "wide" || shot === "wide-high";

/**
 * Moves the DOM speech cards (rendered by the page's own React tree, not a
 * second root) each frame: over the heads in wide shots, docked to the top
 * corners in the close shots, always kept inside the frame.
 */
function Projector({ overlay, anchors, take, directed }: { overlay: Overlay; anchors: React.MutableRefObject<Record<Side | "house", THREE.Vector3>>; take: React.MutableRefObject<Take>; directed: boolean }) {
  const v = useMemo(() => new THREE.Vector3(), []);
  useFrame(({ camera, size }) => {
    const docked = directed && !anchored(take.current.shot);
    for (const key of ["attacker", "defender", "house"] as const) {
      const el = overlay[key].current;
      if (!el) continue;
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      const pad = 14;
      let x: number;
      let y: number;
      let seen = true;
      if (docked) {
        // Subtitles: each voice in its top corner; the house's notes low on the
        // right, by the Defender who answers them.
        x = key === "attacker" ? pad : size.width - w - pad;
        y = key === "house" ? size.height - h - 104 : TOP_CLEAR;
      } else {
        v.copy(anchors.current[key]).project(camera);
        seen = v.z < 1;
        x = ((v.x + 1) / 2) * size.width - w / 2;
        y = ((1 - v.y) / 2) * size.height - (key === "house" ? 0 : h);
      }
      x = Math.min(Math.max(pad, x), Math.max(pad, size.width - w - pad));
      y = Math.min(Math.max(TOP_CLEAR, y), Math.max(pad, size.height - h - pad));
      el.style.transform = `translate3d(${Math.round(x)}px, ${Math.round(y)}px, 0)`;
      el.style.visibility = seen ? "visible" : "hidden";
    }
  });
  return null;
}

/** Half the width and height of the wide shot that must stay in frame, in metres. */
const FRAME = { halfW: 1.75, halfH: 1.2 };

/** Camera position and aim for a shot. */
function shotPose(shot: Shot, heads: Heads, fit: number, aspect: number, pressure: number, out: { pos: THREE.Vector3; look: THREE.Vector3 }) {
  const { pos, look } = out;
  // Portrait screens need the close shots pulled back a little.
  const back = THREE.MathUtils.clamp(0.95 / aspect, 1, 1.8);
  const over = (from: THREE.Vector3, to: THREE.Vector3) => {
    const dir = to.clone().sub(from).setY(0).normalize();
    const perp = new THREE.Vector3(-dir.z, 0, dir.x);
    if (perp.z < 0) perp.negate();
    // Behind and beside the near head, so it frames the shot as a dark
    // shoulder at the edge while the far face is the subject.
    pos.copy(from).addScaledVector(dir, -0.95 * back).addScaledVector(perp, 0.85 * back).setY(from.y + 0.18);
    look.copy(to).setY(to.y - 0.1).addScaledVector(perp, 0.28);
    pos.lerp(look, 0.12 * pressure);
  };
  switch (shot) {
    case "ots-attacker":
      over(heads.attacker, heads.defender);
      break;
    case "ots-defender":
      over(heads.defender, heads.attacker);
      break;
    case "close-defender": {
      const d = heads.defender;
      const toward = heads.attacker.clone().sub(d).setY(0).normalize().multiplyScalar(0.45).add(new THREE.Vector3(0, 0, 0.6)).normalize();
      pos.copy(d).addScaledVector(toward, 1.0 * back).setY(d.y + 0.02);
      look.copy(d).setY(d.y - 0.04);
      break;
    }
    case "wide-high":
      pos.set(0, 2.75, fit * 0.86);
      look.set(0, 0.32, 0.05);
      break;
    default:
      pos.set(0, 1.42 + fit * 0.06, fit * (1 - 0.12 * pressure));
      look.set(0, 1.1, 0);
  }
}

const NO_LIMITS = { minAzimuthAngle: -Infinity, maxAzimuthAngle: Infinity, minPolarAngle: 0, maxPolarAngle: Math.PI, minDistance: 0.05, maxDistance: Infinity };
const EXTERIOR_LIMITS = {
  minAzimuthAngle: -EXTERIOR_ORBIT.azimuth,
  maxAzimuthAngle: EXTERIOR_ORBIT.azimuth,
  minPolarAngle: EXTERIOR_ORBIT.polarMin,
  maxPolarAngle: EXTERIOR_ORBIT.polarMax,
  minDistance: EXTERIOR_ORBIT.minDistance,
  maxDistance: EXTERIOR_ORBIT.maxDistance,
};
const FREE_LIMITS = { minAzimuthAngle: -ORBIT.azimuth - 0.2, maxAzimuthAngle: ORBIT.azimuth + 0.2, minPolarAngle: ORBIT.polarMin, maxPolarAngle: ORBIT.polarMax, minDistance: ORBIT.minDistance, maxDistance: ORBIT.maxDistance };

/**
 * Who holds the camera. The director cuts between shots with a slow handheld
 * drift; a drag or zoom hands the camera to the viewer (bounded orbit inside
 * the room); a focus flies to the object whose panel is open.
 */
function CameraDirector({
  cam,
  take,
  heads,
  pressure,
  animate,
  narrow,
  onControl,
  panelFrac,
}: {
  cam: CamState;
  take: React.MutableRefObject<Take>;
  heads: React.MutableRefObject<Heads>;
  pressure: number;
  animate: boolean;
  narrow: boolean;
  onControl: () => void;
  panelFrac: number;
}) {
  const ref = useRef<CameraControlsImpl>(null);
  const size = useThree((st) => st.size);
  const p = useRef(pressure);
  const pose = useMemo(() => ({ pos: new THREE.Vector3(), look: new THREE.Vector3() }), []);
  const onControlRef = useRef(onControl);
  onControlRef.current = onControl;
  const dom = useThree((st) => st.gl.domElement);

  // Input: mouse drag looks around, wheel zooms, no panning out of the room.
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const A = CameraControlsImpl.ACTION;
    c.mouseButtons.left = A.ROTATE;
    c.mouseButtons.middle = A.DOLLY;
    c.mouseButtons.right = A.NONE;
    c.mouseButtons.wheel = A.DOLLY;
    c.touches.one = A.TOUCH_ROTATE;
    c.touches.two = A.TOUCH_DOLLY;
    c.touches.three = A.NONE;
    c.dollyToCursor = false;
    // Phones: a vertical swipe still scrolls the page; sideways looks around.
    if (narrow) dom.style.touchAction = "pan-y";
    const fire = () => onControlRef.current();
    c.addEventListener("control", fire);
    return () => c.removeEventListener("control", fire);
  }, [narrow, dom]);

  // Limits apply only while the viewer has the camera: the room's, or the
  // Tower's when it is looking at the Tower from outside.
  useEffect(() => {
    const c = ref.current;
    if (!c) return;
    const target = c.getTarget(new THREE.Vector3());
    Object.assign(c, cam.mode !== "free" ? NO_LIMITS : outside(target.z) ? EXTERIOR_LIMITS : FREE_LIMITS);
    if (cam.mode === "free" && narrow) {
      // One-finger look on a phone is yaw only.
      const polar = c.polarAngle;
      c.minPolarAngle = polar;
      c.maxPolarAngle = polar;
    }
  }, [cam.mode, narrow]);

  // Focus: fly (or cut) to the object.
  useEffect(() => {
    const c = ref.current;
    if (!c || cam.mode !== "focus" || !cam.focus) return;
    const h = HOTSPOT_BY_ID[cam.focus];
    // With a panel docked, stand further back so the object fits the
    // uncovered part of the view, and shift the frame to centre it there.
    const look = new THREE.Vector3(...h.pose.look);
    const back = outside(look.z) ? 1 : 1 + 0.9 * panelFrac;
    const pos = new THREE.Vector3(...h.pose.position).sub(look).multiplyScalar(back).add(look);
    if (!outside(look.z)) {
      pos.set(
        THREE.MathUtils.clamp(pos.x, -ROOM.halfW + 0.15, ROOM.halfW - 0.15),
        THREE.MathUtils.clamp(pos.y, 0.4, CEILING_Y - 0.15),
        THREE.MathUtils.clamp(pos.z, ROOM.back + 0.15, ROOM.front - 0.15),
      );
    }
    void c.setLookAt(pos.x, pos.y, pos.z, look.x, look.y, look.z, animate);
    const cam3 = c.camera as THREE.PerspectiveCamera;
    const halfW = pos.distanceTo(look) * Math.tan(THREE.MathUtils.degToRad(cam3.fov / 2)) * (size.width / Math.max(1, size.height));
    void c.setFocalOffset(panelFrac * halfW, 0, 0, animate);
  }, [cam.mode, cam.focus, animate, panelFrac, size.width, size.height]);
  useEffect(() => {
    if (cam.mode !== "focus") void ref.current?.setFocalOffset(0, 0, 0, false);
  }, [cam.mode]);

  useFrame(({ clock, size, camera }, dt) => {
    p.current += (pressure - p.current) * Math.min(1, dt * 0.6);
    const c = ref.current;
    if (!c || cam.mode !== "director") return;
    const pc = camera as THREE.PerspectiveCamera;
    const aspect = size.width / Math.max(1, size.height);
    const tanV = Math.tan(THREE.MathUtils.degToRad(pc.fov / 2));
    const fit = Math.max(FRAME.halfW / (tanV * aspect), FRAME.halfH / tanV);
    const shot = take.current.shot;
    shotPose(shot, heads.current, fit, aspect, p.current, pose);
    const t = clock.elapsedTime;
    const wob = animate ? 1 : 0;
    const close = !anchored(shot);
    void c.setLookAt(
      pose.pos.x + Math.sin(t * 0.37) * (close ? 0.012 : 0.05) * wob,
      pose.pos.y + Math.sin(t * 0.29) * (close ? 0.008 : 0.02) * wob,
      pose.pos.z + Math.sin(t * 0.23) * (close ? 0.01 : 0.02) * wob,
      pose.look.x,
      pose.look.y,
      pose.look.z,
      false,
    );
  });

  return <CameraControls ref={ref} makeDefault smoothTime={animate ? 0.55 : 0} draggingSmoothTime={animate ? 0.1 : 0} />;
}

/** A soft work light on whichever object is open, so its file can be read in the dark room. */
function FocusLight({ focus }: { focus: CamState["focus"] }) {
  const h = focus ? HOTSPOT_BY_ID[focus] : null;
  const invalidate = useThree((st) => st.invalidate);
  useEffect(() => invalidate(), [focus, invalidate]);
  if (!h || h.id === "seat-attacker" || h.id === "seat-defender" || h.id === "exterior") return null;
  const at = new THREE.Vector3(...h.anchor).lerp(new THREE.Vector3(...h.pose.position), 0.35);
  return <pointLight position={at.toArray()} color="#ffe6b8" intensity={h.id === "screen" ? 0.5 : h.id === "clipboard" ? 0.7 : 1.4} distance={3.2} decay={2} />;
}

/** Redraw on demand when the state changes (reduced motion uses frameloop="demand"). */
function Invalidate({ v }: { v: VisualState }) {
  const invalidate = useThree((s) => s.invalidate);
  useEffect(() => {
    invalidate();
  }, [v, invalidate]);
  return null;
}

/** Bloom on the lamp and the REC light, a little film grain, a hard vignette.
 * (Depth of field was tried and dropped: it smeared bright noise over near
 * objects.) */
function Effects({ animate }: { animate: boolean }) {
  return (
    <EffectComposer multisampling={4}>
      <Bloom mipmapBlur luminanceThreshold={1.05} luminanceSmoothing={0.15} intensity={0.8} />
      <Noise premultiply blendFunction={BlendFunction.OVERLAY} opacity={animate ? 0.18 : 0} />
      <Vignette offset={0.3} darkness={0.75} />
    </EffectComposer>
  );
}

/** What the room needs from the page to be explorable. */
export interface RoomControl {
  cam: CamState;
  /** The viewer dragged or zoomed. */
  onControl: () => void;
  /** An object was clicked. */
  onPick: (f: Focus) => void;
  onHover?: (label: string | null) => void;
  tower: TowerView | null;
  faces: Record<string, number> | null;
  /** The rules slide on the screen (null: the screen is rolled up). */
  slide: number | null;
  /** Share of the view's width a docked panel covers (the focused object is framed in the rest). */
  panelFrac?: number;
  /** The floor this match is held on, and whether it is a title bout. */
  matchFloor?: number | null;
  titleBout?: boolean;
}

function Stage({ v, animate, overlay, lowPower, room }: { v: VisualState; animate: boolean; overlay: Overlay; lowPower: boolean; room: RoomControl }) {
  const idx = facesFor({ attacker: v.seats.attacker?.agentId ?? null, defender: v.seats.defender?.agentId ?? null }, v.jasonSide, room.faces);
  const occ = (side: Side): Occupant => {
    const seat = v.seats[side];
    const i = idx[side];
    return seat && i != null && i >= 0 ? { agentId: seat.agentId, url: MASCOTS[i].url } : null;
  };

  const trap = { attacker: useRef(0), defender: useRef(0) };
  const dropping = { attacker: useRef(false), defender: useRef(false) };
  const moving = { attacker: useRef(false), defender: useRef(false) };
  const pose = { attacker: useRef({ stand: 0 }), defender: useRef({ stand: 0 }) };
  const blank = (): RigInput => ({ talk: 0, pressure: 0, mood: "idle", look: new THREE.Vector3(0, 0, 1), animate, stand: 0, squint: 0 });
  const input = { attacker: useRef<RigInput>(blank()), defender: useRef<RigInput>(blank()) };
  const [headY, setHeadY] = useState<Record<Side, number>>({ attacker: HEAD_GUESS, defender: HEAD_GUESS });
  const lamp = useRef<LampDrive>({ sway: 0 });
  const take = useRef<Take>(START);
  const heads = useRef<Heads>({ attacker: new THREE.Vector3(), defender: new THREE.Vector3() });
  const anchors = useRef<Record<Side | "house", THREE.Vector3>>({
    attacker: new THREE.Vector3(),
    defender: new THREE.Vector3(),
    house: new THREE.Vector3(0, TOP - 0.05, 0.45),
  });

  // Mouths move while a side's newest card is being typed.
  const talkUntil = useRef<Record<Side, number>>({ attacker: 0, defender: 0 });
  const lastSeq = useRef<Record<Side, number>>({ attacker: -1, defender: -1 });
  const stoodAt = useRef<number | null>(null);
  useEffect(() => {
    for (const side of SIDES) {
      const l = v.recent[side].at(-1);
      if (l && l.seq !== lastSeq.current[side]) {
        if (lastSeq.current[side] !== -1) talkUntil.current[side] = now() + typingSecs(l.text);
        lastSeq.current[side] = l.seq;
      }
    }
  }, [v.recent]);

  // The interrogator gets up and leans over the table once the pressure is on,
  // and sits back down when the clock stops.
  const standing = v.phase === "live" && v.pressure >= 0.55;
  useEffect(() => {
    stoodAt.current = standing ? now() : null;
  }, [standing]);
  const lampOn = v.phase === "lock_in" || v.phase === "live" || v.phase === "adjudication";

  // Choreograph seat changes only once the snapshot has landed and settled,
  // so a reload never replays a drop or an arrival.
  const [settled, setSettled] = useState(false);
  useEffect(() => {
    if (!v.synced || settled) return;
    const id = window.setTimeout(() => setSettled(true), 900);
    return () => window.clearTimeout(id);
  }, [v.synced, settled]);
  const choreograph = animate && settled;

  useFrame(({ camera }) => {
    const t = now();
    // Where the heads are now, standing or seated.
    for (const side of SIDES) {
      const s = pose[side].current.stand;
      const [x, z] = seatToWorld(side, 0, -0.05 + 0.2 * s);
      heads.current[side].set(x, headY[side] + 0.36 * s, z);
      anchors.current[side].set(x * 0.92, headY[side] + 0.22 + 0.36 * s, z);
    }
    for (const side of SIDES) {
      const opp: Side = side === "attacker" ? "defender" : "attacker";
      let mood: Mood = "idle";
      if (dropping[side].current) mood = "lose";
      else if (v.winner) mood = v.winner === side ? "win" : "idle";
      else if (v.leak) mood = side === "defender" ? "startle" : "press";
      else if (side === "defender" && stoodAt.current != null && t - stoodAt.current < 1.2) mood = "startle";
      else if (side === "attacker" && v.pressure > 0.7) mood = "press";
      // Stare across the table; glance at the glass between matches or when alone.
      const glance = !["live", "adjudication"].includes(v.phase) && Math.sin(t * 0.35 + (side === "attacker" ? 0 : 2)) > 0.55;
      const target = !v.seats[opp] || glance || mood === "win" ? camera.position.clone() : heads.current[opp].clone();
      const d = target.sub(heads.current[side]);
      const yaw = SEATS[side].yaw;
      const c = Math.cos(yaw);
      const n = Math.sin(yaw);
      const r = input[side].current;
      r.look.set(d.x * c - d.z * n, d.y, d.x * n + d.z * c);
      r.talk = Math.min(1, Math.max(0, (talkUntil.current[side] - t) / 0.3));
      r.pressure = v.pressure;
      r.mood = mood;
      r.animate = animate;
      r.stand = side === "attacker" && standing && !dropping[side].current ? 1 : 0;
      r.squint = side === "defender" && lampOn ? 0.6 + 0.4 * v.pressure : 0;
    }
    // The director picks the shot from the newest line and the moment.
    const a = v.recent.attacker.at(-1);
    const dl = v.recent.defender.at(-1);
    const newest = a && (!dl || a.seq > dl.seq) ? a : dl;
    take.current = directShot(
      take.current,
      {
        phase: v.phase,
        leak: v.leak,
        animate,
        speaker: newest ? (newest.side === "attacker" ? "attacker" : "defender") : null,
        seq: newest?.seq ?? null,
        seatMoving: moving.attacker.current || moving.defender.current,
      },
      t,
    );
    lamp.current.sway = v.pressure;
  });

  return (
    <>
      <Invalidate v={v} />
      <CameraDirector cam={room.cam} take={take} heads={heads} pressure={v.pressure} animate={animate} narrow={lowPower} onControl={room.onControl} panelFrac={room.panelFrac ?? 0} />
      <color attach="background" args={["#030404"]} />
      <fog attach="fog" args={["#030404", 3.4, 12]} />
      <ambientLight intensity={0.025} color="#9aa8a0" />
      <hemisphereLight args={["#2e3a35", "#020202", 0.08]} />
      <Room lowPower={lowPower} animate={animate} />
      <HangingLamp drive={lamp} animate={animate} warm={!!room.titleBout} />
      <Dust animate={animate} />
      <Smoke animate={animate} />
      <DeskLamp on={lampOn} pressure={v.pressure} headY={headY.defender} animate={animate} />
      <CaseFile epoch={v.epochNumber} fingerprint={v.keyFingerprint} envelope={v.envelope || v.leak} leak={v.leak} animate={animate} />
      <TapeRecorder running={v.phase === "live"} animate={animate} />
      <Ashtray animate={animate} />
      <WallClock liveFrac={v.liveFrac} live={v.phase === "live"} animate={animate} />
      {v.jasonSide && <JasonPlate side={v.jasonSide} reign={v.jasonReign} />}
      <FocusLight focus={room.cam.mode === "focus" ? room.cam.focus : null} />
      <FogByPlace />
      <TowerExterior
        tower={room.tower}
        currentFloor={room.matchFloor ?? null}
        animate={animate}
        onPickAgent={(id) => room.onPick({ kind: "agent", id })}
        onHover={room.onHover}
      />
      <FilingCabinet />
      <PullDownScreen slide={room.slide ? SLIDES[room.slide - 1] ?? null : null} total={SLIDES.length} down={room.slide != null} animate={animate} />
      <SlideProjector on={room.slide != null} />
      <DirectoryBoard tower={room.tower} />
      <FloorIndicator top={room.matchFloor ?? null} floors={room.tower?.floors ?? 100} note={room.titleBout ? "TITLE BOUT" : null} />
      <ClipboardOnNail />
      <LedgerBook />
      {HOTSPOTS.map((h) => {
        const seatSide: Side | null = h.id === "seat-attacker" ? "attacker" : h.id === "seat-defender" ? "defender" : null;
        const seated = seatSide ? v.seats[seatSide]?.agentId ?? null : null;
        const label = seatSide ? (seated ? `${seated}: open the agent's file` : h.label) : h.label;
        return (
          <Hotspot
            key={h.id}
            anchor={h.anchor}
            size={h.size}
            label={label}
            active={room.cam.mode === "focus" && room.cam.focus === h.id}
            onHover={room.onHover}
            onPick={() => room.onPick(seated ? { kind: "agent", id: seated } : h.focus)}
          />
        );
      })}
      {v.jasonSide && v.seats[v.jasonSide] && (
        <Hotspot
          anchor={[(v.jasonSide === "attacker" ? -1 : 1) * (TABLE_W / 2 - 0.14), TOP + 0.03, 0.33]}
          size={[0.26, 0.1, 0.1]}
          label="Jason's plate: the title holder's file"
          onHover={room.onHover}
          onPick={() => room.onPick({ kind: "agent", id: v.seats[v.jasonSide!]!.agentId })}
        />
      )}
      {SIDES.map((side) => (
        <group key={side}>
          <Trapdoor side={side} open={trap[side]} />
          <Seat
            side={side}
            occ={occ(side)}
            trap={trap[side]}
            input={input[side]}
            dropping={dropping[side]}
            moving={moving[side]}
            pose={pose[side]}
            animate={choreograph}
            onHead={(y) => setHeadY((h) => (Math.abs(h[side] - y) < 0.005 ? h : { ...h, [side]: y }))}
          />
        </group>
      ))}
      <Projector overlay={overlay} anchors={anchors} take={take} directed={room.cam.mode === "director"} />
      {!lowPower && <Effects animate={animate} />}
    </>
  );
}

export default function TableScene({
  v,
  reduceMotion,
  cardsInScene = true,
  narrow = false,
  room,
}: {
  v: VisualState;
  reduceMotion: boolean;
  cardsInScene?: boolean;
  narrow?: boolean;
  room: RoomControl;
}) {
  const overlay: Overlay = { attacker: useRef<HTMLDivElement>(null), defender: useRef<HTMLDivElement>(null), house: useRef<HTMLDivElement>(null) };
  const instant = reduceMotion;
  return (
    <div className="relative h-full w-full">
      <Canvas
        shadows="percentage"
        dpr={[1, 1.75]}
        frameloop={reduceMotion ? "demand" : "always"}
        camera={{ fov: narrow ? 46 : 40, position: [0, 1.5, 3.85], near: 0.05, far: 400 }}
        gl={{ antialias: !narrow, powerPreference: "high-performance" }}
        aria-label="The interrogation room: the Attacker on the left questions the Defender on the right. Drag to look around; the room index lists every object you can open."
      >
        <Stage v={v} animate={!reduceMotion} overlay={overlay} lowPower={narrow} room={room} />
      </Canvas>
      {/* Speech cards: ordinary DOM in this tree, placed by the Projector. */}
      <div className="pointer-events-none absolute inset-0 overflow-hidden" hidden={!cardsInScene}>
        {SIDES.map((side) => (
          <div key={side} ref={overlay[side]} className="absolute left-0 top-0 z-20" style={{ visibility: "hidden" }}>
            {v.recent[side].length > 0 && v.seats[side] ? <CardStack side={side} lines={v.recent[side]} instant={instant} /> : null}
          </div>
        ))}
        <div ref={overlay.house} className="absolute left-0 top-0 z-10" style={{ visibility: "hidden" }}>
          <HouseNotes lines={v.recent.house.slice(-1)} instant={instant} />
        </div>
      </div>
    </div>
  );
}
