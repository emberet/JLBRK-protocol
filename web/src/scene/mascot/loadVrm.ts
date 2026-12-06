// Loads a mascot VRM and measures it, so any avatar in the pool can be sat on
// the same chair at the same table.

import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { VRMLoaderPlugin, VRMUtils, type VRM } from "@pixiv/three-vrm";

/** Seat-relative sizes in metres, after scaling. */
export interface MascotMetrics {
  scale: number;
  /** Rest-pose hips height above the model's feet. */
  hipY: number;
  /** Knee to ankle. */
  shin: number;
  /** Hip to knee. */
  thigh: number;
  /** Hips to the top of the head. */
  upper: number;
}

export interface LoadedMascot {
  vrm: VRM;
  metrics: MascotMetrics;
}

/** Torso and head above the seat, so every mascot reads at the same size over the table. */
const UPPER_BODY_M = 0.86;
/** Longest shin that still leaves the feet on the floor from a 0.46 m seat. */
const MAX_SHIN_M = 0.44;

// Files are fetched once; each chair gets its own parsed instance.
const files = new Map<string, Promise<ArrayBuffer>>();

function fetchOnce(url: string): Promise<ArrayBuffer> {
  let p = files.get(url);
  if (!p) {
    p = fetch(url).then((r) => {
      if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
      return r.arrayBuffer();
    });
    p.catch(() => files.delete(url));
    files.set(url, p);
  }
  return p;
}

/** Start downloading a mascot ahead of the moment it is needed. */
export function prefetchMascot(url: string) {
  fetchOnce(url).catch(() => {});
}

function worldY(vrm: VRM, bone: Parameters<VRM["humanoid"]["getNormalizedBoneNode"]>[0], v = new THREE.Vector3()) {
  const n = vrm.humanoid.getNormalizedBoneNode(bone);
  return n ? n.getWorldPosition(v) : null;
}

function measure(vrm: VRM): MascotMetrics {
  vrm.scene.updateMatrixWorld(true);
  const box = new THREE.Box3().setFromObject(vrm.scene);
  const hips = worldY(vrm, "hips");
  const knee = worldY(vrm, "leftLowerLeg");
  const ankle = worldY(vrm, "leftFoot");
  const top = box.max.y;
  const hipY = hips ? hips.y - box.min.y : (top - box.min.y) * 0.5;
  const thigh = hips && knee ? hips.distanceTo(knee) : hipY * 0.5;
  const shin = knee && ankle ? knee.distanceTo(ankle) : hipY * 0.45;
  const upper = Math.max(0.2, top - (hips?.y ?? box.min.y + hipY));
  let scale = UPPER_BODY_M / upper;
  if (shin * scale > MAX_SHIN_M) scale = MAX_SHIN_M / shin;
  return { scale, hipY: hipY * scale, shin: shin * scale, thigh: thigh * scale, upper: upper * scale };
}

export async function loadMascot(url: string): Promise<LoadedMascot> {
  const data = await fetchOnce(url);
  const loader = new GLTFLoader();
  loader.register((parser) => new VRMLoaderPlugin(parser));
  const gltf = await loader.parseAsync(data.slice(0), url.slice(0, url.lastIndexOf("/") + 1));
  const vrm = gltf.userData.vrm as VRM | undefined;
  if (!vrm) throw new Error(`${url} is not a VRM`);
  VRMUtils.removeUnnecessaryVertices(gltf.scene);
  VRMUtils.combineSkeletons(gltf.scene);
  VRMUtils.rotateVRM0(vrm);
  vrm.scene.traverse((o) => {
    o.frustumCulled = false;
    if ((o as THREE.Mesh).isMesh) {
      o.castShadow = true;
      o.receiveShadow = true;
    }
  });
  // Our own rig drives the head; no look-at or first-person tricks.
  if (vrm.lookAt) vrm.lookAt.autoUpdate = false;
  const metrics = measure(vrm);
  vrm.scene.scale.setScalar(metrics.scale);
  return { vrm, metrics };
}

export function disposeMascot(m: LoadedMascot | null) {
  if (!m) return;
  m.vrm.scene.removeFromParent();
  VRMUtils.deepDispose(m.vrm.scene);
}
