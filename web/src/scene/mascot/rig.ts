// A procedural seated rig on VRM normalized bones. No animation clips: every
// pose is a few rotations, eased toward a target each frame, so any humanoid
// in the pool can sit, breathe, talk, lean and slump.

import * as THREE from "three";
import type { VRM, VRMHumanBoneName } from "@pixiv/three-vrm";

export type Mood = "idle" | "win" | "lose" | "startle" | "press";

export interface RigInput {
  /** 0..1 while this mascot's card is being typed. */
  talk: number;
  /** 0..1 tension at the table. */
  pressure: number;
  mood: Mood;
  /** Where to look, in the mascot's own frame (+Z is straight ahead). */
  look: THREE.Vector3;
  /** False with reduced motion: hold a still pose, no idle wobble. */
  animate: boolean;
  /** 1 to stand and lean over the table (the interrogator pressing), 0 to sit. */
  stand: number;
  /** 0..1 squint against a lamp in the face. */
  squint: number;
}

const damp = (a: number, b: number, k: number, dt: number) => a + (b - a) * (1 - Math.exp(-k * dt));

interface Pose {
  spineX: number;
  spineZ: number;
  chestX: number;
  headX: number;
  headY: number;
  armUp: number; // right hand gesture, 0..1
  armFold: number; // both arms folded back, 0..1 (winner)
}

export class MascotRig {
  private t = Math.random() * 10;
  private blinkAt = 1 + Math.random() * 3;
  private pose: Pose = { spineX: 0.08, spineZ: 0, chestX: 0, headX: 0, headY: 0, armUp: 0, armFold: 0 };
  private readonly bones: Partial<Record<VRMHumanBoneName, THREE.Object3D>> = {};
  /** VRM 0.x normalized bones face the other way: X and Z rotations flip. */
  private readonly flip: number;
  private standK = 0;

  /** How far up out of the chair this mascot is, 0..1 (eased). */
  get stand(): number {
    return this.standK;
  }

  constructor(private readonly vrm: VRM) {
    this.flip = vrm.meta?.metaVersion === "0" ? -1 : 1;
    const names: VRMHumanBoneName[] = [
      "hips", "spine", "chest", "upperChest", "neck", "head",
      "leftUpperLeg", "leftLowerLeg", "leftFoot", "rightUpperLeg", "rightLowerLeg", "rightFoot",
      "leftShoulder", "leftUpperArm", "leftLowerArm", "leftHand",
      "rightShoulder", "rightUpperArm", "rightLowerArm", "rightHand",
    ];
    for (const n of names) {
      const b = vrm.humanoid.getNormalizedBoneNode(n);
      if (b) this.bones[n] = b;
    }
  }

  private rot(name: VRMHumanBoneName, x: number, y: number, z: number) {
    this.bones[name]?.rotation.set(x * this.flip, y, z * this.flip);
  }

  update(dt: number, inp: RigInput) {
    const step = inp.animate ? dt : 1; // reduced motion: snap to the pose
    this.t += inp.animate ? dt : 0;
    const t = this.t;
    const p = this.pose;
    const wob = inp.animate ? 1 : 0;

    // Targets for this frame.
    let spineX = 0.1 + 0.12 * inp.pressure + 0.1 * inp.talk;
    let headX = -0.05;
    let armFold = 0;
    let armUp = inp.talk * (0.6 + 0.4 * Math.sin(t * 2.3)) * wob;
    if (inp.mood === "press") spineX += 0.12;
    if (inp.mood === "win") {
      spineX = -0.14;
      headX = -0.12;
      armFold = 1;
      armUp = 0;
    }
    if (inp.mood === "lose") {
      spineX = 0.42;
      headX = 0.55;
      armUp = 0;
    }
    if (inp.mood === "startle") {
      spineX = -0.2;
      headX = -0.18;
      armUp = 0;
    }
    const yaw = THREE.MathUtils.clamp(Math.atan2(inp.look.x, inp.look.z), -1.0, 1.0);
    const pitch = THREE.MathUtils.clamp(-Math.atan2(inp.look.y, Math.hypot(inp.look.x, inp.look.z)), -0.35, 0.35);
    const headY = inp.mood === "lose" ? yaw * 0.2 : yaw;

    p.spineX = damp(p.spineX, spineX, 4, step);
    p.spineZ = damp(p.spineZ, Math.sin(t * 0.45) * 0.025 * wob, 2, step);
    p.chestX = Math.sin(t * 1.7) * 0.018 * wob; // breathing
    p.headX = damp(p.headX, headX + pitch * 0.6 + Math.sin(t * 0.9) * 0.02 * wob, 5, step);
    p.headY = damp(p.headY, headY, 4, step);
    p.armUp = damp(p.armUp, armUp, 5, step);
    p.armFold = damp(p.armFold, armFold, 3, step);
    // Standing up and sitting down take about a second.
    this.standK = damp(this.standK, inp.stand, 2.6, step);
    const s = this.standK;
    const lerp = (a: number, b: number) => a + (b - a) * s;

    // Legs: seated (thighs along the seat, shins down) blending to standing.
    this.rot("leftUpperLeg", lerp(-1.48, -0.12), 0.04, lerp(-0.06, -0.04));
    this.rot("rightUpperLeg", lerp(-1.48, -0.12), -0.04, lerp(0.06, 0.04));
    this.rot("leftLowerLeg", lerp(1.5, 0.16), 0, 0);
    this.rot("rightLowerLeg", lerp(1.5, 0.16), 0, 0);
    this.rot("leftFoot", lerp(0.05, -0.04), 0, 0);
    this.rot("rightFoot", lerp(0.05, -0.04), 0, 0);

    // Torso and head. Standing, the interrogator leans right over the table
    // and lifts the head to stare the suspect down.
    const lean = p.spineX + s * 0.38;
    const headPitch = p.headX - s * 0.42;
    this.rot("spine", lean * 0.6, p.headY * 0.12, p.spineZ);
    this.rot("chest", lean * 0.4 + p.chestX, p.headY * 0.12, 0);
    this.rot("upperChest", p.chestX * 0.5, 0, 0);
    this.rot("neck", headPitch * 0.4, p.headY * 0.35, 0);
    this.rot("head", headPitch * 0.6, p.headY * 0.45, -p.spineZ);

    // Arms: down and forward, forearms on the table edge. The right hand
    // gestures while talking; a winner folds both arms back. Standing, both
    // arms straighten and the hands are planted on the table.
    const fold = p.armFold * (1 - s);
    const up = p.armUp * (1 - s);
    this.rot("leftUpperArm", 0.0, lerp(-0.75 + fold * 0.3, -0.32), lerp(-1.18 + fold * 0.1, -1.3));
    this.rot("leftLowerArm", 0, lerp(-1.25 - fold * 0.7, -0.3), 0);
    this.rot("leftHand", lerp(0, 0.5), 0, 0.1);
    this.rot("rightUpperArm", -up * 0.35, lerp(0.75 - fold * 0.3 - up * 0.25, 0.32), lerp(1.18 - fold * 0.1 - up * 0.45, 1.3));
    this.rot("rightLowerArm", 0, lerp(1.25 + fold * 0.7 + up * 0.4, 0.3), 0);
    this.rot("rightHand", lerp(0, 0.5), 0, -0.1 - up * 0.3 * Math.sin(t * 5));

    // Face: blink, and mouth shapes while talking.
    const em = this.vrm.expressionManager;
    if (em) {
      let blink = 0;
      if (inp.animate) {
        this.blinkAt -= dt;
        if (this.blinkAt < 0) this.blinkAt = 2.5 + Math.random() * 3.5;
        blink = this.blinkAt < 0.12 ? Math.sin((this.blinkAt / 0.12) * Math.PI) : 0;
      }
      if (inp.mood === "lose") blink = Math.max(blink, 0.6);
      blink = Math.max(blink, inp.squint * 0.4);
      em.setValue("blink", blink);
      const talk = inp.animate ? inp.talk : 0;
      em.setValue("aa", talk * Math.max(0, Math.sin(t * 13)) * 0.8);
      em.setValue("oh", talk * Math.max(0, Math.sin(t * 9 + 1.3)) * 0.5);
    }

    this.vrm.update(inp.animate ? dt : 0);
  }
}
