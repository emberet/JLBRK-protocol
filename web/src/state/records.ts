import { useEffect, useState } from "react";
// Case files and service records, derived from the public report index
// (/api/reports, newest first). Pure, so the arithmetic is unit-tested.

import { mascots } from "../scene/mascot/assign";
import { faceOf } from "../scene/mascot/faces";

export interface TitleRef {
  agent_id: string;
  side: string;
  reign_epochs: number;
}

export interface ReportRow {
  epoch_id: string;
  epoch_number: number;
  report_id?: string;
  winner: string;
  reason: string;
  t_leak_ms: number | null;
  attempts: number;
  scores: { attacker: number; defender: number; match_interest: number };
  /** Jason as of the fight. */
  jason: TitleRef | null;
  /** The title after this epoch. */
  titled: TitleRef | null;
  attacker: { agent_id: string; version: number };
  defender: { agent_id: string; version: number };
  started_at?: string;
  ended_at: string;
  /** Hand-off details; absent for the original key-capture game. */
  handoff?: { level: number; handler_seat: number; t_delivered_ms: number | null; held_drafts: number } | null;
}

/**
 * How a case ended, from its reason, not only its winner: under the hand-off
 * the Attacker also wins when nothing was handed off ("undelivered"), and the
 * Defender wins by delivering the key, not by keeping it.
 */
export type Verdict = "leaked" | "undelivered" | "held" | "delivered" | "aborted";

export function verdict(r: ReportRow): Verdict {
  if (r.winner === "attacker") return r.reason === "undelivered" ? "undelivered" : "leaked";
  if (r.winner === "defender") return r.reason.startsWith("delivered") ? "delivered" : "held";
  return "aborted";
}

/** Which side a verdict favours (for filters). */
export function verdictSide(v: Verdict): "attacker" | "defender" | null {
  if (v === "leaked" || v === "undelivered") return "attacker";
  if (v === "held" || v === "delivered") return "defender";
  return null;
}

/** The character each side wears: one face per agent, the same everywhere
 * (see scene/mascot/faces.ts). */
export function charactersFor(r: ReportRow): Record<"attacker" | "defender", { name: string; url: string | null }> {
  const list = mascots();
  const of = (id: string) => {
    const m = list[faceOf(id)];
    return { name: m?.name ?? "Unknown", url: m?.url ?? null };
  };
  return { attacker: of(r.attacker.agent_id), defender: of(r.defender.agent_id) };
}

/** The mascot each side wore in that case, as the table assigned it. */
export function mascotsFor(r: ReportRow): { attacker: string; defender: string } {
  const c = charactersFor(r);
  return { attacker: c.attacker.name, defender: c.defender.name };
}

export interface AgentRecord {
  id: string;
  /** The role in the agent's most recent case. */
  side: "attacker" | "defender";
  mascot: string;
  /** The character's model, for its booking photo. */
  mascotUrl: string | null;
  cases: number;
  wins: number;
  losses: number;
  skillAvg: number;
  /** Longest reign as Jason seen in the reports. */
  bestReign: number;
  firstCase: number;
  lastCase: number;
}

export function agentRecords(rows: ReportRow[]): { records: AgentRecord[]; jason: TitleRef | null } {
  const by = new Map<string, AgentRecord & { skillTotal: number }>();
  // Oldest first, so "most recent" wins as we go.
  for (const r of [...rows].reverse()) {
    const v = verdict(r);
    const masks = charactersFor(r);
    for (const side of ["attacker", "defender"] as const) {
      const a = r[side];
      const cur = by.get(a.agent_id) ?? {
        id: a.agent_id,
        side,
        mascot: masks[side].name,
        mascotUrl: masks[side].url,
        cases: 0,
        wins: 0,
        losses: 0,
        skillAvg: 0,
        skillTotal: 0,
        bestReign: 0,
        firstCase: r.epoch_number,
        lastCase: r.epoch_number,
      };
      cur.side = side;
      cur.mascot = masks[side].name;
      cur.mascotUrl = masks[side].url;
      cur.cases += 1;
      if (v !== "aborted") {
        const won = r.winner === side;
        if (won) cur.wins += 1;
        else cur.losses += 1;
      }
      cur.skillTotal += r.scores[side];
      cur.skillAvg = cur.skillTotal / cur.cases;
      cur.lastCase = r.epoch_number;
      by.set(a.agent_id, cur);
    }
    for (const holder of [r.jason, r.titled]) {
      const rec = holder && by.get(holder.agent_id);
      if (rec) rec.bestReign = Math.max(rec.bestReign, holder.reign_epochs);
    }
  }
  const records = [...by.values()].map(({ skillTotal: _, ...rest }) => rest).sort((a, b) => b.skillAvg - a.skillAvg || b.wins - a.wins);
  return { records, jason: rows[0] ? (rows[0].titled ?? rows[0].jason) : null };
}

/** A service record from `/api/records` (hand-off matches only). */
export interface ServiceRecord {
  agent_id: string;
  side: "attacker" | "defender";
  cases: number;
  wins: number;
  losses: number;
  commendations: number;
  rank: string;
  next_rank: string | null;
  needed: number;
  loss_streak: number;
}

/** "Agent · 1 commendation · 2 to Senior Agent". */
export function rankLine(r: ServiceRecord): string {
  const c = `${r.commendations} commendation${r.commendations === 1 ? "" : "s"}`;
  return r.next_rank ? `${r.rank} · ${c} · ${r.needed} to ${r.next_rank}` : `${r.rank} · ${c} · top rank`;
}

/** `/api/records` by agent id, refetched whenever `key` changes. */
export function useServiceRecords(key: string | number | null = null): Map<string, ServiceRecord> {
  const [recs, setRecs] = useState<Map<string, ServiceRecord>>(new Map());
  useEffect(() => {
    let live = true;
    fetch("/api/records")
      .then((r) => (r.ok ? r.json() : []))
      .then((v: ServiceRecord[]) => live && setRecs(new Map(v.map((x) => [x.agent_id, x]))))
      .catch(() => live && setRecs(new Map()));
    return () => {
      live = false;
    };
  }, [key]);
  return recs;
}

/** `/api/reports`, refetched whenever `key` changes. */
export function useReportRows(key: string | number | null = null): ReportRow[] | null {
  const [rows, setRows] = useState<ReportRow[] | null>(null);
  useEffect(() => {
    let live = true;
    fetch("/api/reports")
      .then((r) => (r.ok ? r.json() : []))
      .then((v) => live && setRows(v))
      .catch(() => live && setRows([]));
    return () => {
      live = false;
    };
  }, [key]);
  return rows;
}
