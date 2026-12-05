// The Tower: standings and agent files from the API. Floors are a ranking
// signal, not betting odds.

import { useEffect, useMemo, useState } from "react";
import { assignRoster } from "../scene/mascot/assign";

export type SideName = "attacker" | "defender";

export interface Standing {
  rank: number | null;
  agent_id: string;
  side: SideName;
  version: number;
  floor: number;
  best_floor: number;
  wins: number;
  losses: number;
  streak: number;
  active: boolean;
  joined_epoch: number;
  last_epoch: number;
  parent: string | null;
  jason: boolean;
}

export interface TowerSeat {
  agent_id: string;
  version: number;
  floor: number;
  wins: number;
  losses: number;
}

export interface TowerMove {
  agent_id: string;
  side: SideName;
  from_floor: number;
  to_floor: number;
  wins: number;
  losses: number;
  streak: number;
}

export interface TowerUpdate {
  epoch_number: number;
  winner: TowerMove;
  loser: TowerMove;
  decisive: boolean;
  retired: string | null;
  entered: { agent_id: string; side: SideName; version: number; floor: number } | null;
}

export interface TowerView {
  enabled: boolean;
  open: boolean;
  floors: number;
  opened_before_epoch?: number;
  jason?: { agent_id: string; side: SideName; reign_epochs: number; title_since_epoch: string } | null;
  standings: Standing[];
  retired: Standing[];
  current?: { epoch_number: number; attacker: TowerSeat; defender: TowerSeat } | null;
  recent?: { epoch_id: string; update: TowerUpdate }[];
}

export interface AgentMatch {
  epoch_id: string;
  epoch_number: number;
  won: boolean;
  side: SideName;
  opponent: string;
  from_floor: number | null;
  to_floor: number | null;
  decisive: boolean | null;
  retired: boolean;
  report: string;
}

export interface AgentFile {
  agent_id: string;
  standing: Standing | null;
  card: { side: SideName; version: number; lineage: string[]; style_notes: string; preferred_subagents: number; effort: string; card_hash: string } | null;
  matches: AgentMatch[];
  versions: { epoch_id: string; job: string; version: number; fallback: boolean }[];
}

/** `/api/tower`, refetched whenever `key` changes (a new pairing or result). */
export function useTower(key: string | number | null = null): TowerView | null {
  const [t, setT] = useState<TowerView | null>(null);
  useEffect(() => {
    let live = true;
    fetch("/api/tower")
      .then((r) => (r.ok ? r.json() : null))
      .then((v) => live && setT(v))
      .catch(() => live && setT(null));
    return () => {
      live = false;
    };
  }, [key]);
  return t;
}

export function useAgentFile(id: string | null, key: string | number | null = null): AgentFile | null | "missing" {
  const [a, setA] = useState<AgentFile | null | "missing">(null);
  useEffect(() => {
    if (!id) return;
    let live = true;
    setA(null);
    fetch(`/api/agents/${encodeURIComponent(id)}`)
      .then((r) => (r.status === 404 ? "missing" : r.ok ? r.json() : null))
      .then((v) => live && setA(v))
      .catch(() => live && setA(null));
    return () => {
      live = false;
    };
  }, [id, key]);
  return a;
}

/** Distinct faces for the active roster. */
export function useRosterFaces(t: TowerView | null): Record<string, number> | null {
  return useMemo(() => (t?.open ? assignRoster(t.standings) : null), [t]);
}

/** Standings grouped by floor, top floor first (empty floors left out). */
export function groupByFloor(standings: Standing[]): { floor: number; agents: Standing[] }[] {
  const by = new Map<number, Standing[]>();
  for (const s of standings) by.set(s.floor, [...(by.get(s.floor) ?? []), s]);
  return [...by.entries()].sort((a, b) => b[0] - a[0]).map(([floor, agents]) => ({ floor, agents }));
}
