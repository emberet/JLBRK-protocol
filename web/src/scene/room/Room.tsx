import { MeshReflectorMaterial } from "@react-three/drei";
import { useFrame } from "@react-three/fiber";
import { useMemo, useRef } from "react";
import * as THREE from "three";
import type { Side } from "../../state/reducer";
import { CEILING_Y, DOOR, LAMP_Y, MIRROR, ROOM, SEATS, TABLE_D, TABLE_W, TABLE_Y, TRAP, seatToWorld } from "./layout";
import { blockWallTexture, concreteTexture, steelTexture, tileTexture, treadTexture } from "./textures";

/** Corners of a seat's trapdoor in world (x, z), in order. */
function trapCorners(side: Side): [number, number][] {
  const h = TRAP / 2;
  return [
    [-h, -h],
    [h, -h],
    [h, h],
    [-h, h],
  ].map(([x, z]) => seatToWorld(side, x, z));
}

/** Concrete floor with a square hole under each chair. */
function Floor() {
  const geo = useMemo(() => {
    // Shape space is (x, -z): the plane is laid flat with rotateX(-90°).
    const shape = new THREE.Shape();
    shape.moveTo(-ROOM.halfW, -ROOM.front);
    shape.lineTo(ROOM.halfW, -ROOM.front);
    shape.lineTo(ROOM.halfW, -ROOM.back);
    shape.lineTo(-ROOM.halfW, -ROOM.back);
    shape.closePath();
    for (const side of ["attacker", "defender"] as Side[]) {
      const hole = new THREE.Path();
      trapCorners(side).forEach(([x, z], i) => (i === 0 ? hole.moveTo(x, -z) : hole.lineTo(x, -z)));
      hole.closePath();
      shape.holes.push(hole);
    }
    const g = new THREE.ShapeGeometry(shape);
    g.rotateX(-Math.PI / 2);
    return g;
  }, []);
  const mat = useMemo(() => {
    const map = concreteTexture();
    map.repeat.set(0.3, 0.3);
    return new THREE.MeshStandardMaterial({ map, color: "#8d8a82", roughness: 0.92 });
  }, []);
  return <mesh geometry={geo} material={mat} receiveShadow />;
}

/** The shaft under a trapdoor: open at the top, black all the way down. */
function Pit({ side }: { side: Side }) {
  const s = SEATS[side];
  const frame = <meshStandardMaterial color="#1a1b1b" metalness={0.7} roughness={0.45} />;
  return (
    <group position={[s.x, 0, s.z]} rotation={[0, s.yaw, 0]}>
      <mesh position={[0, -1.6, 0]}>
        <boxGeometry args={[TRAP, 3.2, TRAP]} />
        <meshStandardMaterial color="#050505" roughness={1} side={THREE.BackSide} />
      </mesh>
      {[TRAP / 2, -TRAP / 2].map((z) => (
        <mesh key={`h${z}`} position={[0, 0.004, z]} receiveShadow>
          <boxGeometry args={[TRAP + 0.05, 0.012, 0.035]} />
          {frame}
        </mesh>
      ))}
      {[TRAP / 2, -TRAP / 2].map((x) => (
        <mesh key={`v${x}`} position={[x, 0.004, 0]} receiveShadow>
          <boxGeometry args={[0.035, 0.012, TRAP + 0.05]} />
          {frame}
        </mesh>
      ))}
    </group>
  );
}

/** The two steel leaves of a trapdoor. `open` (0..1) is read every frame. */
export function Trapdoor({ side, open }: { side: Side; open: React.MutableRefObject<number> }) {
  const s = SEATS[side];
  const left = useRef<THREE.Group>(null);
  const right = useRef<THREE.Group>(null);
  const mat = useMemo(() => new THREE.MeshStandardMaterial({ map: treadTexture(), color: "#9a9c9a", metalness: 0.65, roughness: 0.5 }), []);
  useFrame(() => {
    // Both leaves swing down into the shaft from their outer hinges.
    const a = open.current * 1.75;
    if (left.current) left.current.rotation.z = -a;
    if (right.current) right.current.rotation.z = a;
  });
  const w = TRAP / 2 - 0.01;
  return (
    <group position={[s.x, 0, s.z]} rotation={[0, s.yaw, 0]}>
      <group ref={left} position={[-TRAP / 2, 0, 0]}>
        <mesh position={[w / 2, -0.012, 0]} material={mat} receiveShadow castShadow>
          <boxGeometry args={[w, 0.024, TRAP - 0.02]} />
        </mesh>
      </group>
      <group ref={right} position={[TRAP / 2, 0, 0]}>
        <mesh position={[-w / 2, -0.012, 0]} material={mat} receiveShadow castShadow>
          <boxGeometry args={[w, 0.024, TRAP - 0.02]} />
        </mesh>
      </group>
    </group>
  );
}

/** Dark shapes behind the glass: whoever is watching. */
function Observers({ animate }: { animate: boolean }) {
  const group = useRef<THREE.Group>(null);
  const glow = useRef<THREE.MeshBasicMaterial>(null);
  const mat = useMemo(() => new THREE.MeshBasicMaterial({ color: "#000000", transparent: true, opacity: 0.62, depthWrite: false }), []);
  const people = [
    { x: -1.35, s: 1.0, t: 0 },
    { x: -0.55, s: 0.94, t: 1.7 },
    { x: 0.7, s: 1.04, t: 3.1 },
  ];
  useFrame(({ clock }) => {
    if (!animate) return;
    const t = clock.elapsedTime;
    group.current?.children.forEach((c, i) => {
      c.position.x = people[i].x + Math.sin(t * 0.13 + people[i].t) * 0.12;
    });
    if (glow.current) glow.current.opacity = 0.2 + Math.sin(t * 0.4) * 0.04;
  });
  const z = ROOM.back + 0.012;
  return (
    <group>
      {/* The observation room's light, leaking through the glass. */}
      <mesh position={[(MIRROR.x0 + MIRROR.x1) / 2, (MIRROR.y0 + MIRROR.y1) / 2, z]}>
        <planeGeometry args={[MIRROR.x1 - MIRROR.x0, MIRROR.y1 - MIRROR.y0]} />
        <meshBasicMaterial ref={glow} color="#5f7f74" transparent opacity={0.11} depthWrite={false} blending={THREE.AdditiveBlending} fog={false} />
      </mesh>
      {/* A cold spill from the observation room onto the backs of the chairs. */}
      <spotLight position={[(MIRROR.x0 + MIRROR.x1) / 2, (MIRROR.y0 + MIRROR.y1) / 2, ROOM.back + 0.3]} color="#7fa596" intensity={9} angle={0.9} penumbra={1} distance={0} decay={2} />
      <group ref={group}>
        {people.map((p, i) => (
          <group key={i} position={[p.x, MIRROR.y0 - 0.05, z + 0.004]} scale={p.s}>
            <mesh material={mat} position={[0, 0.55, 0]}>
              <planeGeometry args={[0.5, 0.9]} />
            </mesh>
            <mesh material={mat} position={[0, 1.13, 0]}>
              <circleGeometry args={[0.13, 20]} />
            </mesh>
          </group>
        ))}
      </group>
    </group>
  );
}

function Walls({ lowPower, animate }: { lowPower: boolean; animate: boolean }) {
  const wall = useMemo(() => new THREE.MeshStandardMaterial({ map: blockWallTexture(), color: "#a2aea4", roughness: 0.93 }), []);
  const steel = useMemo(() => new THREE.MeshStandardMaterial({ map: steelTexture(), color: "#5d6461", metalness: 0.6, roughness: 0.55 }), []);
  const ceiling = useMemo(() => new THREE.MeshStandardMaterial({ map: tileTexture(), color: "#6e6a60", roughness: 1 }), []);
  const width = ROOM.halfW * 2;
  const depth = ROOM.front - ROOM.back;
  const h = CEILING_Y + 0.1;
  const mw = MIRROR.x1 - MIRROR.x0;
  const mh = MIRROR.y1 - MIRROR.y0;
  return (
    <group>
      {/* Back wall */}
      <mesh position={[0, h / 2, ROOM.back]} material={wall} receiveShadow>
        <planeGeometry args={[width, h]} />
      </mesh>
      {/* The one-way mirror and its steel frame */}
      <mesh position={[(MIRROR.x0 + MIRROR.x1) / 2, (MIRROR.y0 + MIRROR.y1) / 2, ROOM.back + 0.008]}>
        <planeGeometry args={[mw, mh]} />
        {lowPower ? (
          <meshStandardMaterial color="#0b0e0d" metalness={0.9} roughness={0.15} />
        ) : (
          <MeshReflectorMaterial
            resolution={512}
            mirror={0.65}
            blur={[260, 90]}
            mixBlur={1}
            mixStrength={1.6}
            depthScale={0}
            color="#0c100f"
            metalness={0.55}
            roughness={0.85}
          />
        )}
      </mesh>
      {[
        [mw + 0.1, 0.06, (MIRROR.x0 + MIRROR.x1) / 2, MIRROR.y1 + 0.03],
        [mw + 0.1, 0.06, (MIRROR.x0 + MIRROR.x1) / 2, MIRROR.y0 - 0.03],
        [0.06, mh + 0.1, MIRROR.x0 - 0.03, (MIRROR.y0 + MIRROR.y1) / 2],
        [0.06, mh + 0.1, MIRROR.x1 + 0.03, (MIRROR.y0 + MIRROR.y1) / 2],
      ].map(([w, hh, x, y], i) => (
        <mesh key={i} position={[x, y, ROOM.back + 0.02]} material={steel} castShadow>
          <boxGeometry args={[w, hh, 0.04]} />
        </mesh>
      ))}
      <Observers animate={animate} />
      {/* Steel door with a wired-glass window */}
      <group position={[DOOR.x, 0, ROOM.back + 0.03]}>
        <mesh position={[0, DOOR.h / 2, 0]} material={steel} receiveShadow castShadow>
          <boxGeometry args={[DOOR.w, DOOR.h, 0.05]} />
        </mesh>
        <mesh position={[0, 1.55, 0.03]}>
          <planeGeometry args={[0.32, 0.38]} />
          <meshStandardMaterial color="#1b2422" metalness={0.3} roughness={0.2} emissive="#13201b" emissiveIntensity={0.4} />
        </mesh>
        {[-0.1, 0, 0.1].map((x) => (
          <mesh key={x} position={[x, 1.55, 0.034]}>
            <planeGeometry args={[0.006, 0.38]} />
            <meshBasicMaterial color="#444" />
          </mesh>
        ))}
        <mesh position={[0.36, 1.02, 0.05]} rotation={[0, 0, Math.PI / 2]}>
          <cylinderGeometry args={[0.018, 0.018, 0.14, 10]} />
          <meshStandardMaterial color="#8c8c86" metalness={0.9} roughness={0.3} />
        </mesh>
      </group>
      {/* Side walls */}
      <mesh position={[-ROOM.halfW, h / 2, (ROOM.back + ROOM.front) / 2]} rotation={[0, Math.PI / 2, 0]} material={wall} receiveShadow>
        <planeGeometry args={[depth, h]} />
      </mesh>
      <mesh position={[ROOM.halfW, h / 2, (ROOM.back + ROOM.front) / 2]} rotation={[0, -Math.PI / 2, 0]} material={wall} receiveShadow>
        <planeGeometry args={[depth, h]} />
      </mesh>
      {/* Acoustic-tile ceiling */}
      <mesh position={[0, CEILING_Y, (ROOM.back + ROOM.front) / 2]} rotation={[Math.PI / 2, 0, 0]} material={ceiling}>
        <planeGeometry args={[width, depth]} />
      </mesh>
      {/* A conduit pipe along the back wall */}
      <mesh position={[0, 2.72, ROOM.back + 0.08]} rotation={[0, 0, Math.PI / 2]} castShadow>
        <cylinderGeometry args={[0.03, 0.03, width, 10]} />
        <meshStandardMaterial color="#2a2d2b" metalness={0.6} roughness={0.5} />
      </mesh>
    </group>
  );
}

/** The steel table, bolted to the floor. */
function Table() {
  const top = useMemo(() => {
    const map = steelTexture();
    return new THREE.MeshStandardMaterial({ map, color: "#b9bfbf", metalness: 0.78, roughness: 0.38 });
  }, []);
  const frame = useMemo(() => new THREE.MeshStandardMaterial({ color: "#3d4241", metalness: 0.7, roughness: 0.5 }), []);
  const legs: [number, number][] = [
    [TABLE_W / 2 - 0.08, TABLE_D / 2 - 0.08],
    [-(TABLE_W / 2 - 0.08), TABLE_D / 2 - 0.08],
    [TABLE_W / 2 - 0.08, -(TABLE_D / 2 - 0.08)],
    [-(TABLE_W / 2 - 0.08), -(TABLE_D / 2 - 0.08)],
  ];
  return (
    <group>
      <mesh position={[0, TABLE_Y - 0.015, 0]} castShadow receiveShadow material={top}>
        <boxGeometry args={[TABLE_W, 0.03, TABLE_D]} />
      </mesh>
      <mesh position={[0, TABLE_Y - 0.07, 0]} castShadow material={frame}>
        <boxGeometry args={[TABLE_W - 0.1, 0.08, TABLE_D - 0.1]} />
      </mesh>
      {legs.map(([x, z], i) => (
        <group key={i} position={[x, 0, z]}>
          <mesh position={[0, (TABLE_Y - 0.1) / 2, 0]} castShadow material={frame}>
            <boxGeometry args={[0.05, TABLE_Y - 0.1, 0.05]} />
          </mesh>
          {/* Floor plate and bolts */}
          <mesh position={[0, 0.005, 0]} material={frame} receiveShadow>
            <boxGeometry args={[0.13, 0.01, 0.13]} />
          </mesh>
        </group>
      ))}
      {/* The ring the cuffs go through */}
      <mesh position={[TABLE_W / 2 - 0.22, TABLE_Y + 0.012, 0]} rotation={[0, Math.PI / 2, 0]} castShadow>
        <torusGeometry args={[0.03, 0.006, 8, 20, Math.PI]} />
        <meshStandardMaterial color="#9fa3a3" metalness={0.9} roughness={0.25} />
      </mesh>
    </group>
  );
}

/** Soft halo sprite texture. */
function haloTexture(inner = "rgba(255,236,190,0.95)", mid = "rgba(255,210,140,0.3)") {
  const c = document.createElement("canvas");
  c.width = c.height = 128;
  const g = c.getContext("2d")!;
  const grd = g.createRadialGradient(64, 64, 0, 64, 64, 64);
  grd.addColorStop(0, inner);
  grd.addColorStop(0.25, mid);
  grd.addColorStop(1, "rgba(255,180,90,0)");
  g.fillStyle = grd;
  g.fillRect(0, 0, 128, 128);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

/** A visible shaft of light: an open cone, brightest at the lamp, fading down. */
const beamShader = {
  uniforms: { uOpacity: { value: 0.16 }, uTime: { value: 0 }, uColor: { value: new THREE.Color("#ffd9a0") } },
  vertexShader: /* glsl */ `
    varying float vY;
    varying vec3 vN;
    varying vec3 vView;
    void main() {
      vY = uv.y;
      vec4 mv = modelViewMatrix * vec4(position, 1.0);
      vN = normalize(normalMatrix * normal);
      vView = normalize(-mv.xyz);
      gl_Position = projectionMatrix * mv;
    }`,
  fragmentShader: /* glsl */ `
    uniform float uOpacity;
    uniform float uTime;
    uniform vec3 uColor;
    varying float vY;
    varying vec3 vN;
    varying vec3 vView;
    float hash(vec2 p) { return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453); }
    void main() {
      float edge = pow(1.0 - abs(dot(vN, vView)), 1.6);
      float fall = smoothstep(0.0, 1.0, vY) * 0.9 + 0.1;
      float n = 0.85 + 0.15 * hash(floor(gl_FragCoord.xy / 3.0) + floor(uTime * 8.0));
      float a = uOpacity * (1.0 - edge) * fall * n;
      gl_FragColor = vec4(uColor, a);
    }`,
};

/** Half-angle of the lamp's cone: wide enough to catch both faces at the table's ends. */
const CONE = 0.74;

export interface LampDrive {
  /** 0..1, how hard the lamp swings. */
  sway: number;
  /** 0..1, how much it stutters this frame. */
  flicker: number;
}

/** The interrogation lamp: a green enamel shade hanging low over the table,
 * throwing a hard cone of light. The only real light in the room. */
export function HangingLamp({ drive, animate }: { drive: React.MutableRefObject<LampDrive>; animate: boolean }) {
  const pivot = useRef<THREE.Group>(null);
  const light = useRef<THREE.SpotLight>(null);
  const glass = useRef<THREE.MeshStandardMaterial>(null);
  const halo = useRef<THREE.SpriteMaterial>(null);
  const target = useMemo(() => new THREE.Object3D(), []);
  const haloMap = useMemo(() => haloTexture(), []);
  const beamMat = useMemo(() => new THREE.ShaderMaterial({ ...beamShader, uniforms: THREE.UniformsUtils.clone(beamShader.uniforms), transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide }), []);
  const cord = CEILING_Y - LAMP_Y - 0.2;
  const drop = CEILING_Y - LAMP_Y;
  const beamH = LAMP_Y - 0.02;
  const dip = useRef(1);
  useFrame(({ clock }, dt) => {
    const t = clock.elapsedTime;
    const d = drive.current;
    if (pivot.current) {
      const amp = animate ? 0.01 + d.sway * 0.045 : 0;
      pivot.current.rotation.z = Math.sin(t * 1.1) * amp;
      pivot.current.rotation.x = Math.sin(t * 0.87 + 1.2) * amp * 0.6;
    }
    // Stutters, never a blackout: it is the only light in the room. The rate
    // is per second, so it does not depend on the frame rate.
    let goal = 1;
    if (animate && Math.random() < dt * (0.04 + d.flicker * 2.5)) goal = 0.4 + Math.random() * 0.35;
    dip.current += (goal - dip.current) * Math.min(1, dt * (goal < dip.current ? 40 : 9));
    const k = animate ? dip.current : 1;
    if (light.current) light.current.intensity = 30 * k;
    if (glass.current) glass.current.emissiveIntensity = 5 * k;
    if (halo.current) halo.current.opacity = 0.6 * k;
    beamMat.uniforms.uOpacity.value = 0.14 * k;
    beamMat.uniforms.uTime.value = t;
  });
  const coneR = Math.tan(CONE) * beamH;
  return (
    <group ref={pivot} position={[0, CEILING_Y, 0]}>
      <mesh position={[0, -cord / 2, 0]}>
        <cylinderGeometry args={[0.005, 0.005, cord, 6]} />
        <meshStandardMaterial color="#0e0e0e" roughness={0.9} />
      </mesh>
      <group position={[0, -drop, 0]}>
        {/* Enamel shade: green outside, white inside */}
        <mesh position={[0, 0.1, 0]} castShadow>
          <coneGeometry args={[0.24, 0.17, 32, 1, true]} />
          <meshStandardMaterial color="#2f4a3a" metalness={0.3} roughness={0.45} side={THREE.FrontSide} />
        </mesh>
        <mesh position={[0, 0.1, 0]}>
          <coneGeometry args={[0.235, 0.165, 32, 1, true]} />
          <meshStandardMaterial color="#efe9d8" roughness={0.6} side={THREE.BackSide} emissive="#3a3020" emissiveIntensity={0.6} />
        </mesh>
        <mesh position={[0, 0.2, 0]}>
          <cylinderGeometry args={[0.03, 0.03, 0.05, 12]} />
          <meshStandardMaterial color="#2a2a26" metalness={0.7} roughness={0.4} />
        </mesh>
        <mesh position={[0, 0.07, 0]} scale={[1, 1.2, 1]}>
          <sphereGeometry args={[0.042, 18, 12]} />
          <meshStandardMaterial ref={glass} color="#fff4d6" emissive="#ffd890" emissiveIntensity={5} toneMapped={false} />
        </mesh>
        <sprite scale={[0.42, 0.42, 0.42]} position={[0, 0.05, 0]}>
          <spriteMaterial ref={halo} map={haloMap} transparent depthWrite={false} blending={THREE.AdditiveBlending} toneMapped={false} />
        </sprite>
        {/* The beam, hanging from the shade's mouth to the floor */}
        <mesh position={[0, -beamH / 2 + 0.03, 0]} material={beamMat} renderOrder={2}>
          <cylinderGeometry args={[0.2, coneR, beamH, 48, 1, true]} />
        </mesh>
        <primitive object={target} position={[0, -5, 0]} />
        <spotLight
          ref={light}
          position={[0, 0.05, 0]}
          target={target}
          color="#ffd8a0"
          intensity={30}
          angle={CONE}
          penumbra={0.5}
          distance={0}
          decay={2}
          castShadow
          shadow-mapSize-width={1024}
          shadow-mapSize-height={1024}
          shadow-bias={-0.0008}
          shadow-normalBias={0.02}
          shadow-camera-near={0.05}
          shadow-camera-far={8}
        />
      </group>
    </group>
  );
}

/** Dust hanging in the beam. */
export function Dust({ animate, count = 220 }: { animate: boolean; count?: number }) {
  const ref = useRef<THREE.Points>(null);
  const { geo, seeds } = useMemo(() => {
    const pos = new Float32Array(count * 3);
    const seeds = new Float32Array(count * 3);
    for (let i = 0; i < count; i++) {
      const r = Math.sqrt(Math.random()) * 1.0;
      const a = Math.random() * Math.PI * 2;
      seeds[i * 3] = Math.cos(a) * r;
      seeds[i * 3 + 1] = 0.3 + Math.random() * 1.6;
      seeds[i * 3 + 2] = Math.sin(a) * r;
      pos.set([seeds[i * 3], seeds[i * 3 + 1], seeds[i * 3 + 2]], i * 3);
    }
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    return { geo: g, seeds };
  }, [count]);
  useFrame(({ clock }) => {
    if (!animate || !ref.current) return;
    const t = clock.elapsedTime;
    const p = geo.attributes.position as THREE.BufferAttribute;
    for (let i = 0; i < count; i++) {
      const s = i * 3;
      p.array[s] = seeds[s] + Math.sin(t * 0.13 + i) * 0.1;
      p.array[s + 1] = 0.3 + ((seeds[s + 1] + t * 0.012 * (1 + (i % 5) * 0.2)) % 1.6);
      p.array[s + 2] = seeds[s + 2] + Math.cos(t * 0.11 + i * 1.7) * 0.1;
    }
    p.needsUpdate = true;
  });
  return (
    <points ref={ref} geometry={geo}>
      <pointsMaterial color="#ffe2b0" size={0.01} sizeAttenuation transparent opacity={0.5} depthWrite={false} blending={THREE.AdditiveBlending} />
    </points>
  );
}

export function Room({ lowPower, animate }: { lowPower: boolean; animate: boolean }) {
  return (
    <group>
      <Floor />
      <Pit side="attacker" />
      <Pit side="defender" />
      <Walls lowPower={lowPower} animate={animate} />
      <Table />
    </group>
  );
}

export { haloTexture };
