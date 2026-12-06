import { useEffect, useReducer, useRef, useState } from "react";
import { ArenaEvent, ArenaState, ReportSeed, initialState, reduce, seedSeats } from "./reducer";

export interface PublicConfig {
  cluster: string;
  rehearsal_banner: boolean;
  betting_enabled: boolean;
  tos_version: string;
  age_gate_min_years: number;
  min_buy_in_usd: number;
  official_probes_visible: boolean;
  /** The ticker is never sent (the site shows a redaction bar). */
  token: { mint: string; buy_url: string };
  /** The public source repository, if set. */
  source_url?: string;
  /** The project's X account, if set. */
  x_url?: string;
  /** Demo mode: scripted replies stand in for every model. */
  demo?: boolean;
  epoch: { live_secs: number; betting_window_secs: number; stride_secs: number };
  max_sessions: number;
}

type Action =
  | { kind: "reset"; events: ArenaEvent[]; seed: ReportSeed | null }
  | { kind: "event"; event: ArenaEvent }
  | { kind: "seed"; seed: ReportSeed };

function feedReducer(s: ArenaState, a: Action): ArenaState {
  // The latest report seats the table first; the feed's own events win.
  if (a.kind === "reset") return { ...a.events.reduce(reduce, seedSeats(initialState, a.seed)), synced: true };
  if (a.kind === "seed") return seedSeats(s, a.seed);
  return reduce(s, a.event);
}

export interface Feed {
  state: ArenaState;
  connected: boolean;
  stadiumFull: boolean;
  /** Server UTC now, in ms (Date.now() corrected by the measured offset). */
  serverNow: () => number;
}

export function usePublicConfig(): PublicConfig | null {
  const [cfg, setCfg] = useState<PublicConfig | null>(null);
  useEffect(() => {
    fetch("/api/config/public")
      .then((r) => (r.ok ? r.json() : null))
      .then(setCfg)
      .catch(() => setCfg(null));
  }, []);
  return cfg;
}

export function useArenaFeed(): Feed {
  const [state, dispatch] = useReducer(feedReducer, initialState);
  const [connected, setConnected] = useState(false);
  const [stadiumFull, setStadiumFull] = useState(false);
  const offset = useRef(0);
  const seed = useRef<ReportSeed | null>(null);

  // Who is at the table between matches, before the feed says (newest report first).
  useEffect(() => {
    fetch("/api/reports")
      .then((r) => (r.ok ? r.json() : []))
      .then((rows: ReportSeed[]) => {
        if (rows?.[0]) {
          seed.current = rows[0];
          dispatch({ kind: "seed", seed: rows[0] });
        }
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    let socket: WebSocket | null = null;
    let stopped = false;
    let retry = 1000;
    let timer: number | undefined;

    const syncClock = (serverUtc?: string) => {
      if (!serverUtc) return;
      const t = Date.parse(serverUtc);
      if (!Number.isNaN(t)) offset.current = t - Date.now();
    };

    const connect = () => {
      const proto = location.protocol === "https:" ? "wss" : "ws";
      socket = new WebSocket(`${proto}://${location.host}/ws`);
      socket.onopen = () => {
        setConnected(true);
        retry = 1000;
      };
      socket.onmessage = (m) => {
        let msg: any;
        try {
          msg = JSON.parse(m.data);
        } catch {
          return;
        }
        switch (msg.type) {
          case "snapshot":
            syncClock(msg.server_utc);
            dispatch({ kind: "reset", events: msg.events ?? [], seed: seed.current });
            break;
          case "event":
            dispatch({ kind: "event", event: msg.event });
            break;
          case "clock":
            syncClock(msg.server_utc);
            break;
          case "resync":
            socket?.close();
            break;
          case "stadium_full":
            setStadiumFull(true);
            stopped = true;
            break;
        }
      };
      socket.onclose = () => {
        setConnected(false);
        if (!stopped) {
          timer = window.setTimeout(connect, retry);
          retry = Math.min(retry * 2, 15000);
        }
      };
    };
    connect();
    return () => {
      stopped = true;
      if (timer) window.clearTimeout(timer);
      socket?.close();
    };
  }, []);

  return { state, connected, stadiumFull, serverNow: () => Date.now() + offset.current };
}

/** Ticks a value every `ms` so countdowns re-render. */
export function useTick(ms: number): number {
  const [n, setN] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => setN((x) => x + 1), ms);
    return () => window.clearInterval(id);
  }, [ms]);
  return n;
}

export function fmtClock(totalSecs: number): string {
  const s = Math.max(0, Math.floor(totalSecs));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function fmtUtc(iso: string | null | undefined): string {
  if (!iso) return "—";
  return iso.replace("T", " ").replace(/\.\d+Z$/, " UTC").replace(/Z$/, " UTC");
}
