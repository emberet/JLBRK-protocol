// A clickable object in the room: an invisible hit volume that glows brass
// when hovered (or when its panel is open). A click that was really a drag
// is ignored, so looking around never opens anything by accident.

import { useCursor } from "@react-three/drei";
import { type ThreeEvent, useThree } from "@react-three/fiber";
import { useState } from "react";
import type { Vec3 } from "./hotspots";

/** Pixels the pointer may travel between press and release and still count as a click. */
export const CLICK_SLOP_PX = 6;

export function Hotspot({
  anchor,
  size,
  label,
  active = false,
  onPick,
  onHover,
}: {
  anchor: Vec3;
  size: Vec3;
  label: string;
  active?: boolean;
  onPick: () => void;
  onHover?: (label: string | null) => void;
}) {
  const [hover, setHover] = useState(false);
  const invalidate = useThree((s) => s.invalidate);
  useCursor(hover);
  const set = (h: boolean) => {
    setHover(h);
    onHover?.(h ? label : null);
    invalidate();
  };
  return (
    <mesh
      position={anchor}
      onPointerOver={(e: ThreeEvent<PointerEvent>) => {
        e.stopPropagation();
        set(true);
      }}
      onPointerOut={() => set(false)}
      onClick={(e: ThreeEvent<MouseEvent>) => {
        if (e.delta > CLICK_SLOP_PX) return;
        e.stopPropagation();
        onPick();
      }}
    >
      <boxGeometry args={size} />
      <meshBasicMaterial color="#d2b274" transparent opacity={hover ? 0.14 : active ? 0.06 : 0} depthWrite={false} toneMapped={false} />
    </mesh>
  );
}
