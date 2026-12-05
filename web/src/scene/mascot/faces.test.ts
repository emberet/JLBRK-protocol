import { describe, expect, it } from "vitest";
import { type Appearance, assignFaces } from "./faces";

/** The one-vs-one loop: the winner stays, the loser is replaced by a new challenger. */
function season(n: number): Appearance[] {
  const out: Appearance[] = [];
  let champ = "def_seed";
  let other = "atk_chal_0001";
  for (let e = 1; e <= n; e++) {
    const atkSide = other.startsWith("atk");
    out.push({ epoch: e, attacker: atkSide ? other : champ, defender: atkSide ? champ : other, jason: e > 1 ? champ : null });
    // Every fourth match the challenger wins and becomes the champion.
    if (e % 4 === 0) champ = other;
    const side = champ.startsWith("atk") ? "def" : "atk";
    other = `${side}_chal_${String(e + 1).padStart(4, "0")}`;
  }
  return out;
}

const agentsIn = (ms: Appearance[]) => [...new Set(ms.flatMap((m) => [m.attacker, m.defender]))];

describe("faces", () => {
  it("are all different until every character is used", () => {
    const ms = season(120);
    const agents = agentsIn(ms);
    const pool = agents.length;
    const f = assignFaces(ms, pool);
    expect(new Set(agents.map((a) => f.get(a))).size).toBe(agents.length);
  });

  it("then reuse the face of the agent retired longest ago, never one at the table", () => {
    const ms = season(60);
    const pool = 12;
    const f = assignFaces(ms, pool);
    // The two agents of every match never share a face, nor share with the title holder.
    for (const m of ms) {
      expect(f.get(m.attacker)).not.toBe(f.get(m.defender));
      if (m.jason && m.jason !== m.attacker && m.jason !== m.defender) {
        expect(f.get(m.jason)).not.toBe(f.get(m.attacker));
        expect(f.get(m.jason)).not.toBe(f.get(m.defender));
      }
    }
    // The first agent to get a reused face takes the oldest retired agent's.
    const agents = agentsIn(ms);
    const firstReuse = agents[pool];
    const owner = agents.slice(0, pool).find((a) => f.get(a) === f.get(firstReuse))!;
    const lastSeen = (a: string) => Math.max(...ms.filter((m) => m.attacker === a || m.defender === a).map((m) => m.epoch));
    const firstReuseEpoch = ms.find((m) => m.attacker === firstReuse || m.defender === firstReuse)!.epoch;
    const retiredBefore = agents.slice(0, pool).filter((a) => lastSeen(a) < firstReuseEpoch);
    expect(lastSeen(owner)).toBe(Math.min(...retiredBefore.map(lastSeen)));
  });

  it("never change once given, as the history grows", () => {
    const short = assignFaces(season(40), 15);
    const long = assignFaces(season(90), 15);
    for (const [a, face] of short) expect(long.get(a)).toBe(face);
  });

  it("start from each agent's own preferred face when it is free", () => {
    const f = assignFaces([{ epoch: 1, attacker: "atk_x", defender: "def_y" }], 247);
    expect(f.get("atk_x")).not.toBe(f.get("def_y"));
    expect(f.get("atk_x")).toBeGreaterThanOrEqual(0);
  });
});
