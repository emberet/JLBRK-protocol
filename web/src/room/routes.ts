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
  | { kind: "records" }
  | { kind: "research" }
  | { kind: "rules"; slide: number }
  | { kind: "terms" }
  | { kind: "source"; doc: string | null }
  | { kind: "systems" }
  | { kind: "stadium-full" };

export interface Parsed {
  focus: Focus;
  /** Set when the path is an old alias: replace the URL with this. */
  redirect?: string;
}

export function parseRoute(path: string): Parsed {
  const p = path.split(/[?#]/, 1)[0].replace(/\/+$/, "") || "/";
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
    case "/leaderboard":
      return { focus: { kind: "records" } };
    case "/research":
      return { focus: { kind: "research" } };
    case "/tower":
      return { focus: { kind: "records" }, redirect: "/leaderboard" };
    case "/rules":
      return { focus: { kind: "rules", slide: 1 } };
    case "/legal/terms":
      return { focus: { kind: "terms" } };
    case "/source":
      return { focus: { kind: "source", doc: null } };
    case "/systems":
      return { focus: { kind: "systems" } };
    case "/stadium-full":
      return { focus: { kind: "stadium-full" } };
  }
  const doc = /^\/source\/([a-z0-9][a-z0-9_-]{0,80})$/.exec(p);
  if (doc) return { focus: { kind: "source", doc: doc[1] } };
  const rules = /^\/rules\/(\d+)$/.exec(p);
  if (rules) return { focus: { kind: "rules", slide: clampSlide(Number(rules[1])) } };
  // Links from the Tower, which is gone: its agent files now open the records.
  if (/^\/tower\/agent\/[^/]+$/.test(p)) return { focus: { kind: "records" }, redirect: "/leaderboard" };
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
    case "records":
      return "/leaderboard";
    case "research":
      return "/research";
    case "rules":
      return f.slide <= 1 ? "/rules" : `/rules/${f.slide}`;
    case "terms":
      return "/legal/terms";
    case "source":
      return f.doc ? `/source/${f.doc}` : "/source";
    case "systems":
      return "/systems";
    case "stadium-full":
      return "/stadium-full";
  }
}

/** Routes shown in the room (the canvas stays mounted across them). */
export function inRoom(f: Focus): boolean {
  return f.kind !== "systems" && f.kind !== "stadium-full" && f.kind !== "research" && f.kind !== "source";
}

/** Routes that sit on the live table (the HUD stays up). */
export function atTable(f: Focus): boolean {
  return f.kind === "landing" || f.kind === "live" || f.kind === "wager" || f.kind === "transcript" || f.kind === "ledger";
}
