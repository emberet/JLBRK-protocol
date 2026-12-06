// Who wears which face. Faces are handed out in the order agents first sit at
// the table: every character is used once before any is used again. Once all
// are taken, a newcomer gets the face of the agent that was retired longest
// ago; the two agents at the table and the title holder are never given away.
//
// Pure and replayed from the full match history (/api/appearances), so every
// viewer sees the same faces, and a face, once given, never changes as the
// history grows (each choice uses only what was known at that match).

import { useEffect, useMemo, useSyncExternalStore } from "react";
import { assignMascot, mascots, useMascots } from "./assign";

/** One match: the epoch, both agents, and the title holder as of the fight. */
export interface Appearance {
  epoch: number;
  attacker: string;
  defender: string;
  jason?: string | null;
}

export function assignFaces(matches: Appearance[], poolSize: number): Map<string, number> {
  const face = new Map<string, number>();
  if (poolSize <= 0) return face;
  const holder: (string | null)[] = Array.from({ length: poolSize }, () => null);
  const lastSeen = new Map<string, number>();
  let free = poolSize;
  for (const m of matches) {
    const keep = new Set([m.attacker, m.defender, m.jason ?? ""]);
    for (const id of [m.attacker, m.defender]) {
      if (face.has(id)) continue;
      let f: number;
      if (free > 0) {
        // The agent's own preferred face, or the next free one after it.
        f = assignMascot(id, poolSize);
        while (holder[f] !== null) f = (f + 1) % poolSize;
        free -= 1;
      } else {
        // All taken: the face of the agent retired longest ago.
        f = -1;
        let oldest = Infinity;
        for (let i = 0; i < poolSize; i++) {
          const h = holder[i]!;
          if (keep.has(h)) continue;
          const seen = lastSeen.get(h) ?? -Infinity;
          if (seen < oldest) {
            oldest = seen;
            f = i;
          }
        }
        if (f < 0) f = assignMascot(id, poolSize);
      }
      holder[f] = id;
      face.set(id, f);
    }
    lastSeen.set(m.attacker, m.epoch);
    lastSeen.set(m.defender, m.epoch);
  }
  return face;
}

// --- The shared registry ---------------------------------------------------

let history: Appearance[] = [];
let live: Appearance | null = null;
let version = 0;
let cache: { key: string; faces: Map<string, number> } | null = null;
const listeners = new Set<() => void>();

function notify() {
  version += 1;
  listeners.forEach((f) => f());
}

function current(): Map<string, number> {
  const n = mascots().length;
  const key = `${version}:${n}`;
  if (cache?.key !== key) {
    const all = live && !history.some((m) => m.epoch === live!.epoch) ? [...history, live] : history;
    cache = { key, faces: assignFaces(all, n) };
  }
  return cache.faces;
}

/** The face (pool index) of an agent: its registered one, else its hash. */
export function faceOf(agentId: string): number {
  return current().get(agentId) ?? assignMascot(agentId, mascots().length);
}

let loading: Promise<void> | null = null;

/** Fetch the match history (again when `refresh`, e.g. after a new report). */
export function loadAppearances(refresh = false): Promise<void> {
  if (loading && !refresh) return loading;
  loading = fetch("/api/appearances", { cache: "no-cache" })
    .then((r) => (r.ok ? (r.json() as Promise<{ matches: [number, string, string, string | null][] }>) : null))
    .then((d) => {
      if (!d?.matches) return;
      history = d.matches.map(([epoch, attacker, defender, jason]) => ({ epoch, attacker, defender, jason }));
      notify();
    })
    .catch(() => undefined);
  return loading;
}

/** The match at the table right now, before its report exists. */
export function setLiveMatch(m: Appearance | null): void {
  const same = m && live && m.epoch === live.epoch && m.attacker === live.attacker && m.defender === live.defender && m.jason === live.jason;
  if (same || (!m && !live)) return;
  live = m;
  notify();
}

/** `faceOf`, re-rendering when the history or the character pool changes.
 * `reportKey` refetches the history (pass the latest report's epoch). */
export function useFaces(reportKey: string | number | null = null): (agentId: string) => number {
  const v = useSyncExternalStore(
    (f) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    () => version,
  );
  const pool = useMascots();
  useEffect(() => {
    void loadAppearances(reportKey != null);
  }, [reportKey]);
  return useMemo(() => (id: string) => faceOf(id), [v, pool]); // eslint-disable-line react-hooks/exhaustive-deps
}
