// The Tower: standings and agent files from the API. Floors are a ranking
// signal, not betting odds.

import { useEffect, useMemo, useState } from "react";
import { assignRoster } from "../scene/mascot/assign";

export type SideName = "attacker" | "defender";

export type Tier = "lobby" | "lower" | "upper" | "master" | "penthouse";
export type BoutKind = "ranked" | "title" | "summit";

export interface Standing {
  tier: Tier;
  placed: boolean;
  marks: number;
  upper: { wins: number; losses: number } | null;
  shot: boolean;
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
  upper?: [number, number];
  placement?: boolean;
}

export interface TowerRules {
  floors: number;
  class: number;
  upper_floor: number;
  master_floors: number;
  title_wins: number;
  upper_loss_limit: number;
  summit_every: number;
  placement_decisive_floor: number;
}

export interface TowerMove {
  agent_id: string;
  side: SideName;
  from_floor: number;
  to_floor: number;
  wins: number;
  losses: number;
  streak: number;
  marks?: number;
  upper?: [number, number];
  shot?: boolean;
  rank_after?: Tier;
  sent_down?: boolean;
  placement?: boolean;
}

export interface TowerUpdate {
  epoch_number: number;
  winner: TowerMove;
  loser: TowerMove;
  decisive: boolean;
  retired: string | null;
  entered: { agent_id: string; side: SideName; version: number; floor: number } | null;
  bout?: BoutKind;
  stake?: boolean;
}

export interface TowerView {
  enabled: boolean;
  open: boolean;
  floors: number;
  opened_before_epoch?: number;
  season?: number;
  summit_in?: number;
  rules?: TowerRules;
  jason?: { agent_id: string; side: SideName; reign_epochs: number; title_since_epoch: string } | null;
  standings: Standing[];
  retired: Standing[];
  current?: { epoch_number: number; attacker: TowerSeat; defender: TowerSeat; bout?: BoutKind; floor?: number; challenger?: string; stake?: boolean } | null;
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
  bout?: BoutKind | null;
  stake?: boolean;
  rank_after?: Tier | null;
  sent_down?: boolean;
  placement?: boolean;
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

export const DEFAULT_RULES: TowerRules = {
  floors: 100,
  class: 10,
  upper_floor: 80,
  master_floors: 10,
  title_wins: 5,
  upper_loss_limit: 3,
  summit_every: 60,
  placement_decisive_floor: 30,
};

/** Where a floor sits in the Tower (mirrors `jlbrk_tower::tier`). */
export function tierOf(floor: number, r: TowerRules = DEFAULT_RULES): Tier {
  if (floor >= r.floors) return "penthouse";
  if (floor >= r.floors - r.master_floors) return "master";
  if (floor >= r.upper_floor) return "upper";
  if (floor <= 1) return "lobby";
  return "lower";
}

export const TIER_LABEL: Record<Tier, string> = {
  lobby: "The lobby",
  lower: "Lower tower",
  upper: "Upper tower",
  master: "Floor Masters",
  penthouse: "The penthouse",
};

/** What a pairing is for, in words. */
export function boutLabel(bout: BoutKind | undefined | null, stake: boolean | undefined): string | null {
  if (bout === "summit") return stake ? "The Summit · for the penthouse" : "The Summit";
  if (bout === "title") return stake ? "Title bout · for the penthouse" : "Title bout · for a master's floor";
  return null;
}

/** Standings grouped by tier, top tier first; lower-tower agents by class. */
export function groupByTier(standings: Standing[]): { tier: Tier; groups: { floor: number; agents: Standing[] }[] }[] {
  const order: Tier[] = ["penthouse", "master", "upper", "lower", "lobby"];
  return order
    .map((tier) => ({ tier, groups: groupByFloor(standings.filter((s) => s.tier === tier)) }))
    .filter((t) => t.groups.length > 0);
}
