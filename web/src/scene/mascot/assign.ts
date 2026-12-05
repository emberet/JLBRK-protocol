import { useEffect, useSyncExternalStore } from "react";

// Which mascot sits in for which agent. Pure and deterministic, so every
// viewer sees the same face for the same agent, and Jason keeps theirs for as
// long as they hold the chair.

export interface Mascot {
  id: string;
  name: string;
  url: string;
  /** The character's number in its series, e.g. "R1-046" or "046". */
  number?: string;
}

/** The nine bundled CC0 characters (web/public/models/catalog.json lists the
 * sources). Used until the full pool is downloaded and served. */
export const MASCOTS: Mascot[] = [
  { id: "mafiossini", name: "Mafiossini", url: "/models/vrm/mafiossini.vrm" },
  { id: "polybot", name: "Polybot", url: "/models/vrm/polybot.vrm" },
  { id: "oldmoustache", name: "Old Moustache", url: "/models/vrm/oldmoustache.vrm" },
  { id: "badbot", name: "Bad Bot", url: "/models/vrm/badbot.vrm" },
  { id: "kate", name: "Kate", url: "/models/vrm/kate.vrm" },
  { id: "cyberpal", name: "Cyberpal", url: "/models/vrm/cyberpal.vrm" },
  { id: "bizdude", name: "Bizdude", url: "/models/vrm/bizdude.vrm" },
  { id: "cosmicbot", name: "Cosmic Bot", url: "/models/vrm/cosmicbot.vrm" },
  { id: "robert", name: "Robert", url: "/models/vrm/robert.vrm" },
];

// --- The character pool ---------------------------------------------------
//
// `tools/fetch-avatars.py` downloads ~250 CC0 characters (Polygonal Mind's
// 100Avatars) and writes an index that jlbrk-api serves at
// /models/pool/index.json. Every viewer of one server sees the same pool, so
// an agent's face is the same for everyone.

let pool: Mascot[] = MASCOTS;
let loading: Promise<void> | null = null;
const listeners = new Set<() => void>();

/** The characters faces are drawn from (the pool once loaded, else the bundled nine). */
export function mascots(): Mascot[] {
  return pool;
}

export function setMascotPool(list: Mascot[]): void {
  if (list.length === 0) return;
  pool = list;
  listeners.forEach((f) => f());
}

interface PoolIndex {
  characters: { id: string; name: string; number?: string; file: string }[];
}

/** Load the downloaded pool once, if the server has one. */
export function loadMascotPool(): Promise<void> {
  loading ??= fetch("/models/pool/index.json", { cache: "no-cache" })
    .then((r) => (r.ok ? (r.json() as Promise<PoolIndex>) : null))
    .then((idx) => {
      if (idx?.characters?.length) {
        setMascotPool(idx.characters.map((c) => ({ id: c.id, name: c.name, number: c.number, url: `/models/pool/${c.file}` })));
      }
    })
    .catch(() => undefined);
  return loading;
}

/** The current pool; re-renders when the downloaded pool arrives. */
export function useMascots(): Mascot[] {
  const list = useSyncExternalStore(
    (f) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    mascots,
  );
  useEffect(() => {
    void loadMascotPool();
  }, []);
  return list;
}

/** 32-bit FNV-1a. */
export function fnv1a(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/**
 * The pool index for `agentId`. When that index is already `taken` by the
 * agent across the table, step to the next free one so the two never match.
 */
export function assignMascot(agentId: string, poolSize: number, taken: number | null = null): number {
  if (poolSize <= 0) return -1;
  let i = fnv1a(agentId) % poolSize;
  if (taken === i && poolSize > 1) i = (i + 1) % poolSize;
  return i;
}

/**
 * Mascots for both chairs. Jason (or, before anyone holds the title, the
 * Defender) is placed first and never moves; the other seat steps aside on a
 * collision.
 */
export function assignTable(
  seats: { attacker: string | null; defender: string | null },
  jasonSide: "attacker" | "defender" | null,
  poolSize = mascots().length,
): { attacker: number | null; defender: number | null } {
  const first = jasonSide ?? "defender";
  const second = first === "attacker" ? "defender" : "attacker";
  const out: { attacker: number | null; defender: number | null } = { attacker: null, defender: null };
  const a = seats[first];
  if (a) out[first] = assignMascot(a, poolSize);
  const b = seats[second];
  if (b) out[second] = assignMascot(b, poolSize, out[first]);
  return out;
}

