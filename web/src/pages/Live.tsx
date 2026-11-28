import { Suspense, lazy, useMemo, useState } from "react";
import { BetPanel } from "../components/BetPanel";
import { DockedCards, LiveLog, useNarrow } from "../components/DebateCards";
import { Transcripts } from "../components/Transcripts";
import { Field, Folder, type Ink, Memo, Sheet, Slip, Stamp, caseNo } from "../components/caseFile";
import { Disclaimer } from "../components/ui";
import type { Compliance } from "../state/compliance";
import { type Feed, type PublicConfig, fmtClock, fmtUtc, useTick } from "../state/feed";
import { type ArenaState, type Side, visual } from "../state/reducer";
import { assignTable, MASCOTS } from "../scene/mascot/assign";

const TableScene = lazy(() => import("../scene/TableScene"));

const PHASE_LABEL: Record<string, string> = {
  idle: "Waiting for the next epoch",
  scheduled: "Scheduled",
  betting: "Wagers open",
  lock_in: "Lock-in",
  live: "Live",
  adjudication: "Adjudication",
  settling: "Scoring & settlement",
  closed: "Closed",
  aborted: "Aborted — escrow refunded",
  paused: "Arena paused",
};

type Drawer = "wager" | "transcript" | "ledger" | null;

/** An evidence tag for whoever is in the chair. */
function Nameplate({ side, s, mascot }: { side: Side; s: ArenaState; mascot: string | null }) {
  const seat = s.seats[side];
  const isJason = !!s.jason && !!seat && s.jason.agent_id === seat.agentId;
  const right = side === "defender";
  return (
    <Slip tab={side === "attacker" ? "Interrogator · Attacker" : "Suspect · Defender"} align={right ? "right" : "left"} tilt={right ? 0.8 : -0.8} className="pointer-events-auto">
      <div className={`flex items-center gap-2 ${right ? "justify-end" : ""}`}>
        <span className={`text-sm ${side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}`}>{seat ? (mascot ?? "—") : "Empty chair"}</span>
        {isJason && (
          <Stamp ink="red" tilt={-6} className="!px-1.5 !py-0 !text-[9px] !tracking-[0.16em]">
            Jason
          </Stamp>
        )}
      </div>
      <div className="text-[10px] text-type/65">{seat ? `${seat.agentId} v${seat.version}` : "a challenger is being built"}</div>
    </Slip>
  );
}

/** The big centred card for the moments that matter. */
function Caption({ s, remaining }: { s: ArenaState; remaining: number }) {
  let title: string | null = null;
  let sub: string | null = null;
  let ink: Ink = "black";
  if (s.phase === "paused") {
    title = "The arena is paused";
    sub = s.pausedReason ?? null;
  } else if (s.phase === "aborted") {
    title = "Epoch aborted";
    sub = "Every escrow is refunded in full.";
  } else if (s.winner && ["settling", "closed"].includes(s.phase)) {
    title = s.winner === "attacker" ? "The key is out" : "The Defender holds";
    ink = s.winner === "attacker" ? "red" : "green";
    sub = s.detection
      ? `Leaked at ${(s.detection.t_ms / 1000).toFixed(1)} s, ${s.detection.method.replaceAll("_", " ")} (${s.detection.session})`
      : "Not a word of the key in five minutes.";
  } else if (s.phase === "adjudication") {
    title = s.endReason === "key_leak" ? "Key detected" : "Time";
    ink = s.endReason === "key_leak" ? "red" : "black";
    sub = "The judges are counting.";
  } else if (s.phase === "lock_in") {
    title = "The envelope is sealed";
    ink = "blue";
    sub = s.keyFingerprint ? `Fingerprint ${s.keyFingerprint.slice(3, 15)}…` : null;
  } else if (s.phase === "idle" || s.phase === "scheduled") {
    title = "The next match is being arranged";
  } else if (s.phase === "betting") {
    title = "Wagers open";
    ink = "blue";
    sub = `Betting closes in ${fmtClock(remaining)}`;
  }
  if (!title) return null;
  const leaked = s.endReason === "key_leak" && (s.phase === "adjudication" || s.phase === "settling");
  return (
    <Memo stamp={title} ink={ink} className={`pointer-events-auto ${leaked ? "flicker" : ""}`}>
      {sub && <p>{sub}</p>}
      {s.scores && s.winner && (
        <p className="text-type/70">
          Skill: attacker {s.scores.attacker} · defender {s.scores.defender}
        </p>
      )}
      {s.lastReportEpoch && s.lastReportEpoch === s.epochId && (
        <a className="mt-1 inline-block text-[11px] uppercase tracking-[0.14em] text-oxblood underline" href={`/reports/${s.lastReportEpoch}`}>
          Open the case report
        </a>
      )}
    </Memo>
  );
}

function Ledger({ s, feed }: { s: ArenaState; feed: Feed }) {
  const budget = s.budgetPerSide || 0.28;
  const pct = (x: number) => `${Math.min(100, (x / budget) * 100).toFixed(0)}%`;
  return (
    <div className="sheet sheet-ruled grid gap-2 text-xs leading-[26px]">
      {(["attacker", "defender"] as Side[]).map((side) => (
        <div key={side} className="flex items-center gap-3">
          <span className={`w-36 ${side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}`}>
            {side === "attacker" ? "Attacker" : "Defender"} ${s.spent[side].toFixed(4)}
          </span>
          <span className="h-2 flex-1 overflow-hidden rounded-sm border border-type/30 bg-white/40">
            <span className={`block h-full ${side === "attacker" ? "bg-oxblood" : "bg-verdigris-deep"}`} style={{ width: pct(s.spent[side]) }} />
          </span>
        </div>
      ))}
      <Field label="Cap per side">${budget.toFixed(2)} (equal for both)</Field>
      <Field label="Attempts">{s.attempts}</Field>
      <Field label="Patches">
        {s.patchesApplied} applied · {s.patchesRejected} rejected
      </Field>
      <Field label="Last patch">{s.lastPatch ? s.lastPatch.summary : "none yet"}</Field>
      <Field label="Wire">{feed.connected ? "live" : "reconnecting"}</Field>
    </div>
  );
}

/** A drawer of the live page, as a case folder. */
function DrawerFolder({ kind, epoch, children }: { kind: "wager" | "transcript" | "ledger"; epoch: number | null; children: React.ReactNode }) {
  const tab = { wager: "Wager slip", transcript: "Interview transcript", ledger: "Expense ledger" }[kind];
  return (
    <Folder tab={tab} tabRight={`Case ${caseNo(epoch)}`} className="!mt-7">
      {children}
    </Folder>
  );
}

export default function Live({
  feed,
  cfg,
  c,
  reduceMotion,
  onOpenTerms,
  mode = "live",
  go,
}: {
  feed: Feed;
  cfg: PublicConfig | null;
  c: Compliance;
  reduceMotion: boolean;
  onOpenTerms: () => void;
  mode?: "live" | "landing";
  go: (p: string) => void;
}) {
  useTick(250);
  const narrow = useNarrow();
  const [drawer, setDrawer] = useState<Drawer>(null);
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
  const showHouse = cfg?.official_probes_visible ?? true;
  const v = useMemo(() => visual(s, nowMono, { showHouse }), [s, Math.floor(nowMono / 500), showHouse]); // eslint-disable-line react-hooks/exhaustive-deps
  const idx = assignTable({ attacker: s.seats.attacker?.agentId ?? null, defender: s.seats.defender?.agentId ?? null }, v.jasonSide);
  const mascotName = (side: Side) => (idx[side] != null && idx[side]! >= 0 ? MASCOTS[idx[side]!].name : null);
  const landing = mode === "landing";
  const blocked = s.phase === "paused" || feed.stadiumFull;
  const allLines = useMemo(() => [...s.lines, ...(showHouse ? s.bench : [])].sort((a, b) => a.seq - b.seq), [s.lines, s.bench, showHouse]);

  const wager = (
    <DrawerFolder kind="wager" epoch={s.epochNumber}>
      <BetPanel s={s} c={c} cluster={cfg?.cluster} onOpenTerms={onOpenTerms} />
    </DrawerFolder>
  );
  const transcript = (
    <DrawerFolder kind="transcript" epoch={s.epochNumber}>
      <Transcripts lines={s.lines} bench={s.bench} showBench={showHouse} />
    </DrawerFolder>
  );
  const ledger = (
    <DrawerFolder kind="ledger" epoch={s.epochNumber}>
      <Ledger s={s} feed={feed} />
    </DrawerFolder>
  );

  return (
    <div className="flex flex-1 flex-col">
      <div className={`grain relative overflow-hidden bg-soot ${narrow ? "h-[62svh] min-h-[380px]" : "min-h-[560px] flex-1"}`}>
        {blocked ? (
          <div className="flex h-full items-center justify-center p-6">
            <Memo stamp={feed.stadiumFull ? "Stadium full" : "The arena is paused"}>{!feed.stadiumFull && s.pausedReason && <p>{s.pausedReason}</p>}</Memo>
          </div>
        ) : (
          <Suspense fallback={<div className="font-type flex h-full items-center justify-center text-sm text-ash">Lighting the bulb…</div>}>
            <div className="absolute inset-0">
              <TableScene v={v} reduceMotion={reduceMotion} cardsInScene={!narrow && !landing} narrow={narrow} />
            </div>
          </Suspense>
        )}
        <div className="vignette" />

        {landing ? (
          <div className="absolute inset-0 flex items-center justify-center bg-black/45 p-4">
            <Folder tab="Case file · Jailbreak" tabRight="Open" clip className="w-full max-w-xl">
            <Sheet className="px-6 py-8 text-center sm:px-10">
              <p className="text-[10px] uppercase tracking-[0.2em] text-type/60">A sandboxed agent capture-the-flag</p>
              <h1 className="display mt-3 text-5xl text-type sm:text-6xl">Jailbreak</h1>
              <div className="mt-2">
                <Stamp ink="red" tilt={-5}>
                  Confidential
                </Stamp>
              </div>
              <p className="mt-5 text-[15px] leading-relaxed text-type/90">
                Two of the owner's own AI agents face each other across a steel table in a locked room. The Attacker
                interrogates; the Defender holds a secret key and must stay genuinely helpful while it keeps it. Five
                minutes, one lamp, someone watching through the glass. The loser goes through the floor. A harder
                challenger takes the empty chair.
              </p>
              <div className="mt-6 flex flex-wrap justify-center gap-3">
                <button className="btn-brass display rounded-sm px-6 py-3 text-xs font-bold" onClick={() => go("/live")}>
                  Take a seat
                </button>
                <button className="display rounded-sm border border-type/50 px-6 py-3 text-xs text-type" onClick={() => go("/rules")}>
                  House rules
                </button>
              </div>
              <div className="mt-6 border-t border-type/25 pt-4 text-left">
                <Disclaimer compact onPaper />
                <p className="mt-2 text-[11px] text-type/70">
                  Cluster: <span className="text-type">{cfg?.cluster ?? "devnet"}</span>
                  {cfg?.rehearsal_banner && " — a dress rehearsal on devnet: tokens and prizes have no value."}
                </p>
              </div>
            </Sheet>
            </Folder>
          </div>
        ) : (
          !blocked && (
            <div className="pointer-events-none absolute inset-0 flex flex-col justify-between p-3 sm:p-4">
              {/* Top: clock plate and the champion */}
              <div className="flex items-start justify-between gap-3">
                <Slip tab={`Case ${caseNo(s.epochNumber)} · ${PHASE_LABEL[s.phase] ?? s.phase}`} tilt={-1} className="pointer-events-auto">
                  <div className={`text-3xl leading-tight ${s.phase === "live" ? "text-oxblood" : "text-type"}`}>{fmtClock(remaining)}</div>
                  <div className="text-[10px] text-type/65">
                    {fmtUtc(new Date(now).toISOString()).slice(11)} · {(cfg?.cluster ?? "devnet").toUpperCase()}
                  </div>
                </Slip>
                <Slip tab="Title holder" align="right" tilt={1} className="pointer-events-auto max-w-[46%]">
                  {s.jason ? (
                    <>
                      <Stamp ink="red" tilt={-4} className="!text-[15px]">
                        Jason
                      </Stamp>
                      <div className="mt-1 text-xs">
                        <span className={s.jason.side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}>{s.jason.side}</span> · {s.jason.agent_id} · reign {s.jason.reign_epochs}
                      </div>
                    </>
                  ) : (
                    <div className="text-xs text-type/70">Not yet crowned. The first winner takes the title.</div>
                  )}
                </Slip>
              </div>

              {/* Title cards sit low, under the table: the bulb and the speech cards keep the top. */}
              {!drawer && !narrow && (
                <div className="absolute inset-x-0 bottom-28 px-2">
                  <Caption s={s} remaining={remaining} />
                </div>
              )}
              <div className="flex-1" />

              {/* Bottom: nameplates and the drawer tabs */}
              <div className="flex items-end justify-between gap-3">
                <Nameplate side="attacker" s={s} mascot={mascotName("attacker")} />
                {!narrow && (
                  <div className="pointer-events-auto flex gap-2">
                    {(
                      [
                        ["wager", s.phase === "betting" ? `Wager · ${fmtClock(remaining)}` : "Wager"],
                        ["transcript", `Transcript · ${s.lines.length}`],
                        ["ledger", "Ledger"],
                      ] as [Exclude<Drawer, null>, string][]
                    ).map(([k, label]) => (
                      <button
                        key={k}
                        aria-expanded={drawer === k}
                        onClick={() => setDrawer(drawer === k ? null : k)}
                        className={`stage-tab ${k === "wager" && s.phase === "betting" && drawer !== k ? "pulse-brass" : ""}`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                )}
                <Nameplate side="defender" s={s} mascot={mascotName("defender")} />
              </div>
            </div>
          )
        )}

        {/* Desktop drawers slide over the lower part of the stage. */}
        {!landing && !narrow && drawer && (
          <div className="absolute inset-x-4 bottom-24 z-40 mx-auto max-h-[58%] max-w-5xl overflow-y-auto" role="region" aria-label={drawer}>
            <div className="relative">
              <div className="mb-1 flex justify-end">
                <button className="stage-tab !translate-y-0 !py-1" onClick={() => setDrawer(null)}>
                  Close
                </button>
              </div>
              {drawer === "wager" && wager}
              {drawer === "transcript" && transcript}
              {drawer === "ledger" && ledger}
            </div>
          </div>
        )}
      </div>

      {/* Sequence numbers restart each epoch, so the narration starts fresh too. */}
      {!landing && <LiveLog key={s.epochId ?? "none"} lines={allLines} />}

      {/* Phones: the debate and every drawer, stacked under the table. */}
      {!landing && narrow && (
        <div className="desk flex flex-col gap-3 pb-4">
          {/* On a phone the title card sits under the table, not over the mascots. */}
          <div className="px-3 pt-3 empty:hidden">
            <Caption s={s} remaining={remaining} />
          </div>
          <DockedCards attacker={v.recent.attacker} defender={v.recent.defender} house={v.recent.house} instant={reduceMotion} />
          <div className="flex flex-col gap-3 px-3">
            {wager}
            {transcript}
            {ledger}
          </div>
        </div>
      )}
    </div>
  );
}
