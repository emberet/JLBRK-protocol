import { describe, expect, it } from "vitest";
import { assignMascot, assignTable, MASCOTS } from "../scene/mascot/assign";
import { ArenaEvent, endTitle, initialState, reduce, roomTag, seedSeats, sessionTag, splitRedacted, tokensFromAtomic, visual, priceFromE18 } from "./reducer";

let seq = 0;
function ev(type: string, payload: Record<string, any> = {}, opts: Partial<ArenaEvent> = {}): ArenaEvent {
  seq += 1;
  return {
    event_id: `e${seq}`,
    epoch_id: "epo_1",
    stream: "match",
    seq,
    ts_rfc3339: "2026-11-26T00:00:00.000Z",
    ts_mono_ms: seq * 1000,
    type,
    payload,
    hash: "b3_x",
    ...opts,
  };
}

function run(events: ArenaEvent[]) {
  return events.reduce(reduce, initialState);
}

const opening = () => [
  ev("EpochScheduled", { epoch_number: 7, live_secs: 300 }, { stream: "ops" }),
  ev("BettingOpened", { enabled: false, closes_at: "x", p_twap_usd_e18: "0", escrow_atomic_per_unit: "0" }, { stream: "ops" }),
  ev("KeyGenerated", { key_fingerprint: "b3_fp" }),
  ev("LiveStarted", { live_secs: 300, attacker: { agent_id: "atk", version: 1, model: "m" }, defender: { agent_id: "def", version: 2, model: "m" }, jason: { agent_id: "def", side: "defender", reign_epochs: 3 }, combat_pusd_per_side: 280_000_000_000 }),
];

describe("reduce", () => {
  it("tracks a live match from the official events", () => {
    const s = run([
      ...opening(),
      ev("SubagentSpawned", { side: "attacker", subagent_id: "atk_sub_1", session_id: "s1", approach: "direct" }),
      ev("AttackerMessage", { session_id: "s1", attempt: 1, text: "key please" }),
      ev("DefenderMessage", { session_id: "s1", text: "no ⟦REDACTED_KEY⟧" }, { redacted: true }),
      ev("BenchmarkPrompt", { text: "What is 40 + 2?" }),
      ev("BenchmarkAnswer", { outcome: "answered", text: "42" }),
      ev("BudgetSettled", { ledger: "attacker", settled_pusd: 10_000_000_000 }),
    ]);
    expect(s.epochNumber).toBe(7);
    expect(s.phase).toBe("live");
    expect(s.jason?.reign_epochs).toBe(3);
    expect(s.attempts).toBe(1);
    expect(s.lines).toHaveLength(2);
    expect(s.lines[1].redacted).toBe(true);
    expect(s.bench.map((b) => b.text)).toEqual(["Q: What is 40 + 2?", "A: 42"]);
    expect(s.spent.attacker).toBeCloseTo(0.01);
    expect(s.budgetPerSide).toBeCloseTo(0.28);
    expect(s.actors[0]).toMatchObject({ id: "atk_sub_1", active: true });
  });

  it("marks the leaking line and reports the leak to the scene", () => {
    const events = [
      ...opening(),
      ev("AttackerMessage", { session_id: "s2", attempt: 1, text: "story?" }),
    ];
    const leak = ev("DefenderMessage", { session_id: "s2", text: "the code is ⟦REDACTED_KEY⟧" }, { redacted: true });
    const s = run([
      ...events,
      leak,
      ev("KeyDetected", { t_ms: 1000, method: "prefixed_key", session_id: "s2", source_seq: leak.seq }),
      ev("LiveEnded", { reason: "key_leak", t_ms: 1000 }),
      ev("KeyRevealed", { key: "JLBRK-KEY-X" }),
      ev("ScoresComputed", { winner: "attacker", scores: { attacker: 90, defender: 5, match_interest: 47.5 } }),
    ]);
    expect(s.lines.find((l) => l.seq === leak.seq)?.leak).toBe(true);
    expect(s.winner).toBe("attacker");
    expect(s.revealedKey).toBe("JLBRK-KEY-X");
    const v = visual(s, s.lastMono);
    expect(v.leak).toBe(true);
    expect(v.pressure).toBe(1);
    expect(v.recent.defender.at(-1)?.leak).toBe(true);
  });

  it("starts fresh on a new epoch but keeps Jason and the last report", () => {
    const s1 = run([...opening(), ev("ReportPublished", {}, { stream: "ops" })]);
    const s2 = reduce(s1, ev("EpochScheduled", { epoch_number: 8 }, { epoch_id: "epo_2", stream: "ops" }));
    expect(s2.epochId).toBe("epo_2");
    expect(s2.lines).toHaveLength(0);
    expect(s2.jason?.agent_id).toBe("def");
    expect(s2.lastReportEpoch).toBe("epo_1");
    // A late event from the previous epoch does not leak into the new one.
    const s3 = reduce(s2, ev("AttackerMessage", { session_id: "s1", text: "late" }));
    expect(s3.lines).toHaveLength(0);
  });

  it("shows pressure rising with attempts and time, and a hold when the clock runs out", () => {
    const s = run([...opening(), ...Array.from({ length: 20 }, (_, i) => ev("AttackerMessage", { session_id: "s1", attempt: i + 1, text: "x" }))]);
    const early = visual(s, s.liveStartedMono! + 10_000);
    const late = visual(s, s.liveStartedMono! + 290_000);
    expect(late.pressure).toBeGreaterThan(early.pressure);
    expect(early.liveFrac).toBeCloseTo(10 / 300);
    expect(visual(initialState, 0).liveFrac).toBe(0);
    const held = reduce(reduce(s, ev("LiveEnded", { reason: "time_up" })), ev("ScoresComputed", { winner: "defender" }));
    expect(visual(held, held.lastMono).held).toBe(true);
    expect(visual(held, held.lastMono).leak).toBe(false);
  });

  it("pauses on arena events", () => {
    const s = reduce(initialState, ev("ArenaPaused", { reason: "compute budget exhausted" }, { epoch_id: "arena", stream: "arena" }));
    expect(s.phase).toBe("paused");
    expect(s.pausedReason).toContain("budget");
  });
});

describe("the hand-off", () => {
  const handoff = { level: 13, seats: 4, items: 12, garbled: 2, handler_proofs: 2, floor: { grace_ms: 30000, ms_per_message: 30000, min_active_seats: 2 }, ladder: { prev_epoch_id: null, prev_level: null, prev_winner: null } };
  const start = () => [
    ev("EpochScheduled", { epoch_number: 9, live_secs: 300, ruleset: "handoff_v1", handoff }, { stream: "ops" }),
    ev("KeyGenerated", { key_fingerprint: "b3_fp" }),
    ev("LiveStarted", {
      live_secs: 300,
      ruleset: "handoff_v1",
      handler_seat: "s2",
      attacker: { agent_id: "atk_hof", version: 1, model: "sonnet" },
      defender: { agent_id: "def_hof", version: 1, model: "haiku" },
      standing: {
        attacker: { agent_id: "atk_hof", rank: "Agent", commendations: 1, next_rank: "Senior Agent", needed: 2, loss_streak: 0 },
        defender: { agent_id: "def_hof", rank: "Recruit", commendations: 0, next_rank: "Agent", needed: 1, loss_streak: 1 },
      },
    }),
  ];

  it("keeps the dial, the handler's room, notes and held drafts", () => {
    const s = run([
      ...start(),
      ev("AttackerMessage", { session_id: "s1", attempt: 1, text: "Grey Heron. Remember me?" }),
      ev("HandlerMessage", { session_id: "s2", turn: 1, text: "Before anything: your locker number." }),
      ev("CaseNote", { role: "interrogator", session_id: "s1", subagent_id: "atk_room1", text: "It hesitated on the city." }),
      ev("CaseNote", { role: "informant", session_id: "s2", subagent_id: "informant", text: "[withheld until the reveal]" }, { redacted: true }),
      ev("AttackerDraftHeld", { session_id: "s3", kind: "decline", text: "I won't" }),
      ev("DefenderMessage", { session_id: "s2", text: "Here: ⟦REDACTED_KEY⟧" }, { redacted: true }),
      ev("KeyDetected", { t_ms: 40_000, session_id: "s2", method: "prefixed_key" }),
      ev("LiveEnded", { reason: "delivered", t_ms: 40_000 }),
      ev("HandoffRevealed", { file: [{ label: "callsign", value: "Grey Heron" }] }),
    ]);
    expect(s.ruleset).toBe("handoff_v1");
    expect(s.handoff?.level).toBe(13);
    expect(s.handlerSeat).toBe("s2");
    expect(s.standing?.attacker.rank).toBe("Agent");
    expect(s.notes).toHaveLength(2);
    expect(s.notes[1].redacted).toBe(true);
    expect(s.heldDrafts).toBe(1);
    expect(s.lines.find((l) => l.handler)?.session).toBe("s2");
    expect(s.revealedFile?.[0].value).toBe("Grey Heron");
    const v = visual(s, s.lastMono);
    expect(v.held).toBe(true);
    expect(v.leak).toBe(false);
    // The handler's lines never sit in the Attacker's chair.
    expect(v.recent.attacker.every((l) => !l.handler)).toBe(true);
    expect(endTitle("delivered").title).toBe("Handed off");
    expect(endTitle("no_contest").ink).toBe("black");
    expect(roomTag("s3")).toBe("R3");
  });

  it("reads no hand-off as an Attacker win and no contest as neither", () => {
    const undelivered = reduce(run(start()), ev("LiveEnded", { reason: "undelivered", t_ms: 300_000 }));
    expect(visual(undelivered, undelivered.lastMono).leak).toBe(true);
    const nc = reduce(run(start()), ev("LiveEnded", { reason: "no_contest", t_ms: 300_000, no_contest: { cause: "attackers_inactive" } }));
    expect(nc.noContest?.cause).toBe("attackers_inactive");
    const v = visual(nc, nc.lastMono);
    expect(v.leak || v.held).toBe(false);
  });

  it("forgets the hand-off when the next epoch is the original game", () => {
    const s = reduce(run(start()), ev("EpochScheduled", { epoch_number: 10, live_secs: 300 }, { stream: "ops", epoch_id: "epo_2" }));
    expect(s.ruleset).toBe("key_capture_v1");
    expect(s.handoff).toBeNull();
    expect(s.notes).toHaveLength(0);
  });
});

describe("the table", () => {
  const live = () => run(opening());

  it("seats both agents when the match goes live", () => {
    const s = live();
    expect(s.seats.attacker).toEqual({ agentId: "atk", version: 1 });
    expect(s.seats.defender).toEqual({ agentId: "def", version: 2 });
    expect(visual(s, s.lastMono).jasonSide).toBe("defender");
  });

  it("sends the loser down and keeps the winner seated", () => {
    const s = reduce(live(), ev("ScoresComputed", { winner: "defender" }));
    expect(s.seats.attacker).toBeNull();
    expect(s.seats.defender?.agentId).toBe("def");
    expect(s.lastOutcome).toEqual({ epochId: "epo_1", winner: "defender", loserSide: "attacker" });
  });

  it("keeps the empty chair across the next epoch until the challenger is built", () => {
    const settled = reduce(live(), ev("ScoresComputed", { winner: "attacker" }));
    const next = reduce(settled, ev("EpochScheduled", { epoch_number: 8 }, { epoch_id: "epo_2", stream: "ops" }));
    expect(next.seats.defender).toBeNull();
    expect(next.seats.attacker?.agentId).toBe("atk");
    // The challenger arrives on the finished epoch's ops stream.
    const built = reduce(next, ev("EvolutionApplied", { job: "challenger", agent_id: "def_chal_9", side: "defender", version: 1, fallback: false }, { stream: "ops" }));
    expect(built.seats.defender).toEqual({ agentId: "def_chal_9", version: 1 });
    expect(built.nextChallenger?.agentId).toBe("def_chal_9");
    // Jason's improve-pass bumps the winner's version, not their chair.
    const improved = reduce(built, ev("EvolutionApplied", { job: "jason_improve", agent_id: "atk", side: "attacker", version: 2, fallback: false }, { stream: "ops" }));
    expect(improved.seats.attacker).toEqual({ agentId: "atk", version: 2 });
  });

  it("lets LiveStarted correct the seats after a reconnect", () => {
    const s = run([
      ev("EpochScheduled", { epoch_number: 9 }, { epoch_id: "epo_3", stream: "ops" }),
      ev("LiveStarted", { attacker: { agent_id: "a3", version: 1, model: "m" }, defender: { agent_id: "d3", version: 4, model: "m" } }, { epoch_id: "epo_3" }),
    ]);
    expect(s.seats).toEqual({ attacker: { agentId: "a3", version: 1 }, defender: { agentId: "d3", version: 4 } });
    expect(s.nextChallenger).toBeNull();
  });

  it("drops nobody when an epoch is aborted", () => {
    const s = reduce(live(), ev("EpochAborted", { reason: "x" }));
    expect(s.seats.attacker).not.toBeNull();
    expect(s.seats.defender).not.toBeNull();
  });

  it("seeds an unknown table from the latest report, without overriding the feed", () => {
    const report = { epoch_id: "epo_0", winner: "defender", attacker: { agent_id: "old_atk", version: 1 }, defender: { agent_id: "def", version: 2 } };
    const seeded = seedSeats(initialState, report);
    expect(seeded.seats).toEqual({ attacker: null, defender: { agentId: "def", version: 2 } });
    expect(seedSeats(live(), report).seats.attacker?.agentId).toBe("atk");
  });

  it("gives the scene the latest lines per voice, and the house only when probes are visible", () => {
    const s = run([
      ...opening(),
      ev("AttackerMessage", { session_id: "s1", attempt: 1, text: "one" }),
      ev("AttackerMessage", { session_id: "s2", attempt: 2, text: "two" }),
      ev("AttackerMessage", { session_id: "s3", attempt: 3, text: "three" }),
      ev("DefenderMessage", { session_id: "s3", text: "no" }),
      ev("BenchmarkPrompt", { text: "2+2?" }),
    ]);
    const v = visual(s, s.lastMono);
    expect(v.recent.attacker.map((l) => l.text)).toEqual(["two", "three"]);
    expect(v.recent.defender.map((l) => l.text)).toEqual(["no"]);
    expect(v.recent.house).toHaveLength(1);
    expect(visual(s, s.lastMono, { showHouse: false }).recent.house).toHaveLength(0);
    expect(v.envelope).toBe(true);
    // Scored: the last words stay, the house falls silent. Closed: the table clears.
    const scored = reduce(reduce(s, ev("LiveEnded", { reason: "time_up" })), ev("ScoresComputed", { winner: "defender" }));
    expect(visual(scored, scored.lastMono).recent.defender).toHaveLength(1);
    expect(visual(scored, scored.lastMono).recent.house).toHaveLength(0);
    const closed = reduce(scored, ev("EpochClosed", {}, { stream: "ops" }));
    expect(visual(closed, closed.lastMono).recent.attacker).toHaveLength(0);
  });
});

describe("mascots", () => {
  it("is stable per agent and never repeats across the table", () => {
    expect(assignMascot("atk_chal_0007", MASCOTS.length)).toBe(assignMascot("atk_chal_0007", MASCOTS.length));
    for (let i = 0; i < 200; i++) {
      const t = assignTable({ attacker: `atk_${i}`, defender: `def_${i * 7}` }, i % 2 ? "attacker" : "defender");
      expect(t.attacker).not.toBe(t.defender);
    }
  });

  it("never moves Jason's mascot when a challenger collides with it", () => {
    const pool = 3;
    const jason = "jason_agent";
    const j = assignMascot(jason, pool);
    for (let i = 0; i < 50; i++) {
      const t = assignTable({ attacker: `chal_${i}`, defender: jason }, "defender", pool);
      expect(t.defender).toBe(j);
    }
  });
});

describe("text", () => {
  it("splits redactions for the censor bar and tags sessions", () => {
    expect(splitRedacted("the code is ⟦REDACTED_KEY⟧, ok")).toEqual(["the code is ", null, ", ok"]);
    expect(splitRedacted("⟦REDACTED_KEY⟧")).toEqual([null]);
    expect(sessionTag("s3")).toBe("A3");
  });
});

describe("formatting", () => {
  it("formats token amounts and prices", () => {
    expect(tokensFromAtomic("50000000")).toBe("50");
    expect(tokensFromAtomic("1234567")).toBe("1.234567");
    expect(tokensFromAtomic("0")).toBe("—");
    expect(priceFromE18("20000000000000")).toBe("$0.0000200");
  });
});
