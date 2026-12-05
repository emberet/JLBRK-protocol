// Booking photos: each character photographed from its own model, head and
// shoulders, arms down, under a hard flash with a rim light behind. One
// small off-screen renderer is shared and portraits are taken one at a time,
// so a page of records never opens a canvas per face. Results are cached by
// model URL for the life of the page.

import * as THREE from "three";
import { VRMUtils } from "@pixiv/three-vrm";
import { loadMascot } from "./loadVrm";

export const PORTRAIT_W = 240;
export const PORTRAIT_H = 300;

const cache = new Map<string, Promise<string | null>>();
let queue: Promise<unknown> = Promise.resolve();
let renderer: THREE.WebGLRenderer | null = null;

function getRenderer(): THREE.WebGLRenderer | null {
  if (renderer) return renderer;
  try {
    const canvas = document.createElement("canvas");
    renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, preserveDrawingBuffer: true });
    renderer.setPixelRatio(1);
    renderer.setSize(PORTRAIT_W, PORTRAIT_H, false);
    renderer.setClearColor(0x000000, 0);
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.05;
    return renderer;
  } catch {
    return null;
  }
}

/** Lower the arms from the T-pose (same convention as the table rig). */
function armsDown(vrm: Awaited<ReturnType<typeof loadMascot>>["vrm"]) {
  const flip = vrm.meta?.metaVersion === "0" ? -1 : 1;
  const set = (bone: Parameters<typeof vrm.humanoid.getNormalizedBoneNode>[0], z: number, y = 0) =>
    vrm.humanoid.getNormalizedBoneNode(bone)?.rotation.set(0, y, z * flip);
  set("leftUpperArm", -1.22, -0.12);
  set("rightUpperArm", 1.22, 0.12);
  set("leftLowerArm", -0.1);
  set("rightLowerArm", 0.1);
  vrm.humanoid.update();
}

async function take(url: string): Promise<string | null> {
  const r = getRenderer();
  if (!r) return null;
  const { vrm } = await loadMascot(url);
  try {
    armsDown(vrm);
    vrm.update(0);
    vrm.scene.updateMatrixWorld(true);

    const scene = new THREE.Scene();
    scene.add(vrm.scene);
    // A booking-room flash from just left of the lens, a rim light behind,
    // and a little fill so dark characters still read.
    const key = new THREE.DirectionalLight("#fff3dc", 3.2);
    const rim = new THREE.DirectionalLight("#9fc4ff", 2.0);
    scene.add(key, rim, new THREE.HemisphereLight("#d9d2c0", "#2a241b", 0.9));

    // Frame head and shoulders: from just below the neck to the top of the model.
    const box = new THREE.Box3().setFromObject(vrm.scene);
    const head = vrm.humanoid.getNormalizedBoneNode("head")?.getWorldPosition(new THREE.Vector3()) ?? box.getCenter(new THREE.Vector3());
    const neck = vrm.humanoid.getNormalizedBoneNode("neck")?.getWorldPosition(new THREE.Vector3()) ?? head.clone().setY(head.y - 0.1);
    const headSize = Math.max(0.12, box.max.y - head.y);
    const bottom = neck.y - headSize * 0.9;
    const top = box.max.y + headSize * 0.08;
    const midY = (top + bottom) / 2;
    const fov = 26;
    const cam = new THREE.PerspectiveCamera(fov, PORTRAIT_W / PORTRAIT_H, 0.01, 50);
    const half = Math.max((top - bottom) / 2, ((box.max.x - box.min.x) / 2) * (PORTRAIT_H / PORTRAIT_W) * 0.55);
    const dist = half / Math.tan(THREE.MathUtils.degToRad(fov / 2));
    cam.position.set(head.x, midY, head.z + dist);
    cam.lookAt(head.x, midY, head.z);
    key.position.set(head.x - dist * 0.35, midY + dist * 0.25, head.z + dist);
    rim.position.set(head.x + dist * 0.6, midY + dist * 0.4, head.z - dist);

    r.render(scene, cam);
    return r.domElement.toDataURL("image/png");
  } finally {
    vrm.scene.removeFromParent();
    VRMUtils.deepDispose(vrm.scene);
  }
}

/** A portrait of the character at `url` (a data URL), or null if it cannot be taken. */
export function portrait(url: string): Promise<string | null> {
  let p = cache.get(url);
  if (!p) {
    p = queue.then(() => take(url)).catch(() => null);
    queue = p;
    cache.set(url, p);
  }
  return p;
}
