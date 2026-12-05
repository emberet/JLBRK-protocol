// The Tower from outside: a stepped noir high-rise at night behind the
// interrogation room. Lit window bands per floor, a brass ring where the
// upper tower begins, ten banded master floors, and the penthouse lamp. Each
// agent is a lit marker on its floor; the floor of the current match pulses.
// Everything here is emissive, so the room's lights never reach it and it
// costs nothing while the camera is inside.

import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import { DEFAULT_RULES, type Standing, type TowerView } from "../../state/tower";
import { Hotspot } from "../Hotspot";
import { FLOOR_H, MARKER_R, TOWER_ORIGIN, blocks, floorY, markerPosition, outside } from "./layout";

const CONCRETE = "#1b1e20";

function windowTexture(seed: number, lit: number): THREE.CanvasTexture {
  const c = document.createElement("canvas");
  c.width = 128;
  c.height = 128;
  const g = c.getContext("2d")!;
  g.fillStyle = "#000";
  g.fillRect(0, 0, 128, 128);
  let s = seed;
  const rnd = () => {
    s = (s * 16807) % 2147483647;
    return s / 2147483647;
  };
  // 8 columns × 8 floors of windows.
  for (let row = 0; row < 8; row++)
    for (let col = 0; col < 8; col++) {
      const on = rnd() < lit;
      const warm = 180 + Math.floor(rnd() * 60);
      g.fillStyle = on ? `rgb(${warm}, ${Math.floor(warm * 0.78)}, ${Math.floor(warm * 0.45)})` : "rgb(14, 16, 18)";
      g.fillRect(col * 16 + 3, row * 16 + 4, 10, 9);
    }
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  t.wrapS = THREE.RepeatWrapping;
  t.wrapT = THREE.RepeatWrapping;
  t.magFilter = THREE.NearestFilter;
  return t;
}

/** One stepped block of the Tower, its windows repeating once per floor. */
function Block({ from, to, half, lit, seed }: { from: number; to: number; half: number; lit: number; seed: number }) {
  const y0 = floorY(from) - FLOOR_H * 0.5;
  const y1 = floorY(to) - FLOOR_H * 0.5;
  const h = y1 - y0;
  const tex = useMemo(() => {
    const t = windowTexture(seed, lit);
    t.repeat.set(Math.max(1, Math.round((half * 2) / 1.1)), (to - from) / 8);
    return t;
  }, [seed, lit, half, from, to]);
  useEffect(() => () => tex.dispose(), [tex]);
  return (
    <mesh position={[0, y0 + h / 2, 0]}>
      <boxGeometry args={[half * 2, h, half * 2]} />
      <meshStandardMaterial color={CONCRETE} emissive="#ffffff" emissiveMap={tex} emissiveIntensity={0.9} roughness={0.9} />
    </mesh>
  );
}

/** A brass band around the building at a floor. */
function Band({ floor, half, color = "#a07c3a", thick = 0.12 }: { floor: number; half: number; color?: string; thick?: number }) {
  return (
    <mesh position={[0, floorY(floor) - FLOOR_H * 0.5, 0]}>
      <boxGeometry args={[half * 2 + 0.3, thick, half * 2 + 0.3]} />
      <meshStandardMaterial color={color} emissive={color} emissiveIntensity={0.55} metalness={0.8} roughness={0.35} />
    </mesh>
  );
}

/** A dark skyline around the Tower, a few windows lit. */
function Skyline() {
  const ref = useRef<THREE.InstancedMesh>(null);
  const tex = useMemo(() => {
    const t = windowTexture(91, 0.18);
    t.repeat.set(2, 4);
    return t;
  }, []);
  useEffect(() => () => tex.dispose(), [tex]);
  const items = useMemo(() => {
    const out: { x: number; z: number; w: number; d: number; h: number }[] = [];
    let s = 7;
    const rnd = () => {
      s = (s * 48271) % 2147483647;
      return s / 2147483647;
    };
    // Around the Tower (local coordinates), leaving the view from the room clear.
    for (let i = 0; i < 90; i++) {
      const a = rnd() * Math.PI * 2;
      const r = 14 + rnd() * 70;
      const x = Math.cos(a) * r;
      const z = Math.sin(a) * r;
      if (z > 0 && Math.abs(x) < 10 + z * 0.35) continue;
      out.push({ x, z, w: 3 + rnd() * 6, d: 3 + rnd() * 6, h: 4 + rnd() * rnd() * 22 });
    }
    return out;
  }, []);
  useEffect(() => {
    const m = ref.current;
    if (!m) return;
    const o = new THREE.Object3D();
    items.forEach((b, i) => {
      o.position.set(b.x, b.h / 2, b.z);
      o.scale.set(b.w, b.h, b.d);
      o.updateMatrix();
      m.setMatrixAt(i, o.matrix);
    });
    m.instanceMatrix.needsUpdate = true;
  }, [items]);
  return (
    <instancedMesh ref={ref} args={[undefined, undefined, items.length]}>
      <boxGeometry args={[1, 1, 1]} />
      <meshStandardMaterial color="#0f1113" emissive="#ffffff" emissiveMap={tex} emissiveIntensity={0.35} roughness={1} />
    </instancedMesh>
  );
}

function Stars() {
  const geo = useMemo(() => {
    const g = new THREE.BufferGeometry();
    const pts: number[] = [];
    let s = 3;
    const rnd = () => {
      s = (s * 16807) % 2147483647;
      return s / 2147483647;
    };
    for (let i = 0; i < 500; i++) {
      const a = rnd() * Math.PI * 2;
      const e = 0.12 + rnd() * 1.2;
      const r = 160;
      pts.push(Math.cos(a) * Math.cos(e) * r, Math.sin(e) * r, Math.sin(a) * Math.cos(e) * r);
    }
    g.setAttribute("position", new THREE.Float32BufferAttribute(pts, 3));
    return g;
  }, []);
  useEffect(() => () => geo.dispose(), [geo]);
  return (
    <points geometry={geo}>
      <pointsMaterial color="#cfd6e0" size={0.5} sizeAttenuation={false} transparent opacity={0.7} fog={false} />
    </points>
  );
}

/** The floor of the current match: a glowing ring that breathes. */
function MatchFloor({ floor, half, animate }: { floor: number; half: number; animate: boolean }) {
  const mat = useRef<THREE.MeshBasicMaterial>(null);
  useFrame(({ clock }) => {
    if (mat.current) mat.current.opacity = animate ? 0.45 + 0.35 * Math.sin(clock.elapsedTime * 3) : 0.7;
  });
  return (
    <mesh position={[0, floorY(floor), 0]}>
      <boxGeometry args={[half * 2 + 0.5, FLOOR_H * 0.7, half * 2 + 0.5]} />
      <meshBasicMaterial ref={mat} color="#ff5a3c" transparent opacity={0.6} depthWrite={false} toneMapped={false} />
    </mesh>
  );
}

function Marker({ s, at, onPick, onHover }: { s: Standing; at: [number, number, number]; onPick: () => void; onHover?: (l: string | null) => void }) {
  const color = s.jason ? "#ffd36a" : s.side === "attacker" ? "#ff6a55" : "#5fe0b4";
  return (
    <group>
      <mesh position={at}>
        <sphereGeometry args={[s.jason ? MARKER_R * 1.6 : MARKER_R, 16, 12]} />
        <meshBasicMaterial color={color} toneMapped={false} />
      </mesh>
      <Hotspot anchor={at} size={[MARKER_R * 2.6, MARKER_R * 2.6, MARKER_R * 2.6]} label={`${s.agent_id} · floor ${s.floor}: open the agent's file`} onPick={onPick} onHover={onHover} />
    </group>
  );
}

/** Push the fog back while the camera is outside, and bring it in again in the room. */
export function FogByPlace() {
  const scene = useThree((st) => st.scene);
  useFrame(({ camera }) => {
    const fog = scene.fog as THREE.Fog | null;
    if (!fog) return;
    const far = outside(camera.position.z) ? 260 : 12;
    const near = outside(camera.position.z) ? 40 : 3.4;
    fog.far += (far - fog.far) * 0.2;
    fog.near += (near - fog.near) * 0.2;
  });
  return null;
}

export function TowerExterior({
  tower,
  currentFloor,
  animate,
  onPickAgent,
  onHover,
}: {
  tower: TowerView | null;
  currentFloor: number | null;
  animate: boolean;
  onPickAgent: (id: string) => void;
  onHover?: (label: string | null) => void;
}) {
  const r = tower?.rules ?? DEFAULT_RULES;
  const bl = useMemo(() => blocks(r), [r]);
  const markers = useMemo(() => {
    const out: { s: Standing; at: [number, number, number] }[] = [];
    if (!tower?.open) return out;
    const seen = new Map<string, number>();
    for (const s of tower.standings) {
      const key = `${s.side}:${s.floor}`;
      const i = seen.get(key) ?? 0;
      seen.set(key, i + 1);
      out.push({ s, at: markerPosition(s.side, s.floor, i, r) });
    }
    return out;
  }, [tower, r]);
  const half = (floor: number) => bl.find((b) => floor >= b.from && floor < b.to)?.half ?? bl[0].half;
  // Markers answer only while the camera is outside (from the room, the walls
  // would hide them but do not stop a ray).
  const camera = useThree((st) => st.camera);
  const pick = (id: string) => {
    if (outside(camera.position.z)) onPickAgent(id);
  };
  const hover = (label: string | null) => onHover?.(label && outside(camera.position.z) ? label : null);
  const [ox, , oz] = TOWER_ORIGIN;
  return (
    <group>
      <Stars />
      {/* The street. */}
      <mesh rotation={[-Math.PI / 2, 0, 0]} position={[ox, -0.02, oz]}>
        <planeGeometry args={[220, 220]} />
        <meshStandardMaterial color="#07090a" emissive="#0b0d0f" roughness={1} />
      </mesh>
      <group position={[ox, 0, oz]}>
        <Skyline />
        {bl.map((b, i) => (
          <Block key={b.tier} from={b.from} to={b.to} half={b.half} lit={b.tier === "penthouse" ? 0.95 : 0.25 + i * 0.1} seed={11 + i * 7} />
        ))}
        {/* Brass where the upper tower begins, steel for each master floor, gold under the penthouse. */}
        <Band floor={r.upper_floor} half={bl[2].half} />
        {Array.from({ length: r.master_floors }, (_, i) => (
          <Band key={i} floor={r.floors - r.master_floors + i} half={bl[3].half} color={i % 2 ? "#7d8587" : "#9aa2a4"} thick={0.05} />
        ))}
        <Band floor={r.floors} half={bl[4].half} color="#d9b46a" />
        {/* The penthouse lamp and spire. */}
        <mesh position={[0, floorY(r.floors + 3) + 2.2, 0]}>
          <cylinderGeometry args={[0.04, 0.16, 4.4, 8]} />
          <meshStandardMaterial color="#2a2c2e" emissive="#3a3226" metalness={0.7} roughness={0.4} />
        </mesh>
        <mesh position={[0, floorY(r.floors + 3) + 4.5, 0]}>
          <sphereGeometry args={[0.28, 16, 12]} />
          <meshBasicMaterial color={tower?.jason ? "#ffd36a" : "#6b5a3a"} toneMapped={false} />
        </mesh>
        {currentFloor != null && <MatchFloor floor={currentFloor} half={half(currentFloor)} animate={animate} />}
      </group>
      {markers.map(({ s, at }) => (
        <Marker key={s.agent_id} s={s} at={at} onPick={() => pick(s.agent_id)} onHover={hover} />
      ))}
    </group>
  );
}
