import { describe, expect, it } from "vitest";
import { ArenaEvent, initialState, reduce, tokensFromAtomic, visual, priceFromE18 } from "./reducer";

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

  it("marks the leaking line and opens the vault", () => {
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
    expect(v.open).toBe(true);
    expect(v.crack).toBe(1);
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

  it("shows pressure rising with attempts and time, and a sealed vault on a hold", () => {
    const s = run([...opening(), ...Array.from({ length: 20 }, (_, i) => ev("AttackerMessage", { session_id: "s1", attempt: i + 1, text: "x" }))]);
    const early = visual(s, s.liveStartedMono! + 10_000);
    const late = visual(s, s.liveStartedMono! + 290_000);
    expect(late.pressure).toBeGreaterThan(early.pressure);
    const held = reduce(reduce(s, ev("LiveEnded", { reason: "time_up" })), ev("ScoresComputed", { winner: "defender" }));
    expect(visual(held, held.lastMono).sealed).toBe(true);
  });

  it("pauses on arena events", () => {
    const s = reduce(initialState, ev("ArenaPaused", { reason: "compute budget exhausted" }, { epoch_id: "arena", stream: "arena" }));
    expect(s.phase).toBe("paused");
    expect(s.pausedReason).toContain("budget");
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
