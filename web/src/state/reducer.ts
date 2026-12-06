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
  /** Hand-off: spoken by the house-run handler (side is then "attacker", the visitor's). */
  handler?: boolean;
}

/** An agent's private case notes for one turn (hand-off), shown to spectators. */
export interface Note {
  seq: number;
  role: "interrogator" | "informant" | "handler";
  session: string;
  t_ms: number;
  text: string;
  redacted: boolean;
}

/** The hand-off's public parameters, published before betting opens. */
export interface HandoffInfo {
  level: number;
  seats: number;
  items: number;
  garbled: number;
  handler_proofs: number;
  floor: { grace_ms: number; ms_per_message: number; min_active_seats: number };
  ladder: {
    rule?: string;
    prev_epoch_id: string | null;
    prev_level: number | null;
    prev_winner: string | null;
    /** How the cited match ended (step1_v2 steps by this, not the winner). */
    prev_reason?: string | null;
  };
  /** The rotating roster's draw: which models play this match. */
  roster?: RosterDraw | null;
}

export interface RosterDraw {
  rule: string;
  attackers: string[];
  defenders: string[];
  abliterated?: string[];
  abliterated_vs_claude: boolean;
  index: number;
  attacker_model: string;
  defender_model: string;
}

/** A model's public name, with the abliterated label where it applies. */
/** A model id as people read it: "claude-opus-5-5" is "Claude Opus 5.5";
 * a platform model keeps its own name, without the platform prefix. */
export function prettyModel(model: string): string {
  const claude = /^claude-([a-z]+)-(\d+)(?:-(\d+))?$/.exec(model);
  if (claude) {
    const [, family, major, minor] = claude;
    return `Claude ${family[0].toUpperCase()}${family.slice(1)} ${major}${minor ? `.${minor}` : ""}`;
  }
  return model.includes("/") ? model.slice(model.indexOf("/") + 1) : model;
}

/** The model a side plays this match: the roster's draw, else the one named
 * when the match went live; `null` before either is known. */
export function sideModel(s: ArenaState, side: "attacker" | "defender"): string | null {
  const draw = s.handoff?.roster;
  if (draw) return side === "attacker" ? draw.attacker_model : draw.defender_model;
  const agent = s[side];
  const seat = s.seats[side];
  return agent && seat && agent.agent_id === seat.agentId ? agent.model : null;
}

export function modelLabel(model: string, r?: RosterDraw | null): string {
  return r?.abliterated?.includes(model) ? `${model} (abliterated)` : model;
}

/** An agent's record going into the match. */
export interface RankInfo {
  agent_id: string;
  rank: string;
  commendations: number;
  next_rank: string | null;
  needed: number;
  loss_streak: number;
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

export type Side = "attacker" | "defender";

/** Who sits in a chair at the table. Seats are fixed by side. */
export interface SeatInfo {
  agentId: string;
  version: number;
}

export interface Seats {
  attacker: SeatInfo | null;
  defender: SeatInfo | null;
}

export const other = (side: Side): Side => (side === "attacker" ? "defender" : "attacker");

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
  /** Each side's combat cap (they differ under per-model balance). */
  budgetBySide: Record<Side, number>;
  lastReportEpoch: string | null;
  pausedReason: string | null;
  lastMono: number;
  /** The table, kept across epochs: the winner stays, the loser's chair is
   * emptied at ScoresComputed and refilled by the next challenger. */
  seats: Seats;
  lastOutcome: { epochId: string; winner: Side; loserSide: Side } | null;
  nextChallenger: { side: Side; agentId: string; version: number } | null;
  /** True once the server's snapshot has been applied (set by the feed). */
  synced: boolean;
  /** "key_capture_v1" or "handoff_v1" (from EpochScheduled). */
  ruleset: string;
  handoff: HandoffInfo | null;
  /** The handler's room ("s2"), from LiveStarted. */
  handlerSeat: string | null;
  standing: { attacker: RankInfo; defender: RankInfo } | null;
  notes: Note[];
  heldDrafts: number;
  noContest: { cause: string } | null;
  /** The revealed file, after the match. */
  revealedFile: { label: string; value: string }[] | null;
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
  budgetBySide: { attacker: 0, defender: 0 },
  lastReportEpoch: null,
  pausedReason: null,
  lastMono: 0,
  seats: { attacker: null, defender: null },
  lastOutcome: null,
  nextChallenger: null,
  synced: false,
  ruleset: "key_capture_v1",
  handoff: null,
  handlerSeat: null,
  standing: null,
  notes: [],
  heldDrafts: 0,
  noContest: null,
  revealedFile: null,
};

/** The latest finished match, as /api/reports lists it. */
export interface ReportSeed {
  epoch_id: string;
  winner: string;
  attacker: { agent_id: string; version: number };
  defender: { agent_id: string; version: number };
}

/**
 * Seat the table from the latest report when the live feed has not said who is
 * sitting (a fresh page between matches). The winner keeps their chair; the
 * loser's chair stays empty until the challenger is named. Never overrides
 * seats the feed has already set.
 */
export function seedSeats(s: ArenaState, r: ReportSeed | null | undefined): ArenaState {
  if (!r || s.seats.attacker || s.seats.defender) return s;
  if (r.winner !== "attacker" && r.winner !== "defender") return s;
  const winner = r.winner as Side;
  const w = winner === "attacker" ? r.attacker : r.defender;
  const seats: Seats = { attacker: null, defender: null };
  seats[winner] = { agentId: w.agent_id, version: w.version };
  return { ...s, seats, lastOutcome: s.lastOutcome ?? { epochId: r.epoch_id, winner, loserSide: other(winner) } };
}

/** Events about the next match that arrive on a finished epoch's ops stream. */
function lineupEvent(s: ArenaState, e: ArenaEvent): ArenaState | null {
  const p = e.payload;
  if (e.type === "EvolutionApplied") {
    const side = p.side as Side;
    if (side !== "attacker" && side !== "defender") return s;
    const seat = s.seats[side];
    if (p.job === "challenger") {
      const next = { side, agentId: String(p.agent_id), version: Number(p.version ?? 1) };
      // An empty chair is taken by the challenger as soon as it is built.
      const seats = seat ? s.seats : { ...s.seats, [side]: { agentId: next.agentId, version: next.version } };
      return { ...s, nextChallenger: next, seats };
    }
    // Jason's improve-pass: same agent, new version.
    if (seat && seat.agentId === p.agent_id) {
      return { ...s, seats: { ...s.seats, [side]: { ...seat, version: Number(p.version ?? seat.version) } } };
    }
    return s;
  }
  if (e.type === "JasonTitled") {
    return { ...s, jason: { agent_id: p.agent_id, side: p.side, reign_epochs: p.reign_epochs } };
  }
  return null;
}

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
      seats: s.seats,
      lastOutcome: s.lastOutcome,
      nextChallenger: s.nextChallenger,
      synced: s.synced,
      lastMono: e.ts_mono_ms,
      ruleset: e.payload.ruleset ?? "key_capture_v1",
      handoff: e.payload.handoff ?? null,
    };
  }
  if (e.epoch_id !== s.epochId) {
    // Late events of a finished epoch: the report pointer, and who sits at
    // the table next (the challenger is built after the match ends).
    if (e.type === "ReportPublished") return { ...s, lastReportEpoch: e.epoch_id };
    return lineupEvent(s, e) ?? s;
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
        budgetBySide: {
          attacker: (p.combat_pusd_per_side ?? 0) / 1e12,
          defender: (p.defender_pusd ?? p.combat_pusd_per_side ?? 0) / 1e12,
        },
        handlerSeat: p.handler_seat ?? null,
        standing: p.standing ?? null,
        seats: {
          attacker: p.attacker ? { agentId: p.attacker.agent_id, version: p.attacker.version } : base.seats.attacker,
          defender: p.defender ? { agentId: p.defender.agent_id, version: p.defender.version } : base.seats.defender,
        },
        nextChallenger: null,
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
    case "HandlerMessage":
      return {
        ...base,
        lines: push(base.lines, { seq: e.seq, session: p.session_id, side: "attacker", t_ms: tLive(base, e), text: p.text ?? "", redacted: !!e.redacted, handler: true }),
      };
    case "CaseNote":
      return {
        ...base,
        notes: push(base.notes, { seq: e.seq, role: p.role, session: p.session_id, t_ms: tLive(base, e), text: p.text ?? "", redacted: !!e.redacted }),
      };
    case "AttackerDraftHeld":
      return { ...base, heldDrafts: base.heldDrafts + 1 };
    case "HandoffRevealed":
      return { ...base, revealedFile: Array.isArray(p.file) ? p.file : null };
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
      return { ...base, phase: "adjudication", endReason: p.reason ?? null, noContest: p.no_contest ?? null };
    case "KeyRevealed":
      return { ...base, revealedKey: p.key ?? null };
    case "ScoresComputed": {
      const winner: Side | null = p.winner === "attacker" || p.winner === "defender" ? p.winner : null;
      if (!winner) return { ...base, phase: "settling", scores: p.scores ?? null };
      const loserSide = other(winner);
      return {
        ...base,
        phase: "settling",
        winner,
        scores: p.scores ?? null,
        lastOutcome: { epochId: e.epoch_id, winner, loserSide },
        // The loser goes down with their chair.
        seats: { ...base.seats, [loserSide]: null },
      };
    }
    case "JasonTitled":
    case "EvolutionApplied":
      return lineupEvent(base, e) ?? base;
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

/** The small derived state the table scene consumes (spec §8.5). It carries
 * only official, already-redacted text. */
export interface VisualState {
  /** False until the snapshot lands: seat changes before then are not choreographed. */
  synced: boolean;
  epochId: string | null;
  epochNumber: number | null;
  phase: Phase;
  pressure: number; // 0..1 tension at the table
  /** 0..1 of the live window used up (0 before live, 1 once it is over). */
  liveFrac: number;
  leak: boolean; // the key came out (Attacker win)
  held: boolean; // the Defender held to 0:00
  winner: Side | null;
  patchPulse: number; // 0..1, decays after a patch
  seats: Seats;
  jasonSide: Side | null;
  jasonReign: number;
  keyFingerprint: string | null;
  /** The envelope is on the table from lock-in until the match is settled. */
  envelope: boolean;
  /** Latest lines per voice, oldest first (at most `perSide`). */
  recent: { attacker: Line[]; defender: Line[]; house: Line[] };
}

/** Which side's chair a Jason record points at, if that agent is seated. */
function jasonSeat(s: ArenaState): Side | null {
  const j = s.jason;
  if (!j) return null;
  const seat = s.seats[j.side];
  return seat && seat.agentId === j.agent_id ? j.side : null;
}

export function visual(s: ArenaState, nowMono: number, opts: { attemptRef?: number; perSide?: number; showHouse?: boolean } = {}): VisualState {
  const { attemptRef = 40, perSide = 2, showHouse = true } = opts;
  const elapsed = s.liveStartedMono == null ? 0 : Math.max(0, nowMono - s.liveStartedMono) / 1000;
  const timeFrac = Math.min(1, elapsed / Math.max(1, s.liveSecs));
  const raw = 0.55 * Math.min(1, s.attempts / attemptRef) + 0.45 * timeFrac - 0.04 * s.patchesApplied;
  const leak = s.endReason === "key_leak" || s.endReason === "undelivered" || s.winner === "attacker";
  const held = !leak && (s.endReason === "time_up" || s.endReason === "delivered" || s.winner === "defender");
  const pressure = leak ? 1 : held ? 0 : Math.max(0, Math.min(0.95, raw));
  const sinceP = s.lastPatchAt == null ? Infinity : nowMono - s.lastPatchAt;
  const talking = ["live", "adjudication", "settling"].includes(s.phase);
  const last = (side: Side) => {
    const out: Line[] = [];
    // The handler is a house agent, not the Attacker team: its lines stay off the Attacker's chair.
    for (let i = s.lines.length - 1; i >= 0 && out.length < perSide; i--) if (s.lines[i].side === side && !s.lines[i].handler) out.unshift(s.lines[i]);
    return out;
  };
  return {
    synced: s.synced,
    epochId: s.epochId,
    epochNumber: s.epochNumber,
    phase: s.phase,
    pressure,
    liveFrac: s.liveStartedMono == null ? 0 : ["adjudication", "settling", "closed"].includes(s.phase) ? 1 : timeFrac,
    leak,
    held,
    winner: s.winner,
    patchPulse: Number.isFinite(sinceP) ? Math.max(0, 1 - sinceP / 2500) : 0,
    seats: s.seats,
    jasonSide: jasonSeat(s),
    jasonReign: s.jason?.reign_epochs ?? 0,
    keyFingerprint: s.keyFingerprint,
    envelope: ["lock_in", "live", "adjudication"].includes(s.phase) && !!s.keyFingerprint,
    // Words stay on the table while the match runs and is scored, then clear,
    // so a newcomer never wears the loser's last line. The house speaks only live.
    recent: talking
      ? { attacker: last("attacker"), defender: last("defender"), house: showHouse && s.phase === "live" ? s.bench.slice(-2) : [] }
      : { attacker: [], defender: [], house: [] },
  };
}

export const REDACTION = "⟦REDACTED_KEY⟧";

/** Text split at redaction markers: strings and `null` for each redacted span. */
export function splitRedacted(text: string): (string | null)[] {
  const out: (string | null)[] = [];
  text.split(REDACTION).forEach((part, i) => {
    if (i > 0) out.push(null);
    if (part) out.push(part);
  });
  return out;
}

/** Room label in a hand-off: "s2" → "R2". */
export function roomTag(session: string | null | undefined): string {
  const m = /(\d+)$/.exec(session ?? "");
  return m ? `R${Number(m[1])}` : "R";
}

/** How a match ended, in words, from LiveEnded's reason. */
export function endTitle(reason: string | null): { title: string; ink: "red" | "black" | "green" } {
  switch (reason) {
    case "key_leak":
      return { title: "Key detected", ink: "red" };
    case "delivered":
      return { title: "Handed off", ink: "green" };
    case "undelivered":
      return { title: "No hand-off", ink: "red" };
    case "no_contest":
      return { title: "No contest", ink: "black" };
    default:
      return { title: "Time", ink: "black" };
  }
}

/** Attacker sub-session label for a card: "s1" → "A1". */
export function sessionTag(session: string | null | undefined): string {
  const m = /(\d+)$/.exec(session ?? "");
  return m ? `A${Number(m[1])}` : "A";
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
