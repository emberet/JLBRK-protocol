import { useMemo } from "react";
import * as THREE from "three";
import { SEAT_Y } from "./layout";
import { steelTexture } from "./textures";

let shared: { frame: THREE.MeshStandardMaterial; seat: THREE.MeshStandardMaterial } | null = null;
function materials() {
  shared ??= {
    frame: new THREE.MeshStandardMaterial({ color: "#4a504e", metalness: 0.75, roughness: 0.45 }),
    seat: new THREE.MeshStandardMaterial({ map: steelTexture(), color: "#6f7672", metalness: 0.55, roughness: 0.6 }),
  };
  return shared;
}

function Tube({ from, to, r = 0.013, mat }: { from: [number, number, number]; to: [number, number, number]; r?: number; mat: THREE.Material }) {
  const a = new THREE.Vector3(...from);
  const b = new THREE.Vector3(...to);
  const mid = a.clone().add(b).multiplyScalar(0.5);
  const dir = b.clone().sub(a);
  const q = new THREE.Quaternion().setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir.clone().normalize());
  return (
    <mesh position={mid} quaternion={q} material={mat} castShadow>
      <cylinderGeometry args={[r, r, dir.length(), 8]} />
    </mesh>
  );
}

/** A steel interrogation chair: tube frame, pressed-steel seat and back.
 * Local +Z is the front of the seat. */
export function Chair() {
  const { frame, seat } = useMemo(materials, []);
  const y = SEAT_Y - 0.03;
  return (
    <group>
      <mesh position={[0, SEAT_Y - 0.015, 0.01]} castShadow receiveShadow material={seat}>
        <boxGeometry args={[0.44, 0.03, 0.42]} />
      </mesh>
      {/* Front legs, and back legs that run up into the back posts */}
      <Tube from={[-0.2, 0, 0.19]} to={[-0.2, y, 0.19]} mat={frame} />
      <Tube from={[0.2, 0, 0.19]} to={[0.2, y, 0.19]} mat={frame} />
      <Tube from={[-0.2, 0, -0.2]} to={[-0.2, 0.92, -0.22]} mat={frame} />
      <Tube from={[0.2, 0, -0.2]} to={[0.2, 0.92, -0.22]} mat={frame} />
      <Tube from={[-0.2, 0.15, 0.19]} to={[-0.2, 0.15, -0.2]} mat={frame} r={0.009} />
      <Tube from={[0.2, 0.15, 0.19]} to={[0.2, 0.15, -0.2]} mat={frame} r={0.009} />
      <Tube from={[-0.2, 0.15, 0.19]} to={[0.2, 0.15, 0.19]} mat={frame} r={0.009} />
      {/* Backrest panel */}
      <mesh position={[0, 0.8, -0.215]} rotation={[-0.08, 0, 0]} castShadow material={seat}>
        <boxGeometry args={[0.42, 0.2, 0.02]} />
      </mesh>
    </group>
  );
}
