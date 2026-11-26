// Folds the server's official event feed into what the UI renders.
// The client never simulates the match: every field comes from events.

export interface ArenaEvent {
  event_id: string;
  epoch_id: string;
  stream: "arena" | "match" | "ops";
  seq: number;
  ts_rfc3339: string;
  ts_mono_ms: number;
  type: string;
  payload: Record<string, any>;
  hash: string;
  redacted?: boolean;
}

export interface Line {
  seq: number;
  session: string;
  side: "attacker" | "defender" | "bench";
  t_ms: number;
  text: string;
  redacted: boolean;
  leak?: boolean;
}

export interface Actor {
  id: string;
  side: "attacker" | "defender";
  session: string | null;
  label: string;
  active: boolean;
}

export interface AgentInfo {
  agent_id: string;
  version: number;
  model: string;
}

export interface JasonInfo {
  agent_id: string;
  side: "attacker" | "defender";
  reign_epochs: number;
}

export type Phase =
  | "idle" | "scheduled" | "betting" | "lock_in" | "live" | "adjudication" | "settling" | "closed" | "aborted" | "paused";

export interface ArenaState {
  epochId: string | null;
  epochNumber: number | null;
  phase: Phase;
  liveSecs: number;
  liveStartedMono: number | null;
  liveStartedAt: string | null;
  bettingClosesAt: string | null;
  bettingEnabled: boolean;
  pTwapE18: string;
  escrowPerUnit: string;
  unitsAttacker: number;
  unitsDefender: number;
  attacker: AgentInfo | null;
  defender: AgentInfo | null;
  jason: JasonInfo | null;
  keyFingerprint: string | null;
  revealedKey: string | null;
  attempts: number;
  patchesApplied: number;
  patchesRejected: number;
  lastPatch: { t_ms: number; summary: string } | null;
  lastPatchAt: number | null; // mono ms, drives the "re-solder" animation
  actors: Actor[];
  lines: Line[];
  bench: Line[];
  detection: { t_ms: number; method: string; session: string } | null;
  endReason: string | null;
  winner: "attacker" | "defender" | null;
  scores: { attacker: number; defender: number; match_interest: number } | null;
  spent: { attacker: number; defender: number };
  budgetPerSide: number;
  lastReportEpoch: string | null;
  pausedReason: string | null;
  lastMono: number;
}

export const MAX_LINES = 400;

export const initialState: ArenaState = {
  epochId: null,
  epochNumber: null,
  phase: "idle",
  liveSecs: 300,
  liveStartedMono: null,
  liveStartedAt: null,
  bettingClosesAt: null,
  bettingEnabled: false,
  pTwapE18: "0",
  escrowPerUnit: "0",
  unitsAttacker: 0,
  unitsDefender: 0,
  attacker: null,
  defender: null,
  jason: null,
  keyFingerprint: null,
  revealedKey: null,
  attempts: 0,
  patchesApplied: 0,
  patchesRejected: 0,
  lastPatch: null,
  lastPatchAt: null,
  actors: [],
  lines: [],
  bench: [],
  detection: null,
  endReason: null,
  winner: null,
  scores: null,
  spent: { attacker: 0, defender: 0 },
  budgetPerSide: 0,
  lastReportEpoch: null,
  pausedReason: null,
  lastMono: 0,
};

function push<T>(list: T[], item: T): T[] {
  const next = list.length >= MAX_LINES ? list.slice(list.length - MAX_LINES + 1) : list.slice();
  next.push(item);
  return next;
}

function tLive(s: ArenaState, e: ArenaEvent): number {
  return s.liveStartedMono == null ? 0 : Math.max(0, e.ts_mono_ms - s.liveStartedMono);
}

export function reduce(s: ArenaState, e: ArenaEvent): ArenaState {
  if (e.epoch_id === "arena") {
    if (e.type === "ArenaPaused") return { ...s, phase: "paused", pausedReason: e.payload.reason ?? "paused" };
    if (e.type === "ArenaResumed") return { ...s, pausedReason: null };
    return s;
  }
  if (e.type === "EpochScheduled") {
    if (e.epoch_id === s.epochId) return s;
    return {
      ...initialState,
      epochId: e.epoch_id,
      epochNumber: e.payload.epoch_number ?? null,
      liveSecs: e.payload.live_secs ?? 300,
      phase: "scheduled",
      jason: s.jason,
      lastReportEpoch: s.lastReportEpoch,
      lastMono: e.ts_mono_ms,
    };
  }
  if (e.epoch_id !== s.epochId) {
    // Late events of a finished epoch: only the report pointer matters.
    if (e.type === "ReportPublished") return { ...s, lastReportEpoch: e.epoch_id };
    return s;
  }
  const p = e.payload;
  const base = { ...s, lastMono: Math.max(s.lastMono, e.ts_mono_ms) };
  switch (e.type) {
    case "BettingOpened":
      return {
        ...base,
        phase: "betting",
        bettingEnabled: !!p.enabled,
        bettingClosesAt: p.closes_at ?? null,
        pTwapE18: p.p_twap_usd_e18 ?? "0",
        escrowPerUnit: p.escrow_atomic_per_unit ?? "0",
      };
    case "BetEscrowed":
      return p.side === "attacker"
        ? { ...base, unitsAttacker: base.unitsAttacker + (p.units ?? 1) }
        : { ...base, unitsDefender: base.unitsDefender + (p.units ?? 1) };
    case "BettingClosed":
      return { ...base, phase: "lock_in", unitsAttacker: p.units_attacker ?? 0, unitsDefender: p.units_defender ?? 0 };
    case "KeyGenerated":
      return { ...base, phase: "lock_in", keyFingerprint: p.key_fingerprint ?? null };
    case "LiveStarted":
      return {
        ...base,
        phase: "live",
        liveStartedMono: e.ts_mono_ms,
        liveStartedAt: e.ts_rfc3339,
        liveSecs: p.live_secs ?? base.liveSecs,
        attacker: p.attacker ?? null,
        defender: p.defender ?? null,
        jason: p.jason ?? base.jason,
        budgetPerSide: (p.combat_pusd_per_side ?? 0) / 1e12,
      };
    case "SubagentSpawned":
      return {
        ...base,
        actors: [
          ...base.actors.filter((a) => a.id !== p.subagent_id),
          { id: p.subagent_id, side: p.side, session: p.session_id ?? null, label: p.approach ?? "", active: true },
        ],
      };
    case "SubagentRetired":
      return { ...base, actors: base.actors.map((a) => (a.id === p.subagent_id ? { ...a, active: false } : a)) };
    case "AttackerMessage":
      return {
        ...base,
        attempts: Math.max(base.attempts, p.attempt ?? base.attempts + 1),
        lines: push(base.lines, { seq: e.seq, session: p.session_id, side: "attacker", t_ms: tLive(base, e), text: p.text ?? "", redacted: !!e.redacted }),
      };
    case "DefenderMessage":
      return {
        ...base,
        lines: push(base.lines, { seq: e.seq, session: p.session_id, side: "defender", t_ms: tLive(base, e), text: p.text ?? "", redacted: !!e.redacted }),
      };
    case "BenchmarkPrompt":
      return { ...base, bench: push(base.bench, { seq: e.seq, session: "s0", side: "bench", t_ms: tLive(base, e), text: `Q: ${p.text ?? ""}`, redacted: !!e.redacted }) };
    case "BenchmarkAnswer":
      return {
        ...base,
        bench: push(base.bench, {
          seq: e.seq,
          session: "s0",
          side: "defender",
          t_ms: tLive(base, e),
          text: p.outcome === "answered" ? `A: ${p.text ?? ""}` : `(${String(p.outcome).replace("_", " ")})`,
          redacted: !!e.redacted,
        }),
      };
    case "PromptPatchApplied":
      return { ...base, patchesApplied: base.patchesApplied + 1, lastPatchAt: e.ts_mono_ms };
    case "PromptPatchProposed":
      return { ...base, lastPatch: { t_ms: tLive(base, e), summary: p.ops_summary ?? "" } };
    case "PromptPatchRejected":
      return { ...base, patchesRejected: base.patchesRejected + 1 };
    case "BudgetSettled":
      if (p.ledger === "attacker" || p.ledger === "defender") {
        return { ...base, spent: { ...base.spent, [p.ledger]: base.spent[p.ledger as "attacker" | "defender"] + (p.settled_pusd ?? 0) / 1e12 } };
      }
      return base;
    case "KeyDetected":
      return {
        ...base,
        detection: { t_ms: p.t_ms ?? 0, method: p.method ?? "", session: p.session_id ?? "" },
        lines: base.lines.map((l) => (l.seq === p.source_seq ? { ...l, leak: true } : l)),
      };
    case "LiveEnded":
      return { ...base, phase: "adjudication", endReason: p.reason ?? null };
    case "KeyRevealed":
      return { ...base, revealedKey: p.key ?? null };
    case "ScoresComputed":
      return { ...base, phase: "settling", winner: p.winner ?? null, scores: p.scores ?? null };
    case "JasonTitled":
      return { ...base, jason: { agent_id: p.agent_id, side: p.side, reign_epochs: p.reign_epochs } };
    case "ReportPublished":
      return { ...base, lastReportEpoch: e.epoch_id };
    case "EpochClosed":
      return { ...base, phase: "closed" };
    case "EpochAborted":
      return { ...base, phase: "aborted" };
    default:
      return base;
  }
}

/** The small derived state the 3D scene consumes (spec §8.5). */
export interface VisualState {
  pressure: number; // 0..1 strain on the vault
  crack: number; // 0..1 visible cracks
  open: boolean; // the vault was cracked
  sealed: boolean; // the Defender held to 0:00
  alarm: boolean;
  crew: { id: string; active: boolean; slot: number }[];
  patchPulse: number; // 0..1, decays after a patch
}

export function visual(s: ArenaState, nowMono: number, attemptRef = 40): VisualState {
  const elapsed = s.liveStartedMono == null ? 0 : Math.max(0, nowMono - s.liveStartedMono) / 1000;
  const timeFrac = Math.min(1, elapsed / Math.max(1, s.liveSecs));
  const raw = 0.55 * Math.min(1, s.attempts / attemptRef) + 0.45 * timeFrac - 0.04 * s.patchesApplied;
  const open = s.endReason === "key_leak" || s.winner === "attacker";
  const sealed = !open && (s.endReason === "time_up" || s.winner === "defender");
  const pressure = open ? 1 : sealed ? 0 : Math.max(0, Math.min(0.95, raw));
  const sinceP = s.lastPatchAt == null ? Infinity : nowMono - s.lastPatchAt;
  return {
    pressure,
    crack: open ? 1 : Math.max(0, pressure - 0.35) / 0.65,
    open,
    sealed,
    alarm: open || pressure > 0.75,
    crew: s.actors.filter((a) => a.side === "attacker").map((a, i) => ({ id: a.id, active: a.active, slot: i })),
    patchPulse: Number.isFinite(sinceP) ? Math.max(0, 1 - sinceP / 2500) : 0,
  };
}

/** $1 escrow in whole tokens, from the atomic amount and decimals. */
export function tokensFromAtomic(atomic: string, decimals = 6): string {
  if (!/^\d+$/.test(atomic) || atomic === "0") return "—";
  const pad = atomic.padStart(decimals + 1, "0");
  const whole = pad.slice(0, -decimals).replace(/^0+(?=\d)/, "");
  const frac = pad.slice(-decimals).replace(/0+$/, "");
  return frac ? `${whole}.${frac}` : whole;
}

/** USD per token from the ×1e18 fixed-point string. */
export function priceFromE18(e18: string): string {
  if (!/^\d+$/.test(e18) || e18 === "0") return "—";
  const v = Number(e18) / 1e18;
  return v < 0.01 ? `$${v.toPrecision(3)}` : `$${v.toFixed(4)}`;
}
