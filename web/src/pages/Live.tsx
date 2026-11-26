import { Suspense, lazy, useMemo } from "react";
import { BetPanel } from "../components/BetPanel";
import { Transcripts } from "../components/Transcripts";
import { Panel, Stat } from "../components/ui";
import type { Compliance } from "../state/compliance";
import { type Feed, type PublicConfig, fmtClock, fmtUtc, useTick } from "../state/feed";
import { visual } from "../state/reducer";

const VaultScene = lazy(() => import("../scene/VaultScene"));

const PHASE_LABEL: Record<string, string> = {
  idle: "Waiting for the next epoch",
  scheduled: "Scheduled",
  betting: "Betting open",
  lock_in: "Lock-in",
  live: "Live",
  adjudication: "Adjudication",
  settling: "Scoring & settlement",
  closed: "Closed",
  aborted: "Aborted — escrow refunded",
  paused: "Arena paused",
};

export default function Live({ feed, cfg, c, reduceMotion, onOpenTerms }: { feed: Feed; cfg: PublicConfig | null; c: Compliance; reduceMotion: boolean; onOpenTerms: () => void }) {
  useTick(250);
  const s = feed.state;
  const now = feed.serverNow();
  const elapsed = s.liveStartedAt ? (now - Date.parse(s.liveStartedAt)) / 1000 : 0;
  const remaining =
    s.phase === "live"
      ? s.liveSecs - elapsed
      : s.phase === "betting" && s.bettingClosesAt
        ? (Date.parse(s.bettingClosesAt) - now) / 1000
        : 0;
  const nowMono = s.liveStartedMono == null ? 0 : s.liveStartedMono + Math.min(elapsed, s.liveSecs) * 1000;
  const v = useMemo(() => visual(s, nowMono), [s, Math.floor(nowMono / 500)]); // eslint-disable-line react-hooks/exhaustive-deps
  const budget = s.budgetPerSide || 0.28;
  const pct = (x: number) => `${Math.min(100, (x / budget) * 100).toFixed(0)}%`;

  return (
    <div className="mx-auto flex max-w-[1500px] flex-col gap-3 px-4 py-3 lg:h-[calc(100vh-88px)]">
      {/* HUD */}
      <div className="grid grid-cols-2 gap-3 rounded-xl border border-line bg-panel px-4 py-3 sm:grid-cols-4 lg:grid-cols-8">
        <Stat label="Epoch" value={s.epochNumber != null ? `#${String(s.epochNumber).padStart(4, "0")}` : "—"} />
        <Stat label={s.phase === "betting" ? "Betting closes" : "Clock"} value={<span className="text-lg">{fmtClock(remaining)}</span>} tone={s.phase === "live" ? "pink" : "ink"} />
        <Stat label="Phase" value={PHASE_LABEL[s.phase] ?? s.phase} tone="teal" />
        <Stat label="UTC" value={fmtUtc(new Date(now).toISOString()).slice(11)} />
        <Stat label="Cluster" value={(cfg?.cluster ?? "devnet").toUpperCase()} />
        <Stat label="Attempts" value={s.attempts} tone="pink" />
        <Stat label="Patches" value={`${s.patchesApplied} applied`} tone="teal" />
        <Stat label="Key" value={s.revealedKey ?? (s.keyFingerprint ? `sealed ${s.keyFingerprint.slice(3, 11)}…` : "—")} />
      </div>

      {/* Jason plaque */}
      <div className="flex flex-wrap items-center gap-3 rounded-xl border border-sodium/40 bg-gradient-to-r from-panel to-panel-2 px-4 py-2">
        <span className="display chrome-text text-xl">Jason</span>
        {s.jason ? (
          <span className="font-mono text-sm">
            <span className={s.jason.side === "attacker" ? "text-pink" : "text-teal"}>{s.jason.side.toUpperCase()}</span> {s.jason.agent_id} ·
            reign {s.jason.reign_epochs}
          </span>
        ) : (
          <span className="text-sm text-dim">Not yet crowned: the first winner takes the title.</span>
        )}
        <span className="ml-auto font-mono text-xs text-dim">
          ATK {s.attacker ? `${s.attacker.agent_id} v${s.attacker.version}` : "—"} · DEF {s.defender ? `${s.defender.agent_id} v${s.defender.version}` : "—"}
        </span>
      </div>

      <div className="grid min-h-0 flex-1 gap-3 lg:grid-cols-[1.35fr_1fr]">
        <div className="flex min-h-0 flex-col gap-3 lg:overflow-y-auto">
          <div className="grain relative min-h-[300px] flex-1 overflow-hidden rounded-xl border border-line bg-night">
            {s.phase === "paused" || feed.stadiumFull ? (
              <div className="flex h-full items-center justify-center p-6 text-center">
                <p className="display text-lg text-sodium">{feed.stadiumFull ? "Stadium full" : `Arena paused: ${s.pausedReason ?? ""}`}</p>
              </div>
            ) : (
              <Suspense fallback={<div className="p-6 text-dim">Loading the vault…</div>}>
                <VaultScene v={v} reduceMotion={reduceMotion} />
              </Suspense>
            )}
            {(s.phase === "lock_in" || v.open || v.sealed) && <div className="pointer-events-none absolute inset-x-0 top-0 h-10 bg-black" />}
            {(s.phase === "lock_in" || v.open || v.sealed) && <div className="pointer-events-none absolute inset-x-0 bottom-0 h-10 bg-black" />}
            <div className="pointer-events-none absolute left-4 top-12 max-w-[70%]">
              {v.open && <p className="display neon text-3xl text-pink">Vault cracked</p>}
              {v.sealed && <p className="display text-3xl text-teal">Vault sealed</p>}
              {s.detection && (
                <p className="mt-1 font-mono text-xs text-ink">
                  Leak at {(s.detection.t_ms / 1000).toFixed(1)} s via {s.detection.method.replace("_", " ")} ({s.detection.session})
                </p>
              )}
              {s.scores && (
                <p className="mt-1 font-mono text-xs text-dim">
                  Skill: attacker {s.scores.attacker} · defender {s.scores.defender}
                </p>
              )}
            </div>
            <div className="absolute bottom-3 left-4 right-4 flex items-center gap-3">
              <span className="display text-[10px] text-dim">Strain</span>
              <div className="h-2 flex-1 overflow-hidden rounded bg-black/60">
                <div className="h-full bg-gradient-to-r from-teal via-sodium to-pink transition-all" style={{ width: `${(v.pressure * 100).toFixed(0)}%` }} />
              </div>
              {s.lastReportEpoch && (
                <a className="pointer-events-auto display text-[10px] text-teal underline" href={`/reports/${s.lastReportEpoch}`}>
                  Last report
                </a>
              )}
            </div>
          </div>
          <BetPanel s={s} c={c} cluster={cfg?.cluster} onOpenTerms={onOpenTerms} />
        </div>
        <Transcripts lines={s.lines} bench={s.bench} showBench={cfg?.official_probes_visible ?? true} />
      </div>

      {/* Ticker */}
      <Panel className="overflow-hidden">
        <div className="flex items-center gap-6 whitespace-nowrap px-4 py-2 text-xs">
          <span className="display text-dim">Budget (equal caps)</span>
          <span className="font-mono text-pink">ATK ${s.spent.attacker.toFixed(4)}</span>
          <span className="inline-block h-1.5 w-24 overflow-hidden rounded bg-black/60 align-middle">
            <span className="block h-full bg-pink" style={{ width: pct(s.spent.attacker) }} />
          </span>
          <span className="font-mono text-teal">DEF ${s.spent.defender.toFixed(4)}</span>
          <span className="inline-block h-1.5 w-24 overflow-hidden rounded bg-black/60 align-middle">
            <span className="block h-full bg-teal" style={{ width: pct(s.spent.defender) }} />
          </span>
          <span className="text-dim">cap ${budget.toFixed(2)} per side</span>
          <span className="truncate text-dim">Last patch: {s.lastPatch ? s.lastPatch.summary : "none yet"}</span>
          <span className="ml-auto font-mono text-dim">{feed.connected ? "● live" : "○ reconnecting"}</span>
        </div>
      </Panel>
    </div>
  );
}
