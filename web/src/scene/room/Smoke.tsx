import { useFrame } from "@react-three/fiber";
import { useMemo, useRef } from "react";
import * as THREE from "three";

/** A soft, lumpy puff for smoke sprites. */
function puffTexture() {
  const c = document.createElement("canvas");
  c.width = c.height = 128;
  const g = c.getContext("2d")!;
  for (let i = 0; i < 9; i++) {
    const x = 40 + Math.random() * 48;
    const y = 40 + Math.random() * 48;
    const r = 22 + Math.random() * 26;
    const grd = g.createRadialGradient(x, y, 0, x, y, r);
    grd.addColorStop(0, "rgba(255,255,255,0.22)");
    grd.addColorStop(1, "rgba(255,255,255,0)");
    g.fillStyle = grd;
    g.fillRect(0, 0, 128, 128);
  }
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

let puff: THREE.CanvasTexture | null = null;

interface Puff {
  sprite: THREE.Sprite;
  x: number;
  z: number;
  y: number;
  speed: number;
  spin: number;
  phase: number;
}

/**
 * Smoke drifting up through a region. `kind` "room" hangs in the lamp's beam;
 * "plume" is the thin column off a cigarette at `origin`.
 */
export function Smoke({ animate, kind = "room", origin = [0, 0, 0], count = kind === "room" ? 40 : 14 }: { animate: boolean; kind?: "room" | "plume"; origin?: [number, number, number]; count?: number }) {
  const group = useRef<THREE.Group>(null);
  const puffs = useMemo<Puff[]>(() => {
    puff ??= puffTexture();
    return Array.from({ length: count }, (_, i) => {
      const mat = new THREE.SpriteMaterial({ map: puff, color: kind === "room" ? "#c9b9a0" : "#d8d0c4", transparent: true, depthWrite: false, opacity: 0 });
      const sprite = new THREE.Sprite(mat);
      const r = kind === "room" ? Math.sqrt(Math.random()) * 0.9 : 0;
      const a = Math.random() * Math.PI * 2;
      return {
        sprite,
        x: Math.cos(a) * r,
        z: Math.sin(a) * r,
        y: Math.random(),
        speed: kind === "room" ? 0.006 + Math.random() * 0.01 : 0.09 + Math.random() * 0.05,
        spin: (Math.random() - 0.5) * 0.2,
        phase: i * 1.37,
      };
    });
  }, [count, kind]);

  useFrame(({ clock }, dt) => {
    const t = clock.elapsedTime;
    for (const p of puffs) {
      if (animate) p.y = (p.y + p.speed * dt) % 1;
      const s = p.sprite;
      const mat = s.material as THREE.SpriteMaterial;
      if (kind === "room") {
        s.position.set(p.x + Math.sin(t * 0.07 + p.phase) * 0.25, 0.9 + p.y * 1.0, p.z + Math.cos(t * 0.05 + p.phase) * 0.2);
        const size = 0.9 + p.y * 0.8;
        s.scale.set(size, size, 1);
        mat.opacity = 0.07 * Math.sin(p.y * Math.PI);
      } else {
        const sway = Math.sin(t * 1.3 + p.phase + p.y * 6) * 0.04 * p.y;
        s.position.set(origin[0] + sway, origin[1] + p.y * 0.55, origin[2] + sway * 0.5);
        const size = 0.03 + p.y * 0.22;
        s.scale.set(size, size * 1.4, 1);
        mat.opacity = 0.32 * (1 - p.y) * Math.min(1, p.y * 6);
      }
      mat.rotation += p.spin * dt * (animate ? 1 : 0);
    }
  });

  return (
    <group ref={group}>
      {puffs.map((p, i) => (
        <primitive key={i} object={p.sprite} />
      ))}
    </group>
  );
}
