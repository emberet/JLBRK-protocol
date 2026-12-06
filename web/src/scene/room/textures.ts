// Procedural textures drawn on canvases: no image files, nothing to license.
// A seeded generator keeps every viewer's room identical.

import * as THREE from "three";

function rng(seed: number) {
  let s = seed >>> 0 || 1;
  return () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return (s >>> 0) / 4294967296;
  };
}

function canvas(w: number, h: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d");
  if (!g) throw new Error("2D canvas unavailable");
  return [c, g];
}

function texture(c: HTMLCanvasElement, repeat: [number, number] = [1, 1], color = true): THREE.CanvasTexture {
  const t = new THREE.CanvasTexture(c);
  t.wrapS = t.wrapT = THREE.RepeatWrapping;
  t.repeat.set(...repeat);
  t.anisotropy = 4;
  if (color) t.colorSpace = THREE.SRGBColorSpace;
  return t;
}

/** Wood grain lines across a rectangle. */
function grain(g: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, base: [number, number, number], r: () => number, vertical = true) {
  const [cr, cg, cb] = base;
  const tone = 0.85 + r() * 0.3;
  g.fillStyle = `rgb(${cr * tone},${cg * tone},${cb * tone})`;
  g.fillRect(x, y, w, h);
  const lines = 26 + Math.floor(r() * 18);
  const len = vertical ? h : w;
  const across = vertical ? w : h;
  for (let i = 0; i < lines; i++) {
    const off = r() * across;
    const amp = 1 + r() * 4;
    const freq = 0.01 + r() * 0.03;
    const dark = r() < 0.5;
    g.strokeStyle = dark ? `rgba(20,10,4,${0.12 + r() * 0.2})` : `rgba(255,220,170,${0.04 + r() * 0.06})`;
    g.lineWidth = 0.6 + r() * 1.6;
    g.beginPath();
    for (let s = 0; s <= len; s += 6) {
      const d = off + Math.sin(s * freq + i) * amp;
      if (vertical) g.lineTo(x + d, y + s);
      else g.lineTo(x + s, y + d);
    }
    g.stroke();
  }
  // A knot or two.
  if (r() < 0.6) {
    const kx = x + r() * w;
    const ky = y + r() * h;
    const rad = 3 + r() * 7;
    const grd = g.createRadialGradient(kx, ky, 0, kx, ky, rad * 2.5);
    grd.addColorStop(0, "rgba(25,12,5,0.75)");
    grd.addColorStop(1, "rgba(25,12,5,0)");
    g.fillStyle = grd;
    g.beginPath();
    g.ellipse(kx, ky, vertical ? rad : rad * 2.5, vertical ? rad * 2.5 : rad, 0, 0, Math.PI * 2);
    g.fill();
  }
}

/** Worn floorboards, running along the texture's V axis. */
export function floorTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 1024);
  const r = rng(7);
  const boards = 8;
  const bw = c.width / boards;
  for (let i = 0; i < boards; i++) {
    let y = -r() * 300;
    while (y < c.height) {
      const len = 300 + r() * 500;
      grain(g, i * bw, y, bw, len, [74, 50, 32], r);
      g.fillStyle = "rgba(0,0,0,0.6)";
      g.fillRect(i * bw, y, bw, 3);
      y += len;
    }
    g.fillStyle = "rgba(0,0,0,0.7)";
    g.fillRect(i * bw, 0, 3, c.height);
  }
  // Grime and scuffs.
  for (let i = 0; i < 1400; i++) {
    g.fillStyle = `rgba(0,0,0,${r() * 0.12})`;
    const s = r() * 30;
    g.fillRect(r() * c.width, r() * c.height, s, s * 0.3);
  }
  return texture(c, [3, 3]);
}

/** Dark, oiled tabletop with concentric rings from its centre. */
export function tableTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 1024);
  const r = rng(11);
  g.fillStyle = "rgb(70,42,24)";
  g.fillRect(0, 0, c.width, c.height);
  for (let i = 0; i < 90; i++) {
    const rad = (i / 90) * 720 + r() * 6;
    g.strokeStyle = r() < 0.6 ? `rgba(25,12,5,${0.1 + r() * 0.25})` : `rgba(255,210,160,${0.03 + r() * 0.05})`;
    g.lineWidth = 1 + r() * 2.5;
    g.beginPath();
    for (let a = 0; a <= Math.PI * 2 + 0.01; a += 0.05) {
      const wob = Math.sin(a * 3 + i) * 3 + Math.sin(a * 7 + i * 0.3) * 1.5;
      g.lineTo(512 + Math.cos(a) * (rad + wob), 512 + Math.sin(a) * (rad + wob));
    }
    g.stroke();
  }
  // Rings left by glasses, and scratches.
  for (let i = 0; i < 5; i++) {
    g.strokeStyle = "rgba(15,8,3,0.35)";
    g.lineWidth = 3;
    g.beginPath();
    g.arc(200 + r() * 620, 200 + r() * 620, 28 + r() * 18, 0, Math.PI * 2);
    g.stroke();
  }
  for (let i = 0; i < 160; i++) {
    g.strokeStyle = `rgba(255,220,180,${r() * 0.08})`;
    g.lineWidth = 0.7;
    const x = r() * c.width;
    const y = r() * c.height;
    g.beginPath();
    g.moveTo(x, y);
    g.lineTo(x + (r() - 0.5) * 80, y + (r() - 0.5) * 80);
    g.stroke();
  }
  return texture(c);
}

/** Lighter, straight-grained wood for chairs and the table's pedestal. */
export function chairTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(256, 512);
  const r = rng(23);
  grain(g, 0, 0, c.width, c.height, [96, 62, 36], r);
  return texture(c);
}

/** Stained plaster over brick, darkening toward the floor. */
export function wallTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 512);
  const r = rng(31);
  g.fillStyle = "rgb(58,50,40)";
  g.fillRect(0, 0, c.width, c.height);
  // Bricks showing where the plaster fell away.
  for (let i = 0; i < 9; i++) {
    const px = r() * c.width;
    const py = r() * c.height;
    const pw = 80 + r() * 160;
    const ph = 50 + r() * 110;
    g.save();
    g.beginPath();
    g.ellipse(px, py, pw / 2, ph / 2, r() * 0.6, 0, Math.PI * 2);
    g.clip();
    for (let by = py - ph; by < py + ph; by += 18) {
      const shift = (Math.floor(by / 18) % 2) * 22;
      for (let bx = px - pw - shift; bx < px + pw; bx += 44) {
        const t = 0.7 + r() * 0.35;
        g.fillStyle = `rgb(${92 * t},${46 * t},${32 * t})`;
        g.fillRect(bx, by, 40, 15);
      }
    }
    g.restore();
  }
  // Damp stains and soot.
  for (let i = 0; i < 260; i++) {
    const x = r() * c.width;
    const y = r() * c.height;
    const rad = 10 + r() * 90;
    const grd = g.createRadialGradient(x, y, 0, x, y, rad);
    const a = r() * 0.12;
    grd.addColorStop(0, r() < 0.7 ? `rgba(0,0,0,${a})` : `rgba(120,105,80,${a})`);
    grd.addColorStop(1, "rgba(0,0,0,0)");
    g.fillStyle = grd;
    g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
  }
  const fade = g.createLinearGradient(0, 0, 0, c.height);
  fade.addColorStop(0, "rgba(0,0,0,0)");
  fade.addColorStop(1, "rgba(0,0,0,0.55)");
  g.fillStyle = fade;
  g.fillRect(0, 0, c.width, c.height);
  return texture(c, [2, 1]);
}

/** Poured concrete with stains and a crack or two. */
export function concreteTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 1024);
  const r = rng(41);
  g.fillStyle = "rgb(62,62,58)";
  g.fillRect(0, 0, c.width, c.height);
  for (let i = 0; i < 4000; i++) {
    const v = 40 + r() * 50;
    g.fillStyle = `rgba(${v},${v},${v - 4},${0.08 + r() * 0.1})`;
    const s = 1 + r() * 4;
    g.fillRect(r() * c.width, r() * c.height, s, s);
  }
  for (let i = 0; i < 70; i++) {
    const x = r() * c.width;
    const y = r() * c.height;
    const rad = 20 + r() * 140;
    const grd = g.createRadialGradient(x, y, 0, x, y, rad);
    grd.addColorStop(0, `rgba(10,10,8,${0.1 + r() * 0.2})`);
    grd.addColorStop(1, "rgba(0,0,0,0)");
    g.fillStyle = grd;
    g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
  }
  g.strokeStyle = "rgba(15,15,12,0.6)";
  for (let i = 0; i < 5; i++) {
    g.lineWidth = 0.8 + r();
    g.beginPath();
    let x = r() * c.width;
    let y = r() * c.height;
    g.moveTo(x, y);
    for (let k = 0; k < 14; k++) {
      x += (r() - 0.5) * 70;
      y += (r() - 0.3) * 50;
      g.lineTo(x, y);
    }
    g.stroke();
  }
  // Expansion joints.
  g.fillStyle = "rgba(0,0,0,0.55)";
  g.fillRect(0, 511, c.width, 3);
  g.fillRect(511, 0, 3, c.height);
  return texture(c, [1, 1]);
}

/** Painted cinder block: institutional green-grey, chipped and grimy. */
export function blockWallTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 512);
  const r = rng(53);
  const bw = 128;
  const bh = 64;
  for (let row = 0; row < c.height / bh; row++) {
    const shift = row % 2 ? bw / 2 : 0;
    for (let col = -1; col <= c.width / bw; col++) {
      const t = 0.9 + r() * 0.15;
      g.fillStyle = `rgb(${86 * t},${98 * t},${88 * t})`;
      g.fillRect(col * bw + shift + 2, row * bh + 2, bw - 4, bh - 4);
    }
  }
  // Mortar lines.
  g.fillStyle = "rgba(30,34,30,0.9)";
  for (let row = 0; row <= c.height / bh; row++) g.fillRect(0, row * bh - 2, c.width, 4);
  for (let row = 0; row < c.height / bh; row++) {
    const shift = row % 2 ? bw / 2 : 0;
    for (let col = -1; col <= c.width / bw; col++) g.fillRect(col * bw + shift - 2, row * bh, 4, bh);
  }
  // Grime, chips, a damp tide line.
  for (let i = 0; i < 2200; i++) {
    g.fillStyle = `rgba(20,22,18,${r() * 0.12})`;
    const s = 1 + r() * 3;
    g.fillRect(r() * c.width, r() * c.height, s, s);
  }
  for (let i = 0; i < 120; i++) {
    const x = r() * c.width;
    const y = r() * c.height;
    const rad = 10 + r() * 70;
    const grd = g.createRadialGradient(x, y, 0, x, y, rad);
    grd.addColorStop(0, `rgba(25,22,15,${r() * 0.16})`);
    grd.addColorStop(1, "rgba(0,0,0,0)");
    g.fillStyle = grd;
    g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
  }
  const fade = g.createLinearGradient(0, 0, 0, c.height);
  fade.addColorStop(0, "rgba(0,0,0,0.1)");
  fade.addColorStop(0.7, "rgba(0,0,0,0)");
  fade.addColorStop(1, "rgba(20,15,5,0.5)");
  g.fillStyle = fade;
  g.fillRect(0, 0, c.width, c.height);
  return texture(c, [2, 1]);
}

/** Brushed steel, scratched by years of elbows and cuffs. */
export function steelTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(1024, 512);
  const r = rng(67);
  g.fillStyle = "rgb(120,124,126)";
  g.fillRect(0, 0, c.width, c.height);
  for (let i = 0; i < 900; i++) {
    const v = 100 + r() * 60;
    g.strokeStyle = `rgba(${v},${v + 2},${v + 4},${0.15 + r() * 0.2})`;
    g.lineWidth = 0.6 + r();
    const y = r() * c.height;
    g.beginPath();
    g.moveTo(0, y);
    g.lineTo(c.width, y + (r() - 0.5) * 4);
    g.stroke();
  }
  for (let i = 0; i < 260; i++) {
    g.strokeStyle = r() < 0.5 ? `rgba(220,225,230,${0.1 + r() * 0.25})` : `rgba(40,40,40,${0.15 + r() * 0.25})`;
    g.lineWidth = 0.5 + r() * 1.2;
    const x = r() * c.width;
    const y = r() * c.height;
    const a = r() * Math.PI;
    const len = 10 + r() * 90;
    g.beginPath();
    g.moveTo(x, y);
    g.lineTo(x + Math.cos(a) * len, y + Math.sin(a) * len);
    g.stroke();
  }
  // Rust blooms toward the edges and a few dents.
  for (let i = 0; i < 26; i++) {
    const edge = r() < 0.5;
    const x = edge ? (r() < 0.5 ? r() * 60 : c.width - r() * 60) : r() * c.width;
    const y = edge ? r() * c.height : r() < 0.5 ? r() * 40 : c.height - r() * 40;
    const rad = 8 + r() * 40;
    const grd = g.createRadialGradient(x, y, 0, x, y, rad);
    grd.addColorStop(0, `rgba(110,55,25,${0.25 + r() * 0.3})`);
    grd.addColorStop(1, "rgba(110,55,25,0)");
    g.fillStyle = grd;
    g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
  }
  return texture(c);
}

/** Diamond tread plate for the trapdoors. */
export function treadTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(256, 256);
  g.fillStyle = "rgb(70,72,72)";
  g.fillRect(0, 0, 256, 256);
  for (let y = 0; y < 256; y += 32) {
    for (let x = 0; x < 256; x += 32) {
      const o = (y / 32) % 2 ? 16 : 0;
      g.save();
      g.translate(x + o + 8, y + 8);
      g.rotate((y / 32) % 2 ? 0.8 : -0.8);
      g.fillStyle = "rgba(150,152,150,0.6)";
      g.fillRect(-9, -2, 18, 4);
      g.restore();
    }
  }
  return texture(c, [2, 2]);
}

/** Stained acoustic ceiling tiles. */
export function tileTexture(): THREE.CanvasTexture {
  const [c, g] = canvas(512, 512);
  const r = rng(79);
  g.fillStyle = "rgb(120,116,104)";
  g.fillRect(0, 0, 512, 512);
  for (let i = 0; i < 3000; i++) {
    g.fillStyle = `rgba(40,36,30,${r() * 0.3})`;
    g.fillRect(r() * 512, r() * 512, 1.5, 1.5);
  }
  for (let i = 0; i < 6; i++) {
    const x = r() * 512;
    const y = r() * 512;
    const rad = 30 + r() * 90;
    const grd = g.createRadialGradient(x, y, 0, x, y, rad);
    grd.addColorStop(0, "rgba(90,70,30,0.35)");
    grd.addColorStop(0.8, "rgba(90,70,30,0.15)");
    grd.addColorStop(1, "rgba(0,0,0,0)");
    g.fillStyle = grd;
    g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
  }
  g.fillStyle = "rgba(30,30,28,0.9)";
  g.fillRect(0, 254, 512, 4);
  g.fillRect(254, 0, 4, 512);
  return texture(c, [4, 4]);
}

/** A typed label on aged paper or brass, for props on the table. */
export function labelTexture(lines: string[], opts: { w?: number; h?: number; paper?: boolean; bg?: string } = {}): THREE.CanvasTexture {
  const { w = 512, h = 256, paper = true, bg = "#dccfae" } = opts;
  const [c, g] = canvas(w, h);
  if (paper) {
    g.fillStyle = bg;
    g.fillRect(0, 0, w, h);
    const r = rng(lines.join("").length + 3);
    for (let i = 0; i < 300; i++) {
      g.fillStyle = `rgba(90,60,20,${r() * 0.06})`;
      g.fillRect(r() * w, r() * h, 2 + r() * 10, 2 + r() * 10);
    }
  } else {
    const grd = g.createLinearGradient(0, 0, 0, h);
    grd.addColorStop(0, "#d9b46a");
    grd.addColorStop(0.5, "#9b7536");
    grd.addColorStop(1, "#6d4f22");
    g.fillStyle = grd;
    g.fillRect(0, 0, w, h);
    g.strokeStyle = "rgba(40,25,5,0.8)";
    g.lineWidth = 6;
    g.strokeRect(8, 8, w - 16, h - 16);
  }
  g.fillStyle = paper ? "#2a2118" : "#2b1c06";
  g.textAlign = "center";
  g.textBaseline = "middle";
  const size = Math.floor(h / (lines.length + 1.2));
  lines.forEach((line, i) => {
    g.font = `${i === 0 ? "bold " : ""}${size}px "American Typewriter", "Courier Prime", "Courier New", monospace`;
    g.fillText(line, w / 2, (h / (lines.length + 1)) * (i + 1));
  });
  return texture(c);
}
