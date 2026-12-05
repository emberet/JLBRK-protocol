import { useEffect, useState } from "react";
// Case files and service records, derived from the public report index
// (/api/reports, newest first). Pure, so the arithmetic is unit-tested.

import { assignTable, mascots } from "../scene/mascot/assign";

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
}

export type Verdict = "leaked" | "held" | "aborted";

export function verdict(r: ReportRow): Verdict {
  if (r.winner === "attacker") return "leaked";
  if (r.winner === "defender") return "held";
  return "aborted";
}

/** The character each side wore in that case, as the table assigned it. */
export function charactersFor(r: ReportRow): Record<"attacker" | "defender", { name: string; url: string | null }> {
  const side = r.jason?.side === "attacker" || r.jason?.side === "defender" ? r.jason.side : null;
  const jasonSeated = side && r.jason && r[side].agent_id === r.jason.agent_id ? side : null;
  const idx = assignTable({ attacker: r.attacker.agent_id, defender: r.defender.agent_id }, jasonSeated);
  const list = mascots();
  const of = (i: number | null) => {
    const m = i != null && i >= 0 ? list[i] : undefined;
    return { name: m?.name ?? "Unknown", url: m?.url ?? null };
  };
  return { attacker: of(idx.attacker), defender: of(idx.defender) };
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
        const won = (v === "leaked") === (side === "attacker");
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
