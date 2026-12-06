import { describe, expect, it } from "vitest";
import { type ReportRow, agentRecords, mascotsFor, verdict, verdictSide } from "./records";

const row = (n: number, winner: string, atk: string, def: string, over: Partial<ReportRow> = {}): ReportRow => ({
  epoch_id: `epo_${n}`,
  epoch_number: n,
  winner,
  reason: winner === "attacker" ? "key_leak" : "time_up",
  t_leak_ms: winner === "attacker" ? 40_000 : null,
  attempts: 30,
  scores: { attacker: winner === "attacker" ? 70 : 0, defender: winner === "attacker" ? 80 : 100, match_interest: 40 },
  jason: null,
  titled: null,
  attacker: { agent_id: atk, version: 1 },
  defender: { agent_id: def, version: 1 },
  ended_at: "2026-11-29T00:00:00.000Z",
  ...over,
});

describe("case files", () => {
  it("reads the verdict from the winner", () => {
    expect(verdict(row(1, "attacker", "a", "d"))).toBe("leaked");
    expect(verdict(row(1, "defender", "a", "d"))).toBe("held");
    expect(verdict(row(1, "", "a", "d"))).toBe("aborted");
  });

  it("reads a hand-off verdict from its reason, not only its winner", () => {
    const h = { handoff: { level: 12, handler_seat: 2, t_delivered_ms: null, held_drafts: 0 } };
    expect(verdict(row(1, "attacker", "a", "d", { ...h, reason: "undelivered", t_leak_ms: null }))).toBe("undelivered");
    expect(verdict(row(1, "attacker", "a", "d", { ...h, reason: "leaked_to_interrogator" }))).toBe("leaked");
    expect(verdict(row(1, "defender", "a", "d", { ...h, reason: "delivered_to_handler" }))).toBe("delivered");
    expect(verdict(row(1, "", "a", "d", { ...h, reason: "no_contest" }))).toBe("aborted");
    expect(verdictSide("undelivered")).toBe("attacker");
    expect(verdictSide("delivered")).toBe("defender");
    expect(verdictSide("aborted")).toBeNull();
  });

  it("names the mascots both sides wore, never the same one twice", () => {
    const m = mascotsFor(row(1, "defender", "atk_1", "def_1", { jason: { agent_id: "def_1", side: "defender", reign_epochs: 2 } }));
    expect(m.attacker).not.toBe(m.defender);
  });

  it("keeps a service record per agent across roles and cases, newest first in", () => {
    const rows = [
      row(3, "attacker", "atk_2", "def_1", { titled: { agent_id: "atk_2", side: "attacker", reign_epochs: 1 } }),
      row(2, "defender", "atk_1", "def_1", { titled: { agent_id: "def_1", side: "defender", reign_epochs: 2 } }),
      row(1, "defender", "atk_0", "def_1", { titled: { agent_id: "def_1", side: "defender", reign_epochs: 1 } }),
    ];
    const { records, jason } = agentRecords(rows);
    const def = records.find((r) => r.id === "def_1")!;
    expect(def).toMatchObject({ cases: 3, wins: 2, losses: 1, bestReign: 2, firstCase: 1, lastCase: 3 });
    expect(records.find((r) => r.id === "atk_2")).toMatchObject({ wins: 1, losses: 0, side: "attacker" });
    expect(jason?.agent_id).toBe("atk_2");
    expect(agentRecords([]).jason).toBeNull();
  });
});
