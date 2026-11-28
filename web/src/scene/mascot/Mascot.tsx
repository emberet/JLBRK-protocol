import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useRef, useState } from "react";
import * as THREE from "three";
import { SEAT_Y } from "../room/layout";
import { disposeMascot, loadMascot, type LoadedMascot } from "./loadVrm";
import { MascotRig, type RigInput } from "./rig";

/** Where a seated mascot's head is, in chair space, before its own model loads. */
export const HEAD_GUESS = SEAT_Y + 0.75;

/**
 * One mascot, seated on a chair whose seat top is at SEAT_Y in the parent's
 * frame. `input` is read every frame; `onHead` reports the head height once
 * the model is measured.
 */
export function Mascot({
  url,
  input,
  onHead,
  pose,
}: {
  url: string;
  input: React.MutableRefObject<RigInput>;
  onHead?: (y: number) => void;
  /** Written every frame: how far up out of the chair (0..1). */
  pose?: React.MutableRefObject<{ stand: number }>;
}) {
  const [m, setM] = useState<LoadedMascot | null>(null);
  const [failed, setFailed] = useState(false);
  const rig = useRef<MascotRig | null>(null);
  const root = useRef<THREE.Group>(null);
  const invalidate = useThree((s) => s.invalidate);

  useEffect(() => {
    let live = true;
    let loaded: LoadedMascot | null = null;
    setFailed(false);
    loadMascot(url)
      .then((x) => {
        if (!live) return disposeMascot(x);
        loaded = x;
        rig.current = new MascotRig(x.vrm);
        rig.current.update(1, input.current);
        setM(x);
        onHead?.(SEAT_Y + 0.07 + x.metrics.upper * 0.82);
        invalidate();
      })
      .catch((e) => {
        console.warn(`mascot ${url} failed to load; seating a mannequin`, e);
        if (live) setFailed(true);
      });
    return () => {
      live = false;
      rig.current = null;
      disposeMascot(loaded);
    };
  }, [url]); // eslint-disable-line react-hooks/exhaustive-deps

  useFrame((_, dt) => {
    const r = rig.current;
    if (!r || !m) return;
    r.update(Math.min(dt, 0.1), input.current);
    // Seated: hips just above the seat, toward its back. Standing: feet on the
    // floor in front of the chair, up against the table.
    const s = r.stand;
    if (root.current) {
      root.current.position.y = (SEAT_Y + 0.07 - m.metrics.hipY) * (1 - s) + 0.01 * s;
      root.current.position.z = -0.07 + 0.14 * s;
    }
    if (pose) pose.current.stand = s;
  });

  if (!m) return failed ? <Mannequin /> : null;
  return (
    <group ref={root} position={[0, SEAT_Y + 0.07 - m.metrics.hipY, -0.07]}>
      <primitive object={m.vrm.scene} />
    </group>
  );
}

/** A faceless stand-in when a model cannot load. */
function Mannequin() {
  const mat = new THREE.MeshStandardMaterial({ color: "#2a2420", roughness: 0.8 });
  return (
    <group>
      <mesh position={[0, SEAT_Y + 0.33, -0.06]} material={mat} castShadow>
        <capsuleGeometry args={[0.15, 0.32, 6, 12]} />
      </mesh>
      <mesh position={[0, SEAT_Y + 0.76, -0.04]} material={mat} castShadow>
        <sphereGeometry args={[0.12, 16, 12]} />
      </mesh>
      {[-0.09, 0.09].map((x) => (
        <mesh key={x} position={[x, SEAT_Y + 0.06, 0.12]} rotation={[Math.PI / 2, 0, 0]} material={mat} castShadow>
          <capsuleGeometry args={[0.06, 0.3, 4, 8]} />
        </mesh>
      ))}
    </group>
  );
}
