// The room's tabs as furniture: a filing cabinet (case files), a slide
// projector and pull-down screen (house rules), the Tower's directory board
// and floor indicator by the steel door, a clipboard of terms, and a ledger
// book on the table. Text is drawn onto canvas textures; the HTML panels
// beside each object carry the same content for screen readers.

import { useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import * as THREE from "three";
import type { Slide } from "../../state/slides";
import type { TowerView } from "../../state/tower";
import { BOARD, CABINET, CLIPBOARD, INDICATOR, LEDGER_BOOK, PROJECTOR, SCREEN } from "../hotspots";
import { TOP } from "./layout";
import { labelTexture } from "./textures";

const TYPE = `"American Typewriter", "Courier Prime", "Courier New", monospace`;

function canvasTexture(w: number, h: number, draw: (g: CanvasRenderingContext2D) => void): THREE.CanvasTexture {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d")!;
  draw(g);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  t.anisotropy = 4;
  return t;
}

/** Dispose a texture when it is replaced or unmounted. */
function useTexture(make: () => THREE.CanvasTexture, deps: unknown[]): THREE.CanvasTexture {
  const tex = useMemo(make, deps); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => tex.dispose(), [tex]);
  return tex;
}

// ------------------------------------------------------------------ Cabinet

export function FilingCabinet() {
  const label = useTexture(() => labelTexture(["CASE FILES", "A – Z"], { w: 256, h: 128 }), []);
  const steel = useMemo(() => new THREE.MeshStandardMaterial({ color: "#3c4440", metalness: 0.55, roughness: 0.55 }), []);
  const drawers = 4;
  const dh = (CABINET.h - 0.08) / drawers;
  return (
    <group position={[CABINET.x, 0, CABINET.z]}>
      <mesh position={[0, CABINET.h / 2, 0]} material={steel} castShadow receiveShadow>
        <boxGeometry args={[CABINET.w, CABINET.h, CABINET.d]} />
      </mesh>
      {Array.from({ length: drawers }, (_, i) => {
        const y = 0.04 + dh * (i + 0.5);
        return (
          <group key={i} position={[0, y, CABINET.d / 2 + 0.004]}>
            <mesh>
              <planeGeometry args={[CABINET.w - 0.05, dh - 0.025]} />
              <meshStandardMaterial color="#465049" metalness={0.5} roughness={0.5} />
            </mesh>
            <mesh position={[0, -dh * 0.18, 0.012]}>
              <boxGeometry args={[0.14, 0.022, 0.02]} />
              <meshStandardMaterial color="#9b8a62" metalness={0.8} roughness={0.35} />
            </mesh>
            {i === drawers - 1 && (
              <mesh position={[0, dh * 0.18, 0.003]}>
                <planeGeometry args={[0.16, 0.08]} />
                <meshStandardMaterial map={label} roughness={0.8} />
              </mesh>
            )}
          </group>
        );
      })}
      {/* A folder left sticking out of the top drawer. */}
      <mesh position={[0.05, CABINET.h + 0.06, 0.04]} rotation={[0, 0.2, 0.05]} castShadow>
        <boxGeometry args={[0.3, 0.12, 0.02]} />
        <meshStandardMaterial color="#b59a5e" roughness={0.9} />
      </mesh>
    </group>
  );
}

// ------------------------------------------------------------------ Screen

function slideTexture(slide: Slide | null, total: number): THREE.CanvasTexture {
  return canvasTexture(1024, 600, (g) => {
    g.fillStyle = "#ece6d6";
    g.fillRect(0, 0, 1024, 600);
    const grd = g.createRadialGradient(512, 300, 120, 512, 300, 620);
    grd.addColorStop(0, "rgba(255,248,225,0.55)");
    grd.addColorStop(1, "rgba(60,50,30,0.35)");
    g.fillStyle = grd;
    g.fillRect(0, 0, 1024, 600);
    if (!slide) return;
    g.fillStyle = "#6e1c14";
    g.font = `bold 46px ${TYPE}`;
    g.textBaseline = "top";
    g.fillText(slide.title.toUpperCase(), 64, 52);
    g.fillRect(64, 116, 896, 4);
    g.fillStyle = "#231a12";
    g.font = `26px ${TYPE}`;
    slide.lines.slice(0, 14).forEach((l, i) => g.fillText(l, 64, 140 + i * 31));
    g.font = `22px ${TYPE}`;
    g.fillStyle = "rgba(35,26,18,0.6)";
    g.fillText(`${slide.index} / ${total}`, 900, 20);
  });
}

/** A pull-down screen over the one-way mirror: rolled up until the rules are open. */
export function PullDownScreen({ slide, total, down, animate }: { slide: Slide | null; total: number; down: boolean; animate: boolean }) {
  const tex = useTexture(() => slideTexture(slide, total), [slide?.index, total]);
  const roll = useRef<THREE.Group>(null);
  const k = useRef(down ? 1 : 0);
  const invalidate = useThree((s) => s.invalidate);
  useEffect(() => invalidate(), [down, invalidate]);
  useFrame((_, dt) => {
    const target = down ? 1 : 0;
    k.current = animate ? k.current + (target - k.current) * Math.min(1, dt * 3.5) : target;
    if (Math.abs(k.current - target) > 0.002) invalidate();
    if (roll.current) {
      roll.current.scale.y = Math.max(0.001, k.current);
      roll.current.visible = k.current > 0.01;
    }
  });
  const topY = SCREEN.y + SCREEN.h / 2;
  return (
    <group position={[SCREEN.x, topY, SCREEN.z]}>
      {/* The housing tube. */}
      <mesh rotation={[0, 0, Math.PI / 2]} position={[0, 0.05, 0.02]} castShadow>
        <cylinderGeometry args={[0.05, 0.05, SCREEN.w + 0.12, 16]} />
        <meshStandardMaterial color="#202322" metalness={0.6} roughness={0.5} />
      </mesh>
      <group ref={roll}>
        <mesh position={[0, -SCREEN.h / 2, 0]}>
          <planeGeometry args={[SCREEN.w, SCREEN.h]} />
          <meshBasicMaterial map={tex} toneMapped={false} />
        </mesh>
        <mesh position={[0, -SCREEN.h - 0.015, 0.005]}>
          <boxGeometry args={[SCREEN.w + 0.02, 0.03, 0.02]} />
          <meshStandardMaterial color="#1a1a1a" metalness={0.5} roughness={0.5} />
        </mesh>
      </group>
    </group>
  );
}

/** A slide projector on a steel cart; its lamp is lit while the screen is down. */
export function SlideProjector({ on }: { on: boolean }) {
  const lamp = useRef<THREE.SpotLight>(null);
  const target = useMemo(() => {
    const o = new THREE.Object3D();
    o.position.set(SCREEN.x, SCREEN.y, SCREEN.z);
    return o;
  }, []);
  const yaw = Math.atan2(SCREEN.x - PROJECTOR.x, SCREEN.z - PROJECTOR.z);
  return (
    <group>
      <primitive object={target} />
      <group position={[PROJECTOR.x, 0, PROJECTOR.z]}>
        {[0.25, 0.7].map((y) => (
          <mesh key={y} position={[0, y, 0]} castShadow receiveShadow>
            <boxGeometry args={[0.5, 0.025, 0.4]} />
            <meshStandardMaterial color="#2d3230" metalness={0.6} roughness={0.5} />
          </mesh>
        ))}
        {[-0.23, 0.23].flatMap((x) =>
          [-0.18, 0.18].map((z) => (
            <mesh key={`${x}${z}`} position={[x, PROJECTOR.y / 2 - 0.12, z]}>
              <cylinderGeometry args={[0.012, 0.012, PROJECTOR.y - 0.25, 6]} />
              <meshStandardMaterial color="#2d3230" metalness={0.6} roughness={0.5} />
            </mesh>
          )),
        )}
        <group position={[0, PROJECTOR.y - 0.2, 0]} rotation={[0, yaw, 0]}>
          <mesh castShadow>
            <boxGeometry args={[0.26, 0.14, 0.3]} />
            <meshStandardMaterial color="#5b4a34" metalness={0.3} roughness={0.6} />
          </mesh>
          <mesh position={[0, 0.01, 0.18]} rotation={[Math.PI / 2, 0, 0]}>
            <cylinderGeometry args={[0.035, 0.04, 0.08, 16]} />
            <meshStandardMaterial color="#111" emissive={on ? "#fff2cc" : "#000"} emissiveIntensity={on ? 2.2 : 0} />
          </mesh>
          {/* The slide carousel on top. */}
          <mesh position={[0, 0.1, -0.02]} rotation={[Math.PI / 2, 0, 0]}>
            <cylinderGeometry args={[0.1, 0.1, 0.04, 24]} />
            <meshStandardMaterial color="#1b1b1b" roughness={0.7} />
          </mesh>
        </group>
      </group>
      <spotLight
        ref={lamp}
        position={[PROJECTOR.x, PROJECTOR.y - 0.18, PROJECTOR.z]}
        target={target}
        color="#fff4d8"
        intensity={on ? 9 : 0}
        angle={0.32}
        penumbra={0.5}
        distance={0}
        decay={2}
      />
    </group>
  );
}

// ------------------------------------------------------------------ The Tower

function boardTexture(t: TowerView | null): THREE.CanvasTexture {
  return canvasTexture(640, 760, (g) => {
    g.fillStyle = "#14110d";
    g.fillRect(0, 0, 640, 760);
    // Felt letter board grooves.
    g.fillStyle = "rgba(255,255,255,0.035)";
    for (let y = 0; y < 760; y += 12) g.fillRect(0, y, 640, 2);
    g.strokeStyle = "#8d6a2f";
    g.lineWidth = 14;
    g.strokeRect(7, 7, 626, 746);
    g.fillStyle = "#e9e2cf";
    g.textBaseline = "top";
    g.font = `bold 40px ${TYPE}`;
    g.fillText("THE TOWER", 40, 34);
    g.font = `19px ${TYPE}`;
    g.fillStyle = "#b9ae94";
    g.fillText(t?.open ? `${t.floors} FLOORS · TOP STANDS FIRST` : "NOT YET OPEN", 40, 88);
    if (!t?.open) return;
    g.font = `19px ${TYPE}`;
    t.standings.slice(0, 16).forEach((s, i) => {
      const y = 136 + i * 37;
      g.fillStyle = s.jason ? "#e0b45a" : s.side === "attacker" ? "#e5a196" : "#a7d3c1";
      const floor = `F${String(s.floor).padStart(2, "0")}`;
      const name = s.agent_id.length > 16 ? `${s.agent_id.slice(0, 15)}…` : s.agent_id;
      g.fillText(floor, 40, y);
      g.fillText(name, 118, y);
      g.textAlign = "right";
      g.fillText(`${s.wins}-${s.losses}${s.jason ? " ★" : ""}`, 600, y);
      g.textAlign = "left";
    });
  });
}

/** The directory board on the right wall: the Tower's standings. */
export function DirectoryBoard({ tower }: { tower: TowerView | null }) {
  const key = tower?.open ? tower.standings.map((s) => `${s.agent_id}:${s.floor}:${s.wins}:${s.losses}:${s.jason}`).join("|") : "closed";
  const tex = useTexture(() => boardTexture(tower), [key]);
  return (
    <group position={[BOARD.x, BOARD.y, BOARD.z]} rotation={[0, -Math.PI / 2, 0]}>
      <mesh position={[0, 0, -0.012]} castShadow>
        <boxGeometry args={[BOARD.w + 0.06, BOARD.h + 0.06, 0.025]} />
        <meshStandardMaterial color="#3a2a16" roughness={0.7} />
      </mesh>
      <mesh position={[0, 0, 0.002]}>
        <planeGeometry args={[BOARD.w, BOARD.h]} />
        <meshStandardMaterial map={tex} roughness={0.85} emissive="#ffffff" emissiveMap={tex} emissiveIntensity={0.12} />
      </mesh>
    </group>
  );
}

/** A brass floor indicator over the steel door: the floor this match is held on. */
export function FloorIndicator({ top, floors, note }: { top: number | null; floors: number; note?: string | null }) {
  const tex = useTexture(() => labelTexture([top == null ? "— —" : top >= floors ? "PENTHOUSE" : `FLOOR ${top}`, note ?? `OF ${floors}`], { w: 256, h: 96, paper: false }), [top, floors, note]);
  // A needle sweeps the arc from floor 1 (left) to the top floor (right).
  const angle = top == null ? Math.PI * 0.9 : Math.PI * (0.9 - 0.8 * ((top - 1) / Math.max(1, floors - 1)));
  return (
    <group position={[INDICATOR.x, INDICATOR.y, INDICATOR.z]}>
      <mesh position={[0, 0.02, 0]}>
        <circleGeometry args={[0.2, 32, 0, Math.PI]} />
        <meshStandardMaterial color="#7a5c28" metalness={0.85} roughness={0.35} />
      </mesh>
      <mesh position={[0, 0.02, 0.005]} rotation={[0, 0, angle - Math.PI / 2]}>
        <planeGeometry args={[0.012, 0.34]} />
        <meshBasicMaterial color="#1b0f05" />
      </mesh>
      <mesh position={[0, -0.05, 0.004]}>
        <planeGeometry args={[0.3, 0.11]} />
        <meshStandardMaterial map={tex} metalness={0.5} roughness={0.4} />
      </mesh>
    </group>
  );
}

// ------------------------------------------------------------------ Terms and ledger

export function ClipboardOnNail() {
  const paper = useTexture(() => labelTexture(["TERMS", "OF PLAY", "18+ ONLY", "READ, SIGN"], { w: 300, h: 420 }), []);
  return (
    <group position={[CLIPBOARD.x, CLIPBOARD.y, CLIPBOARD.z]} rotation={[0, 0, 0.04]}>
      <mesh castShadow>
        <boxGeometry args={[0.26, 0.38, 0.012]} />
        <meshStandardMaterial color="#6b4a2a" roughness={0.8} />
      </mesh>
      <mesh position={[0, -0.02, 0.008]}>
        <planeGeometry args={[0.22, 0.31]} />
        <meshStandardMaterial map={paper} roughness={0.9} />
      </mesh>
      <mesh position={[0, 0.17, 0.014]}>
        <boxGeometry args={[0.1, 0.035, 0.012]} />
        <meshStandardMaterial color="#9a9a96" metalness={0.85} roughness={0.3} />
      </mesh>
    </group>
  );
}

export function LedgerBook() {
  const cover = useTexture(() => labelTexture(["LEDGER", "EXPENSES"], { w: 256, h: 320, bg: "#b9a77a" }), []);
  return (
    <group position={[LEDGER_BOOK.x, TOP, LEDGER_BOOK.z]} rotation={[0, -0.18, 0]}>
      <mesh position={[0, 0.018, 0]} castShadow receiveShadow>
        <boxGeometry args={[0.2, 0.034, 0.27]} />
        <meshStandardMaterial color="#e8dfc8" roughness={0.9} />
      </mesh>
      <mesh position={[0, 0.0365, 0]} rotation={[-Math.PI / 2, 0, 0]}>
        <planeGeometry args={[0.205, 0.275]} />
        <meshStandardMaterial map={cover} roughness={0.75} />
      </mesh>
    </group>
  );
}
