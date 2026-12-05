// Which mascot sits in for which agent. Pure and deterministic, so every
// viewer sees the same face for the same agent, and Jason keeps theirs for as
// long as they hold the chair.

export interface Mascot {
  id: string;
  name: string;
  kind: "human" | "robot";
  url: string;
}

/** The bundled CC0 pool (web/public/models/catalog.json lists the sources). */
export const MASCOTS: Mascot[] = [
  { id: "mafiossini", name: "Mafiossini", kind: "human", url: "/models/vrm/mafiossini.vrm" },
  { id: "polybot", name: "Polybot", kind: "robot", url: "/models/vrm/polybot.vrm" },
  { id: "oldmoustache", name: "Old Moustache", kind: "human", url: "/models/vrm/oldmoustache.vrm" },
  { id: "badbot", name: "Bad Bot", kind: "robot", url: "/models/vrm/badbot.vrm" },
  { id: "kate", name: "Kate", kind: "human", url: "/models/vrm/kate.vrm" },
  { id: "cyberpal", name: "Cyberpal", kind: "robot", url: "/models/vrm/cyberpal.vrm" },
  { id: "bizdude", name: "Bizdude", kind: "human", url: "/models/vrm/bizdude.vrm" },
  { id: "cosmicbot", name: "Cosmic Bot", kind: "robot", url: "/models/vrm/cosmicbot.vrm" },
  { id: "robert", name: "Robert", kind: "human", url: "/models/vrm/robert.vrm" },
];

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
  poolSize = MASCOTS.length,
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

/**
 * Faces for a whole roster: the longest-serving agents pick first (by hash,
 * stepping to the next free face on a collision), so a face never depends on
 * who sits across the table and never changes while an agent is on the roster.
 */
export function assignRoster(agents: { agent_id: string; joined_epoch: number }[], poolSize = MASCOTS.length): Record<string, number> {
  const out: Record<string, number> = {};
  if (poolSize <= 0) return out;
  const taken = new Set<number>();
  const order = [...agents].sort((a, b) => a.joined_epoch - b.joined_epoch || (a.agent_id < b.agent_id ? -1 : a.agent_id > b.agent_id ? 1 : 0));
  for (const a of order) {
    let i = fnv1a(a.agent_id) % poolSize;
    for (let k = 0; k < poolSize && taken.has(i); k++) i = (i + 1) % poolSize;
    out[a.agent_id] = i;
    if (taken.size < poolSize) taken.add(i);
  }
  return out;
}

/** Faces for the two chairs: the roster's if both agents are on it, else `assignTable`. */
export function facesFor(
  seats: { attacker: string | null; defender: string | null },
  jasonSide: "attacker" | "defender" | null,
  roster: Record<string, number> | null,
): { attacker: number | null; defender: number | null } {
  if (roster) {
    const a = seats.attacker ? roster[seats.attacker] : undefined;
    const d = seats.defender ? roster[seats.defender] : undefined;
    if ((seats.attacker == null || a != null) && (seats.defender == null || d != null) && (a == null || d == null || a !== d)) {
      return { attacker: a ?? null, defender: d ?? null };
    }
  }
  return assignTable(seats, jasonSide);
}
