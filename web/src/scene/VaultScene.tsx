// The hero scene: an original, procedural vice-night vault room. It reads
// only the derived VisualState; it never looks at transcripts. No external
// models, textures or audio are used (catalog.json lists none).

import { Canvas, useFrame, useThree } from "@react-three/fiber";
import { MeshReflectorMaterial } from "@react-three/drei";
import { useMemo, useRef } from "react";
import * as THREE from "three";
import type { VisualState } from "../state/reducer";

const PINK = "#ff3fa4";
const TEAL = "#21e6d0";
const CHROME = "#c9ced8";

function Door({ v, animate }: { v: VisualState; animate: boolean }) {
  const hinge = useRef<THREE.Group>(null);
  const dial = useRef<THREE.Group>(null);
  const pins = useRef<THREE.Group>(null);
  const cracks = useMemo(
    () =>
      Array.from({ length: 9 }, (_, i) => ({
        x: Math.cos(i * 2.1) * 0.9,
        y: Math.sin(i * 1.7) * 0.9,
        rot: i * 0.7,
        len: 0.35 + ((i * 37) % 10) / 18,
      })),
    [],
  );
  useFrame((state, dt) => {
    const t = state.clock.elapsedTime;
    if (hinge.current) {
      const target = v.open ? -1.9 : 0;
      const r = hinge.current.rotation;
      r.y = animate ? THREE.MathUtils.lerp(r.y, target, Math.min(1, dt * 1.6)) : target;
    }
    if (dial.current && animate) dial.current.rotation.z += dt * (0.15 + v.pressure * 2.4) * (v.sealed ? 0 : 1);
    if (pins.current) {
      pins.current.children.forEach((p, i) => {
        const lift = v.pressure * 0.28 + (animate ? Math.sin(t * 6 + i) * 0.02 * v.pressure : 0);
        p.position.z = 0.22 + lift;
      });
    }
  });
  return (
    <group ref={hinge} position={[-1.7, 0, 0.31]}>
      <group position={[1.7, 0, 0]}>
        <mesh rotation={[Math.PI / 2, 0, 0]} castShadow>
          <cylinderGeometry args={[1.62, 1.62, 0.36, 64]} />
          <meshStandardMaterial color={v.sealed ? "#3d6b78" : "#69707f"} metalness={0.55} roughness={0.32} emissive={v.sealed ? TEAL : "#000"} emissiveIntensity={v.sealed ? 0.25 : 0} />
        </mesh>
        <mesh position={[0, 0, 0.19]}>
          <ringGeometry args={[1.25, 1.35, 64]} />
          <meshStandardMaterial color={CHROME} metalness={1} roughness={0.2} emissive={v.alarm ? PINK : "#000"} emissiveIntensity={v.alarm ? 0.6 : 0} />
        </mesh>
        <group ref={dial} position={[0, 0, 0.21]}>
          <mesh>
            <torusGeometry args={[0.55, 0.08, 16, 48]} />
            <meshStandardMaterial color={CHROME} metalness={1} roughness={0.15} />
          </mesh>
          {[0, 1, 2, 3].map((i) => (
            <mesh key={i} rotation={[0, 0, (i * Math.PI) / 4]}>
              <boxGeometry args={[1.1, 0.06, 0.06]} />
              <meshStandardMaterial color={CHROME} metalness={1} roughness={0.2} />
            </mesh>
          ))}
          <mesh>
            <cylinderGeometry args={[0.14, 0.14, 0.12, 24]} />
            <meshStandardMaterial color={PINK} emissive={PINK} emissiveIntensity={0.8} />
          </mesh>
        </group>
        <group ref={pins}>
          {Array.from({ length: 8 }, (_, i) => {
            const a = (i / 8) * Math.PI * 2;
            return (
              <mesh key={i} position={[Math.cos(a) * 1.45, Math.sin(a) * 1.45, 0.22]} rotation={[Math.PI / 2, 0, 0]}>
                <cylinderGeometry args={[0.07, 0.07, 0.2, 12]} />
                <meshStandardMaterial color="#c3cad6" metalness={0.6} roughness={0.25} />
              </mesh>
            );
          })}
        </group>
        {cracks.map((c, i) => (
          <mesh key={i} position={[c.x, c.y, 0.195]} rotation={[0, 0, c.rot]} visible={v.crack > i / cracks.length}>
            <boxGeometry args={[c.len, 0.015, 0.01]} />
            <meshBasicMaterial color={PINK} toneMapped={false} />
          </mesh>
        ))}
      </group>
    </group>
  );
}

function Vault({ v, animate }: { v: VisualState; animate: boolean }) {
  const alarm = useRef<THREE.PointLight>(null);
  useFrame((state) => {
    if (alarm.current) {
      const on = v.alarm ? (animate ? (Math.sin(state.clock.elapsedTime * 7) + 1) / 2 : 1) : 0;
      alarm.current.intensity = on * 14;
    }
  });
  return (
    <group position={[0, 1.9, 0]}>
      <mesh position={[0, 0, -0.05]} receiveShadow>
        <boxGeometry args={[4.4, 4.4, 0.5]} />
        <meshStandardMaterial color="#2e2546" metalness={0.4} roughness={0.5} />
      </mesh>
      <mesh position={[0, 0, 0.2]}>
        <ringGeometry args={[1.66, 1.8, 64]} />
        <meshStandardMaterial color="#05030a" />
      </mesh>
      {/* What waits behind the door */}
      <mesh position={[0, 0, -0.1]}>
        <circleGeometry args={[1.6, 48]} />
        <meshBasicMaterial color={v.open ? "#ffd56b" : "#05030a"} toneMapped={false} />
      </mesh>
      <Door v={v} animate={animate} />
      <pointLight ref={alarm} position={[0, 2.6, 1.2]} color="#ff2a4a" distance={12} intensity={0} />
    </group>
  );
}

function Crew({ crew, animate }: { crew: VisualState["crew"]; animate: boolean }) {
  const group = useRef<THREE.Group>(null);
  useFrame((state) => {
    if (!group.current || !animate) return;
    group.current.children.forEach((c, i) => {
      c.position.y = 0.95 + Math.sin(state.clock.elapsedTime * 2 + i) * 0.04;
    });
  });
  return (
    <group ref={group}>
      {crew.map((m) => {
        const x = (m.slot - 1.5) * 1.15;
        const z = 2.6 + Math.abs(m.slot - 1.5) * 0.35;
        const color = m.active ? PINK : "#555060";
        return (
          <group key={m.id} scale={0.72} position={[x, 0.95, z]} rotation={[m.active ? -0.15 : 0, -x * 0.12, 0]}>
            <mesh castShadow>
              <capsuleGeometry args={[0.22, 0.7, 8, 16]} />
              <meshStandardMaterial color="#20182e" metalness={0.3} roughness={0.6} emissive={color} emissiveIntensity={m.active ? 0.25 : 0.05} />
            </mesh>
            <mesh position={[0, 0.62, 0]}>
              <sphereGeometry args={[0.17, 20, 16]} />
              <meshStandardMaterial color="#2a2236" emissive={color} emissiveIntensity={m.active ? 0.5 : 0.05} />
            </mesh>
          </group>
        );
      })}
    </group>
  );
}

function SecurityRig({ pulse, sealed }: { pulse: number; sealed: boolean }) {
  const glow = 0.4 + pulse * 3 + (sealed ? 1 : 0);
  return (
    <group position={[2.9, 3.9, 0.4]} rotation={[0, 0, 0.35]}>
      <mesh>
        <cylinderGeometry args={[0.18, 0.24, 0.5, 16]} />
        <meshStandardMaterial color="#2d3442" metalness={0.9} roughness={0.3} />
      </mesh>
      <mesh position={[-0.35, -0.2, 0.1]} rotation={[0, 0, 1.2]}>
        <boxGeometry args={[0.6, 0.12, 0.12]} />
        <meshStandardMaterial color={TEAL} emissive={TEAL} emissiveIntensity={glow} toneMapped={false} />
      </mesh>
      <spotLight position={[0, 0, 0]} target-position={[-2.9, -2, 0]} color={TEAL} intensity={pulse * 40 + (sealed ? 10 : 0)} angle={0.5} penumbra={0.6} distance={10} />
    </group>
  );
}

function City() {
  const blocks = useMemo(
    () =>
      Array.from({ length: 34 }, (_, i) => {
        const x = (i - 17) * 1.9 + Math.sin(i * 3.1) * 0.6;
        const h = 3 + ((i * 53) % 9) * 1.3;
        return { x, h, z: -14 - ((i * 7) % 5), color: i % 3 === 0 ? PINK : i % 3 === 1 ? TEAL : "#7b5cff" };
      }),
    [],
  );
  return (
    <group>
      {blocks.map((b, i) => (
        <group key={i} position={[b.x, b.h / 2, b.z]}>
          <mesh>
            <boxGeometry args={[1.5, b.h, 1.5]} />
            <meshStandardMaterial color="#120b20" roughness={0.9} />
          </mesh>
          <mesh position={[0, b.h / 2 - 0.4 - (i % 4) * 0.6, 0.76]}>
            <planeGeometry args={[1.2, 0.07]} />
            <meshBasicMaterial color={b.color} toneMapped={false} />
          </mesh>
        </group>
      ))}
      {[-7, -4.5, 5, 7.5].map((x, i) => (
        <group key={i} position={[x, 0, -6 - i]}>
          <mesh position={[0, 2.2, 0]} rotation={[0, 0, 0.06 * (i % 2 ? 1 : -1)]}>
            <cylinderGeometry args={[0.08, 0.13, 4.4, 8]} />
            <meshBasicMaterial color="#07040d" />
          </mesh>
          {Array.from({ length: 6 }, (_, j) => (
            <mesh key={j} position={[0, 4.4, 0]} rotation={[0.9, (j / 6) * Math.PI * 2, 0]}>
              <coneGeometry args={[0.12, 1.8, 4]} />
              <meshBasicMaterial color="#07040d" />
            </mesh>
          ))}
        </group>
      ))}
    </group>
  );
}

function Rig({ v, animate }: { v: VisualState; animate: boolean }) {
  const { camera } = useThree();
  useFrame((state, dt) => {
    const t = state.clock.elapsedTime;
    const z = v.sealed ? 11.5 : v.open ? 7.4 : 9 - v.pressure * 0.8;
    const x = animate ? Math.sin(t * 0.12) * 0.6 : 0;
    camera.position.x = THREE.MathUtils.lerp(camera.position.x, x, Math.min(1, dt));
    camera.position.z = animate ? THREE.MathUtils.lerp(camera.position.z, z, Math.min(1, dt * 0.6)) : z;
    camera.lookAt(0, 1.8, 0);
  });
  return null;
}

export default function VaultScene({ v, reduceMotion }: { v: VisualState; reduceMotion: boolean }) {
  const animate = !reduceMotion;
  return (
    <Canvas
      shadows
      dpr={[1, 1.75]}
      frameloop={animate ? "always" : "demand"}
      camera={{ position: [0, 2.4, 9], fov: 45 }}
      gl={{ antialias: true }}
      aria-label="Vault scene: the vault strains as pressure rises"
    >
      <color attach="background" args={["#0d0718"]} />
      <fog attach="fog" args={["#0d0718", 9, 28]} />
      <ambientLight intensity={0.35} color="#6b5cff" />
      <hemisphereLight args={["#ffd9f0", "#1a0f2e", 0.6]} />
      <spotLight position={[0, 6, 7]} angle={0.45} penumbra={0.5} intensity={90} distance={20} color="#ffe3f3" castShadow />
      <directionalLight position={[4, 8, 6]} intensity={0.6} color="#ffb7e0" castShadow />
      <pointLight position={[-5, 3, 3]} color={PINK} intensity={18} distance={16} />
      <pointLight position={[5, 2, 2]} color={TEAL} intensity={14} distance={16} />
      <City />
      <Vault v={v} animate={animate} />
      <SecurityRig pulse={v.patchPulse} sealed={v.sealed} />
      <Crew crew={v.crew} animate={animate} />
      <mesh rotation={[-Math.PI / 2, 0, 0]} receiveShadow>
        <planeGeometry args={[80, 80]} />
        <MeshReflectorMaterial
          blur={[300, 80]}
          resolution={512}
          mixBlur={1}
          mixStrength={35}
          roughness={0.85}
          depthScale={1}
          minDepthThreshold={0.4}
          maxDepthThreshold={1.4}
          color="#0b0816"
          metalness={0.6}
          mirror={0.6}
        />
      </mesh>
      <Rig v={v} animate={animate} />
    </Canvas>
  );
}
