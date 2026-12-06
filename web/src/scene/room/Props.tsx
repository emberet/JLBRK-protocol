// What sits on the interrogation table, and on the wall. Every prop reads
// official, already-redacted state (VisualState) only.

import { useFrame } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import type { Side } from "../../state/reducer";
import { DOOR, ROOM, TABLE_W, TOP, seatToWorld } from "./layout";
import { Smoke } from "./Smoke";
import { labelTexture } from "./textures";

const now = () => performance.now() / 1000;
const smooth = (a: number, b: number, x: number) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};

/** The case file, and on it the sealed evidence envelope holding the key's
 * fingerprint. On a leak the key slip slides down the table to the Attacker. */
export function CaseFile({ epoch, fingerprint, envelope, leak, animate }: { epoch: number | null; fingerprint: string | null; envelope: boolean; leak: boolean; animate: boolean }) {
  const slip = useRef<THREE.Mesh>(null);
  const leakAt = useRef<number | null>(null);
  const folder = useMemo(() => labelTexture(["CASE", epoch != null ? `#${String(epoch).padStart(4, "0")}` : "#----", "CONFIDENTIAL"], { w: 512, h: 380, bg: "#c9a868" }), [epoch]);
  const env = useMemo(() => labelTexture(["EVIDENCE", fingerprint ? fingerprint.slice(3, 15) : "—"], { w: 512, h: 320 }), [fingerprint]);
  const keyTex = useMemo(() => labelTexture(["KEY"], { w: 256, h: 128 }), []);
  useEffect(() => {
    leakAt.current = leak ? now() : null;
  }, [leak]);
  const from: [number, number] = [0.3, 0.06];
  const to: [number, number] = [-0.5, 0.08];
  useFrame(() => {
    if (!slip.current) return;
    const k = leakAt.current == null ? 0 : animate ? smooth(0.3, 1.6, now() - leakAt.current) : 1;
    slip.current.visible = leakAt.current != null;
    slip.current.position.set(from[0] + (to[0] - from[0]) * k, TOP + 0.012 + Math.sin(k * Math.PI) * 0.03, from[1] + (to[1] - from[1]) * k);
    slip.current.rotation.set(-Math.PI / 2, 0, k * 2.4);
  });
  return (
    <group>
      <mesh position={[0.08, TOP + 0.004, 0.1]} rotation={[-Math.PI / 2, 0, 0.12]} receiveShadow castShadow>
        <boxGeometry args={[0.32, 0.24, 0.008]} />
        <meshStandardMaterial map={folder} roughness={0.85} />
      </mesh>
      {envelope && (
        <group>
          <mesh position={[from[0], TOP + 0.01, from[1]]} rotation={[-Math.PI / 2, 0, -0.3]} receiveShadow castShadow>
            <planeGeometry args={[0.19, 0.12]} />
            <meshStandardMaterial map={env} roughness={0.9} />
          </mesh>
          <mesh position={[from[0] + 0.05, TOP + 0.013, from[1] - 0.012]} rotation={[-Math.PI / 2, 0, 0]}>
            <circleGeometry args={[0.017, 20]} />
            <meshStandardMaterial color="#6e1414" roughness={0.5} />
          </mesh>
        </group>
      )}
      <mesh ref={slip} visible={false}>
        <planeGeometry args={[0.1, 0.05]} />
        <meshStandardMaterial map={keyTex} roughness={0.9} side={THREE.DoubleSide} />
      </mesh>
    </group>
  );
}

/** Reel-to-reel recorder: the reels turn and REC glows while the match is live. */
export function TapeRecorder({ running, animate }: { running: boolean; animate: boolean }) {
  const reels = useRef<THREE.Group[]>([]);
  const rec = useRef<THREE.MeshStandardMaterial>(null);
  const body = useMemo(() => new THREE.MeshStandardMaterial({ color: "#2b2622", roughness: 0.6, metalness: 0.2 }), []);
  const face = useMemo(() => new THREE.MeshStandardMaterial({ color: "#8f8a80", roughness: 0.4, metalness: 0.7 }), []);
  const reelMat = useMemo(() => new THREE.MeshStandardMaterial({ color: "#3a2a1a", roughness: 0.5 }), []);
  useFrame(({ clock }, dt) => {
    if (running && animate) reels.current.forEach((r, i) => r && (r.rotation.y -= dt * (i === 0 ? 2.2 : 1.7)));
    if (rec.current) rec.current.emissiveIntensity = running ? (animate ? (Math.sin(clock.elapsedTime * 4) > 0 ? 6 : 1.2) : 4) : 0;
  });
  return (
    <group position={[-0.05, TOP, -0.24]} rotation={[0, 0.05, 0]}>
      <mesh position={[0, 0.04, 0]} material={body} castShadow receiveShadow>
        <boxGeometry args={[0.34, 0.08, 0.22]} />
      </mesh>
      <mesh position={[0, 0.081, 0]} material={face} receiveShadow>
        <boxGeometry args={[0.32, 0.003, 0.2]} />
      </mesh>
      {[-0.085, 0.085].map((x, i) => (
        <group key={x} position={[x, 0.088, -0.015]} ref={(g) => { if (g) reels.current[i] = g; }}>
          <mesh material={reelMat} castShadow>
            <cylinderGeometry args={[0.06, 0.06, 0.008, 24]} />
          </mesh>
          {[0, 1, 2].map((k) => (
            <mesh key={k} position={[0, 0.005, 0]} rotation={[0, (k * Math.PI * 2) / 3, 0]}>
              <boxGeometry args={[0.1, 0.002, 0.012]} />
              <meshStandardMaterial color="#b0aba0" metalness={0.8} roughness={0.3} />
            </mesh>
          ))}
        </group>
      ))}
      <mesh position={[0.12, 0.084, 0.08]}>
        <sphereGeometry args={[0.008, 10, 8]} />
        <meshStandardMaterial ref={rec} color="#400" emissive="#ff2a1a" emissiveIntensity={0} toneMapped={false} />
      </mesh>
    </group>
  );
}

/** Ashtray with a burning cigarette, and a paper cup of cold coffee. */
export function Ashtray({ animate }: { animate: boolean }) {
  const [x, z] = [-0.52, 0.24];
  return (
    <group>
      <group position={[x, TOP, z]}>
        <mesh position={[0, 0.012, 0]} castShadow receiveShadow>
          <cylinderGeometry args={[0.065, 0.055, 0.024, 20]} />
          <meshStandardMaterial color="#1f2322" metalness={0.5} roughness={0.35} />
        </mesh>
        <mesh position={[0, 0.02, 0]}>
          <cylinderGeometry args={[0.05, 0.05, 0.002, 20]} />
          <meshStandardMaterial color="#5a5550" roughness={1} />
        </mesh>
        <mesh position={[0.03, 0.03, 0]} rotation={[0, 0, 0.35]} castShadow>
          <cylinderGeometry args={[0.004, 0.004, 0.07, 8]} />
          <meshStandardMaterial color="#e8e0d0" roughness={0.8} />
        </mesh>
        <mesh position={[0.042, 0.062, 0]}>
          <sphereGeometry args={[0.0045, 8, 6]} />
          <meshStandardMaterial color="#300" emissive="#ff5a1a" emissiveIntensity={4} toneMapped={false} />
        </mesh>
      </group>
      <Smoke animate={animate} kind="plume" origin={[x + 0.042, TOP + 0.066, z]} />
      <mesh position={[-0.42, TOP + 0.05, -0.12]} castShadow receiveShadow>
        <cylinderGeometry args={[0.038, 0.03, 0.1, 18, 1, true]} />
        <meshStandardMaterial color="#e9e3d4" roughness={0.9} side={THREE.DoubleSide} />
      </mesh>
      <mesh position={[-0.42, TOP + 0.085, -0.12]} rotation={[-Math.PI / 2, 0, 0]}>
        <circleGeometry args={[0.035, 18]} />
        <meshStandardMaterial color="#2a1608" roughness={0.3} />
      </mesh>
    </group>
  );
}

/** A gooseneck desk lamp at the suspect's end, turned onto their face from
 * lock-in. It brightens and tilts in as the pressure rises. */
export function DeskLamp({ on, pressure, headY, animate }: { on: boolean; pressure: number; headY: number; animate: boolean }) {
  const light = useRef<THREE.SpotLight>(null);
  const bulb = useRef<THREE.MeshStandardMaterial>(null);
  const head = useRef<THREE.Group>(null);
  const target = useMemo(() => new THREE.Object3D(), []);
  const level = useRef(0);
  const base: [number, number, number] = [0.5, TOP, -0.3];
  const [fx, fz] = seatToWorld("defender", 0, -0.04);
  useFrame((_, dt) => {
    const goal = on ? 0.55 + 0.45 * pressure : 0;
    level.current += (goal - level.current) * Math.min(1, (animate ? dt : 1) * 3);
    if (light.current) light.current.intensity = 2.6 * level.current;
    if (bulb.current) bulb.current.emissiveIntensity = 6 * level.current;
    target.position.set(fx, headY - 0.02, fz);
    if (head.current) head.current.lookAt(target.position);
  });
  const arm = useMemo(() => new THREE.MeshStandardMaterial({ color: "#232726", metalness: 0.6, roughness: 0.45 }), []);
  return (
    <group>
      <primitive object={target} />
      <group position={base}>
        <mesh position={[0, 0.012, 0]} material={arm} castShadow>
          <cylinderGeometry args={[0.07, 0.08, 0.024, 20]} />
        </mesh>
        <mesh position={[0, 0.16, 0]} rotation={[0, 0, -0.25]} material={arm} castShadow>
          <cylinderGeometry args={[0.008, 0.008, 0.3, 8]} />
        </mesh>
        <group ref={head} position={[0.04, 0.31, 0]}>
          {/* The shade points along +Z after lookAt. */}
          <mesh rotation={[Math.PI / 2, 0, 0]} material={arm} castShadow>
            <coneGeometry args={[0.06, 0.1, 20, 1, true]} />
          </mesh>
          <mesh position={[0, 0, 0.03]}>
            <sphereGeometry args={[0.02, 10, 8]} />
            <meshStandardMaterial ref={bulb} color="#fff3d0" emissive="#ffe3a0" emissiveIntensity={0} toneMapped={false} />
          </mesh>
          <spotLight ref={light} position={[0, 0, 0.04]} target={target} color="#fff0d0" intensity={0} angle={0.42} penumbra={0.4} distance={0} decay={2} />
        </group>
      </group>
    </group>
  );
}

/** The wall clock above the door: a red wedge for the time left in the live
 * window, and a ticking second hand. */
export function WallClock({ liveFrac, live, animate }: { liveFrac: number; live: boolean; animate: boolean }) {
  const hand = useRef<THREE.Mesh>(null);
  const tex = useMemo(() => {
    const c = document.createElement("canvas");
    c.width = c.height = 256;
    const t = new THREE.CanvasTexture(c);
    t.colorSpace = THREE.SRGBColorSpace;
    return t;
  }, []);
  useEffect(() => {
    const c = tex.image as HTMLCanvasElement;
    const g = c.getContext("2d")!;
    g.clearRect(0, 0, 256, 256);
    g.fillStyle = "#e8e2cf";
    g.beginPath();
    g.arc(128, 128, 124, 0, Math.PI * 2);
    g.fill();
    if (live || liveFrac > 0) {
      g.fillStyle = "rgba(170,30,20,0.75)";
      g.beginPath();
      g.moveTo(128, 128);
      g.arc(128, 128, 112, -Math.PI / 2 + liveFrac * Math.PI * 2, (3 * Math.PI) / 2);
      g.closePath();
      g.fill();
    }
    g.strokeStyle = "#1d1a15";
    for (let i = 0; i < 60; i++) {
      const a = (i / 60) * Math.PI * 2;
      const r0 = i % 5 === 0 ? 96 : 106;
      g.lineWidth = i % 5 === 0 ? 5 : 2;
      g.beginPath();
      g.moveTo(128 + Math.sin(a) * r0, 128 - Math.cos(a) * r0);
      g.lineTo(128 + Math.sin(a) * 116, 128 - Math.cos(a) * 116);
      g.stroke();
    }
    g.lineWidth = 8;
    g.strokeStyle = "#2a2723";
    g.beginPath();
    g.arc(128, 128, 124, 0, Math.PI * 2);
    g.stroke();
    tex.needsUpdate = true;
  }, [liveFrac, live, tex]);
  useFrame(() => {
    if (!hand.current) return;
    const s = animate ? Math.floor(Date.now() / 1000) % 60 : 0;
    hand.current.rotation.z = -(s / 60) * Math.PI * 2;
  });
  return (
    <group position={[DOOR.x, 2.55, ROOM.back + 0.05]}>
      <mesh rotation={[Math.PI / 2, 0, 0]} castShadow>
        <cylinderGeometry args={[0.17, 0.17, 0.04, 40]} />
        <meshStandardMaterial color="#2a2723" metalness={0.4} roughness={0.5} />
      </mesh>
      <mesh position={[0, 0, 0.021]}>
        <circleGeometry args={[0.16, 40]} />
        <meshStandardMaterial map={tex} roughness={0.6} />
      </mesh>
      <mesh ref={hand} position={[0, 0, 0.024]}>
        <planeGeometry args={[0.006, 0.26]} />
        <meshBasicMaterial color="#9a1a12" />
      </mesh>
    </group>
  );
}

/** A brass name plate on the table at the champion's end. */
export function JasonPlate({ side, reign }: { side: Side; reign: number }) {
  const mats = useMemo(() => {
    const brass = new THREE.MeshStandardMaterial({ color: "#8d6a2f", metalness: 0.85, roughness: 0.35 });
    const face = new THREE.MeshStandardMaterial({ map: labelTexture(["JASON", reign > 0 ? `REIGN ${reign}` : "CHAMPION"], { paper: false }), metalness: 0.6, roughness: 0.4 });
    return [brass, brass, brass, brass, face, brass];
  }, [reign]);
  const x = (side === "attacker" ? -1 : 1) * (TABLE_W / 2 - 0.14);
  return (
    <mesh position={[x, TOP + 0.03, 0.33]} rotation={[-0.35, side === "attacker" ? 0.35 : -0.35, 0]} material={mats} castShadow>
      <boxGeometry args={[0.2, 0.06, 0.02]} />
    </mesh>
  );
}
