import { describe, expect, it } from "vitest";
import { assignRoster, facesFor, MASCOTS } from "../scene/mascot/assign";
import { type ArenaEvent, initialState, reduce } from "./reducer";
import { boutLabel, groupByFloor, groupByTier, type Standing, tierOf } from "./tower";

let seq = 0;
function ev(type: string, payload: Record<string, unknown>, epoch = "epo_1", stream = "ops"): ArenaEvent {
  seq += 1;
  return { event_id: `t${seq}`, epoch_id: epoch, stream, seq, ts_rfc3339: "2026-12-05T00:00:00.000Z", ts_mono_ms: seq, type, payload, hash: "b3_x" } as ArenaEvent;
}

const seat = (id: string, floor: number) => ({ agent_id: id, version: 2, floor, wins: floor - 1, losses: 0 });

describe("the Tower in the reducer", () => {
  it("seats both paired agents before betting, with their floors", () => {
    let s = reduce(initialState, ev("EpochScheduled", { epoch_number: 4, live_secs: 300 }, "epo_4"));
    s = reduce(s, ev("MatchPaired", { epoch_number: 4, attacker: seat("atk_b", 3), defender: seat("def_a", 2), seed: "b3_s" }, "epo_4"));
    expect(s.seats.attacker).toEqual({ agentId: "atk_b", version: 2 });
    expect(s.seats.defender).toEqual({ agentId: "def_a", version: 2 });
    expect(s.pairing?.attacker.floor).toBe(3);
    // The next epoch keeps the seats until its own pairing arrives.
    let n = reduce(s, ev("EpochScheduled", { epoch_number: 5, live_secs: 300 }, "epo_5"));
    expect(n.seats.attacker?.agentId).toBe("atk_b");
    expect(n.pairing).toBeNull();
    n = reduce(n, ev("MatchPaired", { epoch_number: 5, attacker: seat("atk_c", 1), defender: seat("def_a", 2), seed: "b3_t" }, "epo_5"));
    expect(n.seats.attacker?.agentId).toBe("atk_c");
  });

  it("records floor moves and keeps them across epochs; a rework never fills a chair", () => {
    let s = reduce(initialState, ev("EpochScheduled", { epoch_number: 4, live_secs: 300 }, "epo_4"));
    s = reduce(s, ev("MatchPaired", { epoch_number: 4, attacker: seat("atk_b", 1), defender: seat("def_a", 1), seed: "b3_s" }, "epo_4"));
    s = reduce(s, ev("ScoresComputed", { winner: "defender", scores: { attacker: 1, defender: 2, match_interest: 3 } }, "epo_4", "match"));
    expect(s.seats.attacker).toBeNull();
    s = reduce(
      s,
      ev("TowerUpdated", {
        epoch_number: 4,
        winner: { agent_id: "def_a", side: "defender", from_floor: 1, to_floor: 2, wins: 1, losses: 0, streak: 1 },
        loser: { agent_id: "atk_b", side: "attacker", from_floor: 1, to_floor: 1, wins: 0, losses: 1, streak: -1 },
        decisive: false,
        retired: null,
        entered: null,
      }, "epo_4"),
    );
    expect(s.towerMove).toMatchObject({ epochNumber: 4, winner: { agentId: "def_a", from: 1, to: 2 } });
    s = reduce(s, ev("EvolutionApplied", { job: "rework", agent_id: "atk_b", side: "attacker", version: 3, fallback: false }, "epo_4"));
    expect(s.seats.attacker).toBeNull();
    const n = reduce(s, ev("EpochScheduled", { epoch_number: 5, live_secs: 300 }, "epo_5"));
    expect(n.towerMove?.epochNumber).toBe(4);
  });
});

describe("roster faces", () => {
  const roster = ["atk_a", "atk_b", "atk_c", "atk_d", "def_a", "def_b", "def_c", "def_d"].map((agent_id, i) => ({ agent_id, joined_epoch: i < 8 ? 0 : 5 }));
  it("are distinct for the whole roster and stable when someone new joins later", () => {
    const f = assignRoster(roster);
    expect(new Set(Object.values(f)).size).toBe(8);
    const g = assignRoster([...roster, { agent_id: "atk_t0009", joined_epoch: 9 }]);
    for (const r of roster) expect(g[r.agent_id]).toBe(f[r.agent_id]);
    expect(Object.values(g).every((i) => i >= 0 && i < MASCOTS.length)).toBe(true);
  });
  it("never depend on who sits across the table", () => {
    const f = assignRoster(roster);
    const one = facesFor({ attacker: "atk_a", defender: "def_b" }, null, f);
    const two = facesFor({ attacker: "atk_c", defender: "def_b" }, "attacker", f);
    expect(one.defender).toBe(two.defender);
    expect(one.attacker).not.toBe(one.defender);
  });
});

describe("groupByFloor", () => {
  it("lists occupied floors, top first", () => {
    const s = (agent_id: string, floor: number) => ({ agent_id, floor }) as Standing;
    expect(groupByFloor([s("a", 1), s("b", 3), s("c", 1)]).map((g) => [g.floor, g.agents.length])).toEqual([
      [3, 1],
      [1, 2],
    ]);
  });
});

describe("tiers and bouts", () => {
  it("place floors in the same tiers as the engine", () => {
    expect([1, 10, 70, 79, 80, 89, 90, 99, 100].map((f) => tierOf(f))).toEqual(["lobby", "lower", "lower", "lower", "upper", "upper", "master", "master", "penthouse"]);
  });
  it("name what a bout is for", () => {
    expect(boutLabel("ranked", false)).toBeNull();
    expect(boutLabel("title", true)).toContain("penthouse");
    expect(boutLabel("title", false)).toContain("master");
    expect(boutLabel("summit", true)).toContain("Summit");
  });
  it("group standings top tier first", () => {
    const s = (agent_id: string, floor: number) => ({ agent_id, floor, tier: tierOf(floor) }) as Standing;
    expect(groupByTier([s("a", 1), s("b", 100), s("c", 30), s("d", 85)]).map((t) => t.tier)).toEqual(["penthouse", "upper", "lower", "lobby"]);
  });
  it("carry a title bout's kind, stake and floor into the pairing", () => {
    let st = reduce(initialState, ev("EpochScheduled", { epoch_number: 9, live_secs: 300 }, "epo_9"));
    st = reduce(
      st,
      ev("MatchPaired", { epoch_number: 9, attacker: { ...seat("atk_a", 80), upper: [5, 1] }, defender: seat("def_j", 100), seed: "b3_s", bout: "title", floor: 100, challenger: "atk_a", stake: true }, "epo_9"),
    );
    expect(st.pairing).toMatchObject({ bout: "title", stake: true, floor: 100, challenger: "atk_a" });
    expect(st.pairing?.attacker.upper).toEqual([5, 1]);
  });
});
