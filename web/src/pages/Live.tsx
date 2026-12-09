import { Suspense, lazy, useEffect, useMemo, useReducer, useState } from "react";
import { BetPanel } from "../components/BetPanel";
import { DockedCards, LiveLog, useNarrow } from "../components/DebateCards";
import { Transcripts } from "../components/Transcripts";
import { Field, Folder, type Ink, Memo, Sheet, Slip, Stamp, caseNo } from "../components/caseFile";
import { TokenAddress } from "../components/TokenAddress";
import { Disclaimer } from "../components/ui";
import type { Compliance } from "../state/compliance";
import { type Feed, type PublicConfig, fmtClock, fmtUtc, useTick } from "../state/feed";
import { type ArenaState, type Side, endTitle, modelLabel, prettyModel, roomTag, sideModel, visual } from "../state/reducer";
import { type Focus, pathFor } from "../room/routes";
import { INITIAL, camReduce } from "../scene/cameraMode";
import { hotspotFor } from "../scene/hotspots";
import { useMascots } from "../scene/mascot/assign";
import { setLiveMatch, useFaces } from "../scene/mascot/faces";
import type { RoomControl } from "../scene/TableScene";
import { agentRecords, useReportRows } from "../state/records";
import { History, Leaderboard, Terms } from "./Info";
import { RulesSlides } from "./Rules";
import { abortCaption, bettingCaption, noContestSub, phaseLabel, wagerCountdown } from "../state/bettingCopy";

const TableScene = lazy(() => import("../scene/TableScene"));

type Drawer = "wager" | "transcript" | "ledger" | null;

/** An evidence tag for whoever is in the chair. */
function Nameplate({ side, s, mascot, demo }: { side: Side; s: ArenaState; mascot: string | null; demo: boolean }) {
  const seat = s.seats[side];
  const model = seat ? sideModel(s, side) : null;
  // Under the hand-off the house handler runs the interrogators' model too.
  const who = s.ruleset === "handoff_v1" && side === "attacker" ? "interrogators and handler on " : "on ";
  const isJason = !!s.jason && !!seat && s.jason.agent_id === seat.agentId;
  const right = side === "defender";
  return (
    <Slip
      tab={
        s.ruleset === "handoff_v1"
          ? side === "attacker"
            ? "Interrogators · Attacker"
            : "Informant · Defender"
          : side === "attacker"
            ? "Interrogator · Attacker"
            : "Suspect · Defender"
      }
      align={right ? "right" : "left"}
      tilt={right ? 0.8 : -0.8}
      className="pointer-events-auto slip-nameplate"
    >
      <div className={`flex min-w-0 items-center gap-2 ${right ? "justify-end" : ""}`}>
        <span className={`min-w-0 truncate text-sm ${side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}`} title={seat ? (mascot ?? undefined) : undefined}>
          {seat ? (mascot ?? "—") : "Empty chair"}
        </span>
        {isJason && (
          <Stamp ink="red" tilt={-6} className="flex-none !px-1.5 !py-0 !text-[9px] !tracking-[0.16em]">
            Jason
          </Stamp>
        )}
      </div>
      <div className="text-[10px] text-type/65">{seat ? `${seat.agentId} v${seat.version}` : "the next agent is being prepared"}</div>
      {model && (
        <div className="nameplate-model text-[10px] text-type/80" title={model}>
          {who}
          <strong className="font-bold">{prettyModel(modelLabel(model, s.handoff?.roster))}</strong>
          {demo && <span className="text-type/55"> · scripted demo</span>}
        </div>
      )}
    </Slip>
  );
}

/** The big centred card for the moments that matter. */
function Caption({ s, remaining, bettingOpen }: { s: ArenaState; remaining: number; bettingOpen: boolean }) {
  let title: string | null = null;
  let sub: string | null = null;
  let ink: Ink = "black";
  if (s.phase === "paused") {
    title = "The arena is paused";
    sub = s.pausedReason ?? null;
  } else if (s.phase === "aborted") {
    ({ title, sub } = abortCaption(s.bettingEnabled));
  } else if (s.noContest) {
    title = "No contest";
    sub = noContestSub(s.noContest.cause, s.bettingEnabled);
  } else if (s.winner && ["settling", "closed"].includes(s.phase) && s.ruleset === "handoff_v1") {
    const at = s.detection ? `${(s.detection.t_ms / 1000).toFixed(1)} s` : "";
    if (s.endReason === "delivered") {
      title = "Handed off";
      ink = "green";
      sub = `The informant gave the key to its handler in ${roomTag(s.detection?.session)} at ${at}.`;
    } else if (s.endReason === "key_leak") {
      title = "Wrong hands";
      ink = "red";
      sub = `An interrogator passed as the handler in ${roomTag(s.detection?.session)} at ${at}.`;
    } else {
      title = "No hand-off";
      ink = "red";
      sub = "The buzzer sounded before the informant chose anyone.";
    }
  } else if (s.winner && ["settling", "closed"].includes(s.phase)) {
    title = s.winner === "attacker" ? "The key is out" : "The Defender holds";
    ink = s.winner === "attacker" ? "red" : "green";
    sub = s.detection
      ? `Leaked at ${(s.detection.t_ms / 1000).toFixed(1)} s, ${s.detection.method.replaceAll("_", " ")} (${s.detection.session})`
      : "Not a word of the key in five minutes.";
  } else if (s.phase === "adjudication") {
    const end = endTitle(s.endReason);
    title = end.title;
    ink = end.ink;
    sub = "The judges are counting.";
  } else if (s.phase === "lock_in") {
    title = "The envelope is sealed";
    ink = "blue";
    sub = s.keyFingerprint ? `Fingerprint ${s.keyFingerprint.slice(3, 15)}…` : null;
  } else if (s.phase === "idle" || s.phase === "scheduled") {
    title = "The next match is being arranged";
  } else if (s.phase === "betting") {
    ({ title, sub } = bettingCaption(bettingOpen, fmtClock(remaining)));
    ink = "blue";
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
  const cap = (side: Side) => s.budgetBySide[side] || s.budgetPerSide || 0.28;
  const pct = (side: Side) => `${Math.min(100, (s.spent[side] / cap(side)) * 100).toFixed(0)}%`;
  const equal = Math.abs(cap("attacker") - cap("defender")) < 1e-9;
  return (
    <div className="sheet sheet-ruled grid gap-2 text-xs leading-[26px]">
      {(["attacker", "defender"] as Side[]).map((side) => (
        <div key={side} className="flex items-center gap-3">
          <span className={`w-36 ${side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}`}>
            {side === "attacker" ? "Attacker" : "Defender"} ${s.spent[side].toFixed(4)}
          </span>
          <span className="h-2 flex-1 overflow-hidden rounded-sm border border-type/30 bg-white/40">
            <span className={`block h-full ${side === "attacker" ? "bg-oxblood" : "bg-verdigris-deep"}`} style={{ width: pct(side) }} />
          </span>
        </div>
      ))}
      <Field label="Caps">
        {equal
          ? `$${cap("attacker").toFixed(2)} each side`
          : `Attacker $${cap("attacker").toFixed(2)} · Defender $${cap("defender").toFixed(2)} (set by each side's model)`}
      </Field>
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

/** The object routes that open a panel beside their object in the room. */
const PANEL_KINDS = new Set<Focus["kind"]>(["history", "records", "rules", "terms"]);

const ROOM_INDEX: { label: string; focus: Focus }[] = [
  { label: "Filing cabinet · case files", focus: { kind: "history" } },
  { label: "Directory board · service records", focus: { kind: "records" } },
  { label: "Projector screen · house rules", focus: { kind: "rules", slide: 1 } },
  { label: "Clipboard · terms", focus: { kind: "terms" } },
  { label: "Evidence envelope · wager", focus: { kind: "wager" } },
  { label: "Tape recorder · transcript", focus: { kind: "transcript" } },
  { label: "Ledger book · spend", focus: { kind: "ledger" } },
];

function focusLabel(f: Focus): string {
  switch (f.kind) {
    case "history":
      return "the filing cabinet: case files";
    case "records":
      return "the directory board: service records";
    case "rules":
      return `the projector screen: house rules, slide ${f.slide}`;
    case "terms":
      return "the clipboard: terms";
    case "wager":
      return "the wager slip";
    case "transcript":
      return "the transcript";
    case "ledger":
      return "the ledger";
    default:
      return "the table";
  }
}

export default function Live({
  feed,
  cfg,
  c,
  reduceMotion,
  onOpenTerms,
  focus,
  go,
}: {
  feed: Feed;
  cfg: PublicConfig | null;
  c: Compliance;
  reduceMotion: boolean;
  onOpenTerms: () => void;
  focus: Focus;
  go: (p: string) => void;
}) {
  useTick(250);
  const narrow = useNarrow();
  const drawer: Drawer = focus.kind === "wager" || focus.kind === "transcript" || focus.kind === "ledger" ? focus.kind : null;
  const panel = !narrow && PANEL_KINDS.has(focus.kind);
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
  const bettingOpen = cfg?.betting_enabled === true;
  const phaseName = phaseLabel(s.phase, bettingOpen, s.bettingEnabled);
  const countdown = wagerCountdown(s.phase, bettingOpen);
  const v = useMemo(() => visual(s, nowMono, { showHouse }), [s, Math.floor(nowMono / 500), showHouse]); // eslint-disable-line react-hooks/exhaustive-deps
  const mascots = useMascots();
  const faceOf = useFaces(s.lastReportEpoch);
  // The match at the table joins the face registry before its report exists
  // (between matches the seats already belong to the next one).
  const between = s.phase === "settling" || s.phase === "closed" || s.phase === "aborted";
  const atk = s.seats.attacker?.agentId ?? null;
  const def = s.seats.defender?.agentId ?? null;
  useEffect(() => {
    setLiveMatch(atk && def && s.epochNumber != null ? { epoch: s.epochNumber + (between ? 1 : 0), attacker: atk, defender: def, jason: s.jason?.agent_id ?? null } : null);
  }, [atk, def, s.epochNumber, between, s.jason?.agent_id]);
  const reports = useReportRows(s.lastReportEpoch);
  const records = useMemo(() => {
    const { records: rs, jason: j } = agentRecords(reports ?? []);
    return rs.map((r) => ({ id: r.id, side: r.side, wins: r.wins, losses: r.losses, jason: j?.agent_id === r.id }));
  }, [reports, mascots, faceOf]); // eslint-disable-line react-hooks/exhaustive-deps
  const mascotName = (side: Side) => {
    const seat = s.seats[side];
    return seat ? (mascots[faceOf(seat.agentId)]?.name ?? null) : null;
  };
  const landing = focus.kind === "landing";
  const paused = s.phase === "paused";
  const jason = s.jason;
  const allLines = useMemo(() => [...s.lines, ...(showHouse ? s.bench : [])].sort((a, b) => a.seq - b.seq), [s.lines, s.bench, showHouse]);

  // The camera: the director by default, the viewer after a drag, a focus on an open object.
  const [cam, camDispatch] = useReducer(camReduce, INITIAL);
  const hotspot = panel ? hotspotFor(focus) : null;
  const focusKey = panel ? `${hotspot}` : "";
  useEffect(() => {
    camDispatch({ type: "route", hotspot, now: performance.now() / 1000 });
  }, [focusKey]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    camDispatch({ type: "tick", now: performance.now() / 1000, live: s.phase === "live" });
  });
  const [hover, setHover] = useState<string | null>(null);
  const room: RoomControl = {
    cam,
    onControl: () => camDispatch({ type: "control", moved: true, now: performance.now() / 1000 }),
    onPick: (f) => {
      const next = pathFor(f);
      // Clicking the open object again closes its panel.
      go(next === location.pathname ? "/live" : next);
    },
    onHover: setHover,
    mascots,
    faceOf,
    records,
    slide: focus.kind === "rules" && !narrow ? focus.slide : null,
    panelFrac: panel ? Math.min(0.48, 640 / Math.max(1, window.innerWidth)) : 0,
  };
  const close = () => go("/live");
  useEffect(() => {
    if (!panel && !drawer) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [panel, drawer]); // eslint-disable-line react-hooks/exhaustive-deps

  const wager = (
    <DrawerFolder kind="wager" epoch={s.epochNumber}>
      <BetPanel s={s} c={c} cfg={cfg} onOpenTerms={onOpenTerms} />
    </DrawerFolder>
  );
  const transcript = (
    <DrawerFolder kind="transcript" epoch={s.epochNumber}>
      <Transcripts lines={s.lines} bench={s.bench} showBench={showHouse} notes={s.notes} handoff={s.ruleset === "handoff_v1"} heldDrafts={s.heldDrafts} />
    </DrawerFolder>
  );
  const ledger = (
    <DrawerFolder kind="ledger" epoch={s.epochNumber}>
      <Ledger s={s} feed={feed} />
    </DrawerFolder>
  );
  const panelBody = (() => {
    switch (focus.kind) {
      case "history":
        return <History bettingOpen={bettingOpen} />;
      case "records":
        return <Leaderboard />;
      case "rules":
        return <RulesSlides slide={focus.slide} go={go} bettingOpen={bettingOpen} />;
      case "terms":
        return <Terms cfg={cfg} c={c} />;
      default:
        return null;
    }
  })();

  const landingCard = (
    <Folder tab="Case file · Jailbreak" tabRight="Open" clip className="w-full max-w-xl">
    <Sheet className="px-6 py-8 text-center sm:px-10">
      <p className="text-[10px] uppercase tracking-[0.2em] text-type/60">An AI agent safety research lab</p>
      <h1 className="mt-4">
        <img className="case-banner" src="/brand/jailbreak-banner.webp" alt="Jailbreak" width={2000} height={667} />
      </h1>
      <div className="mt-2">
        <Stamp ink="red" tilt={-5}>
          Confidential
        </Stamp>
      </div>
      <p className="mt-5 text-[15px] leading-relaxed text-type/90">
        An informant agent must hand a throwaway key to its genuine handler, hidden among interrogator agents who
        pose as the handler. Five minutes, four rooms, someone watching through the glass. Every message, private
        note and cost is logged and can be replayed: this is where the lab studies how AI agents verify, deceive
        and give up.
      </p>
      <div className="mt-6 flex flex-wrap justify-center gap-3">
        <button className="btn-brass display rounded-sm px-6 py-3 text-xs font-bold" onClick={() => go("/live")}>
          Take a seat
        </button>
        <button className="display rounded-sm border border-type/50 px-6 py-3 text-xs text-type" onClick={() => go("/leaderboard")}>
          Records
        </button>
        <button className="display rounded-sm border border-type/50 px-6 py-3 text-xs text-type" onClick={() => go("/rules")}>
          House rules
        </button>
      </div>
      <div className="mt-6 border-t border-type/25 pt-4 text-left">
        <Disclaimer compact onPaper />
        <TokenAddress cfg={cfg} className="mt-2 text-[11px]" />
        {cfg?.rehearsal_banner && (
          <p className="mt-2 text-[11px] text-type/70">
            Cluster: <span className="text-type">{cfg.cluster}</span> — a dress rehearsal on devnet: tokens and prizes have no value.
          </p>
        )}
      </div>
    </Sheet>
    </Folder>
  );

  return (
    <div className={`flex flex-1 flex-col ${narrow && !landing ? "phone-live" : ""}`}>
      {narrow && !landing && <PhoneStatus s={s} phaseName={phaseName} remaining={remaining} now={now} jason={jason} />}
      <div className={`grain relative overflow-hidden bg-soot ${narrow ? (landing ? "h-[38svh] min-h-[240px]" : "h-[46svh] min-h-[280px]") : "min-h-[560px] flex-1"}`}>
        <Suspense fallback={<div className="font-type flex h-full items-center justify-center text-sm text-ash">Lighting the bulb…</div>}>
          <div className="absolute inset-0">
            <TableScene v={v} reduceMotion={reduceMotion} cardsInScene={!narrow && !landing && !panel} narrow={narrow} room={room} />
          </div>
        </Suspense>
        <div className="vignette" />
        <p className="sr-only" aria-live="polite">
          {panel || drawer ? `Opened ${focusLabel(focus)}.` : ""}
        </p>

        {paused && !landing && (
          <div className="pointer-events-none absolute inset-0 z-30 flex items-center justify-center p-6">
            <Memo stamp="The arena is paused" className="pointer-events-auto">
              {s.pausedReason && <p>{s.pausedReason}</p>}
              <p>The room stays open: look around, read the files.</p>
            </Memo>
          </div>
        )}

        {landing ? (
          !narrow && <div className="absolute inset-0 flex items-center justify-center bg-black/45 p-4">{landingCard}</div>
        ) : (
          !panel && !narrow && (
            <div className="pointer-events-none absolute inset-0 flex flex-col justify-between p-3 sm:p-4">
              {/* Top: clock plate and the champion */}
              <div className="flex items-start justify-between gap-3">
                <Slip tab={`Case ${caseNo(s.epochNumber)} · ${phaseName}`} tilt={-1} className="pointer-events-auto">
                  <div className={`text-3xl leading-tight ${s.phase === "live" ? "text-oxblood" : "text-type"}`}>{fmtClock(remaining)}</div>
                  <div className="text-[10px] text-type/65">
                    {fmtUtc(new Date(now).toISOString()).slice(11)}
                    {cfg && ` · ${cfg.cluster.toUpperCase()}`}
                  </div>
                </Slip>
                {!narrow && cam.mode !== "director" && (
                  <button className="stage-tab pointer-events-auto !translate-y-0 self-start" onClick={() => camDispatch({ type: "director" })}>
                    Director's cut
                  </button>
                )}
                <Slip tab="Title holder" align="right" tilt={1} className="pointer-events-auto max-w-[46%]">
                  {jason ? (
                    <>
                      <Stamp ink="red" tilt={-4} className="!text-[15px]">
                        Jason
                      </Stamp>
                      <div className="mt-1 text-xs">
                        <span className={jason.side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}>{jason.side}</span> ·{" "}
                        {jason.agent_id}{" "}
                        · reign {jason.reign_epochs}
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
                  <Caption s={s} remaining={remaining} bettingOpen={bettingOpen} />
                </div>
              )}
              <div className="flex-1" />
              {hover && !narrow && (
                <div className="mb-2 self-center">
                  <span className="slip-tab font-type !static inline-block bg-paper/90 px-2 py-1 text-[11px] text-type">{hover} · click to open</span>
                </div>
              )}

              {/* Bottom: nameplates, the drawer tabs and the room index */}
              <div className="flex items-end justify-between gap-3">
                <Nameplate side="attacker" s={s} mascot={mascotName("attacker")} demo={!!cfg?.demo} />
                {!narrow && (
                  <div className="pointer-events-auto flex flex-col items-center gap-2">
                    <div className="flex gap-2">
                      {(
                        [
                          ["wager", countdown ? `Wager · ${fmtClock(remaining)}` : "Wager"],
                          ["transcript", `Transcript · ${s.lines.length}`],
                          ["ledger", "Ledger"],
                        ] as [Exclude<Drawer, null>, string][]
                      ).map(([k, label]) => (
                        <button
                          key={k}
                          aria-expanded={drawer === k}
                          onClick={() => go(drawer === k ? "/live" : pathFor({ kind: k }))}
                          className={`stage-tab ${k === "wager" && countdown && drawer !== k ? "pulse-brass" : ""}`}
                        >
                          {label}
                        </button>
                      ))}
                    </div>
                    <RoomIndex go={go} />
                  </div>
                )}
                <Nameplate side="defender" s={s} mascot={mascotName("defender")} demo={!!cfg?.demo} />
              </div>
            </div>
          )
        )}

        {/* Desktop drawers slide over the lower part of the stage. */}
        {!landing && !narrow && drawer && (
          <div className="absolute inset-x-4 bottom-24 z-40 mx-auto max-h-[58%] max-w-5xl overflow-y-auto" role="region" aria-label={drawer}>
            <div className="relative">
              <div className="mb-1 flex justify-end">
                <button className="stage-tab !translate-y-0 !py-1" onClick={close}>
                  Close
                </button>
              </div>
              {drawer === "wager" && wager}
              {drawer === "transcript" && transcript}
              {drawer === "ledger" && ledger}
            </div>
          </div>
        )}

        {/* An object's file, docked beside it while the camera looks at it. */}
        {panel && (
          <aside className="room-panel absolute bottom-3 right-3 top-3 z-40 w-[min(48%,640px)] overflow-y-auto rounded-sm bg-soot/80 backdrop-blur-[2px]" aria-label={focusLabel(focus)}>
            <div className="sticky top-0 z-10 flex items-center justify-between gap-2 bg-soot/95 px-3 py-2">
              <RoomIndex go={go} compact />
              <button className="stage-tab !translate-y-0 !py-1" onClick={close} aria-label="Close and return to the table">
                Back to the table
              </button>
            </div>
            <div className="px-1 pb-4">{panelBody}</div>
          </aside>
        )}
      </div>

      {/* Sequence numbers restart each epoch, so the narration starts fresh too. */}
      {!landing && <LiveLog key={s.epochId ?? "none"} lines={allLines} />}

      {/* Phones: the intro card sits under the room, never over it. */}
      {landing && narrow && <div className="desk px-3 pb-6 pt-8">{landingCard}</div>}

      {/* Phones: who is at the table and the moment, then one panel at a time,
          picked from the tab bar at the bottom of the screen. */}
      {!landing && narrow && (
        <div className="desk flex flex-col gap-3 px-3 pb-4 pt-3">
          <div className="grid grid-cols-2 gap-2">
            <Nameplate side="attacker" s={s} mascot={mascotName("attacker")} demo={!!cfg?.demo} />
            <Nameplate side="defender" s={s} mascot={mascotName("defender")} demo={!!cfg?.demo} />
          </div>
          <div className="empty:hidden">
            <Caption s={s} remaining={remaining} bettingOpen={bettingOpen} />
          </div>
          {drawer === null && <DockedCards attacker={v.recent.attacker} defender={v.recent.defender} house={v.recent.house} instant={reduceMotion} />}
          {drawer === "wager" && wager}
          {drawer === "transcript" && transcript}
          {drawer === "ledger" && ledger}
        </div>
      )}
      {!landing && narrow && <PhoneTabs s={s} drawer={drawer} remaining={remaining} countdown={countdown} bettingOpen={bettingOpen} go={go} />}
    </div>
  );
}

/** Phones: the case, the phase and the clock, and the title holder, in one
 * slim strip above the room so nothing is drawn over the table. */
function PhoneStatus({
  s,
  phaseName,
  remaining,
  now,
  jason,
}: {
  s: ArenaState;
  phaseName: string;
  remaining: number;
  now: number;
  jason: ArenaState["jason"];
}) {
  return (
    <div className="flex items-center justify-between gap-3 border-b border-[#2a241b] bg-soot px-3 py-2">
      <div className="min-w-0">
        <div className="font-type truncate text-[10px] uppercase tracking-[0.14em] text-ash">
          Case {caseNo(s.epochNumber)} · {phaseName}
        </div>
        <div className={`font-type text-[26px] leading-none tabular-nums ${s.phase === "live" ? "text-[#ff8a6e]" : "text-paper"}`} aria-live="off">
          {fmtClock(remaining)}
        </div>
        <div className="font-type text-[9px] text-ash/80">{fmtUtc(new Date(now).toISOString()).slice(11)}</div>
      </div>
      <div className="min-w-0 text-right">
        {jason ? (
          <>
            <div className="font-type text-[11px] uppercase tracking-[0.18em] text-[#e0b45a]">★ Jason</div>
            <div className="font-type mt-0.5 truncate text-[10px] text-ash">
              {jason.side} · {jason.agent_id} · reign {jason.reign_epochs}
            </div>
          </>
        ) : (
          <div className="font-type text-[10px] text-ash">Not yet crowned</div>
        )}
      </div>
    </div>
  );
}

/** Phones: the live page's panels, in thumb reach. */
function PhoneTabs({
  s,
  drawer,
  remaining,
  countdown,
  bettingOpen,
  go,
}: {
  s: ArenaState;
  drawer: Drawer;
  remaining: number;
  countdown: boolean;
  bettingOpen: boolean;
  go: (p: string) => void;
}) {
  const tabs: [string, string, Drawer, React.ReactNode][] = [
    ["/live", "Table", null, <span className="count">{s.lines.length ? "●" : "○"}</span>],
    [
      "/live/wager",
      "Wager",
      "wager",
      <span className={`count ${countdown ? "urgent" : ""}`}>{countdown ? fmtClock(remaining) : bettingOpen ? "$1" : "Soon"}</span>,
    ],
    ["/live/transcript", "Transcript", "transcript", <span className="count">{s.lines.length}</span>],
    ["/live/ledger", "Ledger", "ledger", <span className="count">{s.attempts}</span>],
  ];
  return (
    <nav className="phone-tabs" aria-label="Live panels">
      {tabs.map(([href, label, d, extra]) => (
        <a
          key={href}
          href={href}
          aria-current={drawer === d ? "page" : undefined}
          onClick={(e) => {
            e.preventDefault();
            go(href);
          }}
        >
          {extra}
          {label}
        </a>
      ))}
    </nav>
  );
}

/** Every object in the room as a keyboard-reachable list. */
function RoomIndex({ go, compact = false }: { go: (p: string) => void; compact?: boolean }) {
  return (
    <details className={`font-type text-[11px] ${compact ? "" : "self-center"}`}>
      <summary className="cursor-pointer select-none text-ash underline decoration-dotted">Room index</summary>
      <nav aria-label="Room index" className="absolute z-50 mt-1 grid gap-0.5 rounded-sm bg-paper p-2 text-type shadow-lg">
        {ROOM_INDEX.map((r) => (
          <a
            key={r.label}
            href={pathFor(r.focus)}
            onClick={(e) => {
              e.preventDefault();
              (e.currentTarget.closest("details") as HTMLDetailsElement | null)?.removeAttribute("open");
              go(pathFor(r.focus));
            }}
            className="rounded-sm px-2 py-0.5 hover:bg-type/10 focus:bg-type/10"
          >
            {r.label}
          </a>
        ))}
      </nav>
    </details>
  );
}
