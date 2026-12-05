// Every route is a place in the room: most are a focus on one object.
// Pure, so routing, deep links and redirects are unit-tested.

import { clampSlide } from "../state/slides";

export type Focus =
  | { kind: "landing" }
  | { kind: "live" }
  | { kind: "wager" }
  | { kind: "transcript" }
  | { kind: "ledger" }
  | { kind: "history" }
  | { kind: "tower" }
  | { kind: "agent"; id: string }
  | { kind: "rules"; slide: number }
  | { kind: "terms" }
  | { kind: "systems" }
  | { kind: "stadium-full" };

export interface Parsed {
  focus: Focus;
  /** Set when the path is an old alias: replace the URL with this. */
  redirect?: string;
}

const AGENT_ID = /^[A-Za-z0-9_@.-]{1,64}$/;

export function parseRoute(path: string): Parsed {
  const p = path.replace(/\/+$/, "") || "/";
  switch (p) {
    case "/":
      return { focus: { kind: "landing" } };
    case "/live":
      return { focus: { kind: "live" } };
    case "/live/wager":
      return { focus: { kind: "wager" } };
    case "/live/transcript":
      return { focus: { kind: "transcript" } };
    case "/live/ledger":
      return { focus: { kind: "ledger" } };
    case "/history":
      return { focus: { kind: "history" } };
    case "/tower":
      return { focus: { kind: "tower" } };
    case "/leaderboard":
      return { focus: { kind: "tower" }, redirect: "/tower" };
    case "/rules":
      return { focus: { kind: "rules", slide: 1 } };
    case "/legal/terms":
      return { focus: { kind: "terms" } };
    case "/systems":
      return { focus: { kind: "systems" } };
    case "/stadium-full":
      return { focus: { kind: "stadium-full" } };
  }
  const rules = /^\/rules\/(\d+)$/.exec(p);
  if (rules) return { focus: { kind: "rules", slide: clampSlide(Number(rules[1])) } };
  const agent = /^\/tower\/agent\/([^/]+)$/.exec(p);
  if (agent) {
    const id = decodeURIComponent(agent[1]);
    if (AGENT_ID.test(id)) return { focus: { kind: "agent", id } };
  }
  return { focus: { kind: "landing" } };
}

export function pathFor(f: Focus): string {
  switch (f.kind) {
    case "landing":
      return "/";
    case "live":
      return "/live";
    case "wager":
      return "/live/wager";
    case "transcript":
      return "/live/transcript";
    case "ledger":
      return "/live/ledger";
    case "history":
      return "/history";
    case "tower":
      return "/tower";
    case "agent":
      return `/tower/agent/${encodeURIComponent(f.id)}`;
    case "rules":
      return f.slide <= 1 ? "/rules" : `/rules/${f.slide}`;
    case "terms":
      return "/legal/terms";
    case "systems":
      return "/systems";
    case "stadium-full":
      return "/stadium-full";
  }
}

/** Routes shown in the room (the canvas stays mounted across them). */
export function inRoom(f: Focus): boolean {
  return f.kind !== "systems" && f.kind !== "stadium-full";
}

/** Routes that sit on the live table (the HUD stays up). */
export function atTable(f: Focus): boolean {
  return f.kind === "landing" || f.kind === "live" || f.kind === "wager" || f.kind === "transcript" || f.kind === "ledger";
}
