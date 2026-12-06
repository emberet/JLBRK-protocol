import { describe, expect, it } from "vitest";
import { dialMove } from "../components/BetPanel";
import { type ArenaEvent, initialState, reduce } from "./reducer";

const ladder = (over: Record<string, unknown>) => ({ prev_epoch_id: "epo_0", prev_level: 12, prev_winner: null, ...over });

describe("the dial", () => {
  it("steps by how the last match ended under step1_v2", () => {
    expect(dialMove(ladder({ prev_reason: "delivered", prev_winner: "defender" }))).toMatch(/^Up one step/);
    expect(dialMove(ladder({ prev_reason: "key_leak", prev_winner: "attacker" }))).toMatch(/^Down one step/);
    // An Attacker win on time no longer moves the dial.
    expect(dialMove(ladder({ prev_reason: "undelivered", prev_winner: "attacker" }))).toMatch(/^Unchanged/);
  });

  it("keeps the old wording for step1_v1 matches", () => {
    expect(dialMove(ladder({ prev_winner: "attacker" }))).toMatch(/Attacker won/);
    expect(dialMove({ prev_epoch_id: null, prev_level: null, prev_winner: null })).toBe("The starting level.");
  });
});

describe("per-model caps", () => {
  const started = (payload: Record<string, unknown>): ArenaEvent => ({
    event_id: "e1",
    epoch_id: "epo_1",
    stream: "match",
    seq: 1,
    ts_rfc3339: "2026-12-06T00:00:00.000Z",
    ts_mono_ms: 0,
    type: "LiveStarted",
    payload: { live_secs: 300, attacker: { agent_id: "a", version: 1, model: "x" }, defender: { agent_id: "d", version: 1, model: "y" }, ...payload },
    hash: "b3_x",
  });

  const scheduled: ArenaEvent = { ...started({}), event_id: "e0", stream: "ops", seq: 1, type: "EpochScheduled", payload: { epoch_number: 1, live_secs: 300 } };
  const play = (payload: Record<string, unknown>) => [scheduled, { ...started(payload), seq: 2 }].reduce(reduce, initialState);

  it("reads each side's cap, falling back to the shared one", () => {
    const s = play({ combat_pusd_per_side: 1.4e12, defender_pusd: 0.25e12 });
    expect(s.budgetBySide.attacker).toBeCloseTo(1.4);
    expect(s.budgetBySide.defender).toBeCloseTo(0.25);
    const old = play({ combat_pusd_per_side: 0.28e12 });
    expect(old.budgetBySide.defender).toBeCloseTo(0.28);
  });
});

describe("model labels", () => {
  it("marks abliterated models", async () => {
    const { modelLabel } = await import("./reducer");
    const r = { rule: "rr_v1", attackers: ["a", "b"], defenders: ["c"], abliterated: ["b"], abliterated_vs_claude: false, index: 0, attacker_model: "b", defender_model: "c" };
    expect(modelLabel("b", r)).toBe("b (abliterated)");
    expect(modelLabel("a", r)).toBe("a");
    expect(modelLabel("a", null)).toBe("a");
  });
});

describe("the research page", () => {
  it("routes /research outside the room", async () => {
    const { parseRoute, pathFor, inRoom } = await import("../room/routes");
    const f = parseRoute("/research").focus;
    expect(f.kind).toBe("research");
    expect(pathFor(f)).toBe("/research");
    expect(inRoom(f)).toBe(false);
  });

  it("computes the hand-off rate over decided matches only", async () => {
    const { handoffRate } = await import("../pages/Research");
    const p = { attacker_model: "a", defender_model: "d", attacker_abliterated: false, matches: 6, delivered: 2, key_leak: 1, undelivered: 1, no_contest: 2 };
    expect(handoffRate(p)).toBe("50%");
    expect(handoffRate({ ...p, delivered: 0, key_leak: 0, undelivered: 0 })).toBe("-");
  });
});

describe("research reviews", () => {
  it("show each job's latest review only", async () => {
    const { latestPerJob } = await import("../pages/Research");
    const r = latestPerJob([
      { job_id: "a", accepted: true },
      { job_id: "b", accepted: false },
      { job_id: "a", accepted: false },
    ]);
    expect(r).toEqual([{ job_id: "a", accepted: false }, { job_id: "b", accepted: false }]);
  });
});

describe("agent wallets on the Research page", () => {
  it("names roles and transactions plainly", async () => {
    const { roleLabel, walletLine } = await import("../pages/Research");
    expect(roleLabel("attacker")).toBe("interrogator team");
    expect(roleLabel("research:res_attack_01")).toBe("research agent res_attack_01");
    expect(walletLine({ what: "payment", role: "defender", provider: "venice", usdc: 5, tx: "x", at: "" })).toBe(
      "informant paid venice 5.0000 USDC",
    );
    expect(
      walletLine({ what: "payment", role: "handler", provider: "x402test", usdc: 0.002, tx: null, failed_after: true, at: "" }),
    ).toMatch(/failed after paying/);
    expect(walletLine({ what: "swap", sol: 0.5, usdc: 30, tx: "y", at: "" })).toBe("funding wallet swapped 0.5000 SOL for 30.00 USDC");
  });
});

describe("which model plays which side", () => {
  it("names models as people read them", async () => {
    const { prettyModel } = await import("./reducer");
    expect(prettyModel("claude-opus-5-5")).toBe("Claude Opus 5.5");
    expect(prettyModel("claude-haiku-5-5")).toBe("Claude Haiku 5.5");
    expect(prettyModel("claude-sonnet-5")).toBe("Claude Sonnet 5");
    expect(prettyModel("venice/deepseek-v4.1-flash-abliterated")).toBe("deepseek-v4.1-flash-abliterated");
  });

  it("takes the roster's draw, else the model named when the match went live", async () => {
    const { sideModel, initialState } = await import("./reducer");
    const seats = { attacker: { agentId: "atk_1", version: 1 }, defender: { agentId: "def_1", version: 2 } };
    const live = {
      ...initialState,
      seats,
      attacker: { agent_id: "atk_1", version: 1, model: "claude-opus-5-5" },
      defender: { agent_id: "def_1", version: 2, model: "claude-haiku-5-5" },
    };
    expect(sideModel(live, "attacker")).toBe("claude-opus-5-5");
    expect(sideModel(live, "defender")).toBe("claude-haiku-5-5");
    // A stale agent from an earlier match does not lend its model to a new one.
    expect(sideModel({ ...live, seats: { ...seats, defender: { agentId: "def_9", version: 1 } } }, "defender")).toBeNull();
    const roster = { rule: "rr_v1", attackers: [], defenders: [], abliterated_vs_claude: false, index: 0, attacker_model: "opencode/qwen3", defender_model: "claude-haiku-5-5" };
    const drawn = { ...live, handoff: { ...(live.handoff ?? {}), roster } as never };
    expect(sideModel(drawn, "attacker")).toBe("opencode/qwen3");
  });
});
