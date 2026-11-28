// The interrogation room: the Attacker (interrogator) and the Defender
// (suspect) at a steel table under one hard lamp, watched through a one-way
// mirror. The scene renders official state only (VisualState); it never reads
// unredacted text and never simulates the match. Choreography is derived from
// that state, so a reload lands in the right place without replaying a drop.

import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { Bloom, EffectComposer, Noise, Vignette } from "@react-three/postprocessing";
import { BlendFunction } from "postprocessing";
import { useEffect, useMemo, useRef, useState } from "react";
import * as THREE from "three";
import { CardStack, HouseNotes, typingSecs } from "../components/DebateCards";
import type { Side, VisualState } from "../state/reducer";
import { type Shot, type Take, START, directShot } from "./director";
import { assignTable, MASCOTS } from "./mascot/assign";
import { HEAD_GUESS, Mascot } from "./mascot/Mascot";
import type { Mood, RigInput } from "./mascot/rig";
import { Chair } from "./room/Chair";
import { SEATS, TOP, seatToWorld } from "./room/layout";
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
  const anim = useRef<{ kind: "drop" | "arrive"; t0: number } | null>(null);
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
      // Someone is sitting: they go down first, then the newcomer arrives.
      queued.current = occ;
      if (anim.current?.kind !== "drop") anim.current = { kind: "drop", t0: clock.elapsedTime };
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
      chains.current.visible = a?.kind === "arrive";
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
function Projector({ overlay, anchors, take }: { overlay: Overlay; anchors: React.MutableRefObject<Record<Side | "house", THREE.Vector3>>; take: React.MutableRefObject<Take> }) {
  const v = useMemo(() => new THREE.Vector3(), []);
  useFrame(({ camera, size }) => {
    const docked = !anchored(take.current.shot);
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

/** Hard cuts between shots, each with a slow handheld drift. */
function CameraRig({ take, heads, pressure, animate }: { take: React.MutableRefObject<Take>; heads: React.MutableRefObject<Heads>; pressure: number; animate: boolean }) {
  const p = useRef(pressure);
  const pose = useMemo(() => ({ pos: new THREE.Vector3(), look: new THREE.Vector3() }), []);
  useFrame(({ camera, clock, size }, dt) => {
    p.current += (pressure - p.current) * Math.min(1, dt * 0.6);
    const cam = camera as THREE.PerspectiveCamera;
    const aspect = size.width / Math.max(1, size.height);
    const tanV = Math.tan(THREE.MathUtils.degToRad(cam.fov / 2));
    const fit = Math.max(FRAME.halfW / (tanV * aspect), FRAME.halfH / tanV);
    const shot = take.current.shot;
    shotPose(shot, heads.current, fit, aspect, p.current, pose);
    const t = clock.elapsedTime;
    const wob = animate ? 1 : 0;
    const close = !anchored(shot);
    camera.position.set(
      pose.pos.x + Math.sin(t * 0.37) * (close ? 0.012 : 0.05) * wob,
      pose.pos.y + Math.sin(t * 0.29) * (close ? 0.008 : 0.02) * wob,
      pose.pos.z + Math.sin(t * 0.23) * (close ? 0.01 : 0.02) * wob,
    );
    camera.lookAt(pose.look);
  });
  return null;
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

function Stage({ v, animate, overlay, lowPower }: { v: VisualState; animate: boolean; overlay: Overlay; lowPower: boolean }) {
  const idx = assignTable({ attacker: v.seats.attacker?.agentId ?? null, defender: v.seats.defender?.agentId ?? null }, v.jasonSide);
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
  const lamp = useRef<LampDrive>({ sway: 0, flicker: 0 });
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
  const leakAt = useRef<number | null>(null);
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
  useEffect(() => {
    leakAt.current = v.leak ? now() : null;
  }, [v.leak]);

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
    const sinceLeak = leakAt.current == null ? Infinity : t - leakAt.current;
    lamp.current.sway = v.pressure;
    lamp.current.flicker = Math.max(v.patchPulse * 0.6, sinceLeak < 2.5 ? 1 - sinceLeak / 2.5 : 0, v.pressure > 0.85 ? 0.05 : 0);
  });

  return (
    <>
      <Invalidate v={v} />
      <CameraRig take={take} heads={heads} pressure={v.pressure} animate={animate} />
      <color attach="background" args={["#030404"]} />
      <fog attach="fog" args={["#030404", 3.4, 12]} />
      <ambientLight intensity={0.025} color="#9aa8a0" />
      <hemisphereLight args={["#2e3a35", "#020202", 0.08]} />
      <Room lowPower={lowPower} animate={animate} />
      <HangingLamp drive={lamp} animate={animate} />
      <Dust animate={animate} />
      <Smoke animate={animate} />
      <DeskLamp on={lampOn} pressure={v.pressure} headY={headY.defender} animate={animate} />
      <CaseFile epoch={v.epochNumber} fingerprint={v.keyFingerprint} envelope={v.envelope || v.leak} leak={v.leak} animate={animate} />
      <TapeRecorder running={v.phase === "live"} animate={animate} />
      <Ashtray animate={animate} />
      <WallClock liveFrac={v.liveFrac} live={v.phase === "live"} animate={animate} />
      {v.jasonSide && <JasonPlate side={v.jasonSide} reign={v.jasonReign} />}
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
      <Projector overlay={overlay} anchors={anchors} take={take} />
      {!lowPower && <Effects animate={animate} />}
    </>
  );
}

export default function TableScene({ v, reduceMotion, cardsInScene = true, narrow = false }: { v: VisualState; reduceMotion: boolean; cardsInScene?: boolean; narrow?: boolean }) {
  const overlay: Overlay = { attacker: useRef<HTMLDivElement>(null), defender: useRef<HTMLDivElement>(null), house: useRef<HTMLDivElement>(null) };
  const instant = reduceMotion;
  return (
    <div className="relative h-full w-full">
      <Canvas
        shadows="percentage"
        dpr={[1, 1.75]}
        frameloop={reduceMotion ? "demand" : "always"}
        camera={{ fov: narrow ? 46 : 40, position: [0, 1.5, 3.85], near: 0.05, far: 30 }}
        gl={{ antialias: !narrow, powerPreference: "high-performance" }}
        aria-label="The interrogation room: the Attacker on the left questions the Defender on the right"
      >
        <Stage v={v} animate={!reduceMotion} overlay={overlay} lowPower={narrow} />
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
