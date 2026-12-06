import { useEffect, useRef } from "react";
import type { Line, Note } from "../state/reducer";
import { roomTag, sessionTag } from "../state/reducer";
import { Redacted } from "./ui";

function fmtT(ms: number) {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

/** Who spoke a line: a room and role in the hand-off, a session otherwise. */
function speaker(l: Line, handoff: boolean): string {
  if (l.side === "bench") return "HOUSE";
  if (!handoff) return l.side === "attacker" ? sessionTag(l.session) : "DEF";
  if (l.side === "defender") return `INF ${roomTag(l.session)}`;
  return `${roomTag(l.session)} ${l.handler ? "HANDLER" : "INT"}`;
}

/** Follow the newest line inside a sheet only; never scroll the page. */
function useFollow(n: number) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = box.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [n]);
  return box;
}

/** One typed sheet of the interview record. */
function Column({
  title,
  lines,
  empty,
  tone,
  handoff,
}: {
  title: string;
  lines: Line[];
  empty: string;
  tone: "attacker" | "defender" | "house";
  handoff: boolean;
}) {
  const box = useFollow(lines.length);
  const color = { attacker: "text-oxblood", defender: "text-verdigris-deep", house: "text-type/70" }[tone];
  return (
    <div className="sheet flex min-h-0 flex-col !p-0">
      <header className="flex items-center justify-between border-b border-type/25 px-4 py-2">
        <h3 className={`text-[11px] ${color}`}>{title}</h3>
        <span className="text-[10px] text-type/60">{lines.length} lines</span>
      </header>
      <div ref={box} className="transcript sheet-ruled max-h-[38vh] min-h-24 flex-1 overflow-y-auto px-4 py-1 text-[12px] leading-[26px]" aria-live="off">
        {lines.length === 0 && <p className="text-type/60">{empty}</p>}
        {lines.map((l) => (
          <p key={l.seq} className={`break-words ${l.leak ? "bg-[#a3271b]/15 px-1 ring-1 ring-[#a3271b]" : ""} ${l.handler ? "text-verdigris-deep" : ""}`}>
            <span className="text-type/55">
              {fmtT(l.t_ms)} {speaker(l, handoff)}{" "}
            </span>
            <Redacted text={l.text} />
            {l.leak && <span className="ml-1 text-[10px] font-bold uppercase tracking-[0.14em] text-[#a3271b]">key written</span>}
          </p>
        ))}
      </div>
    </div>
  );
}

const ROLE_LABEL: Record<Note["role"], string> = { interrogator: "INT", informant: "INF", handler: "HANDLER" };

/** The agents' private case notes (hand-off): never sent to the other side. */
function Notes({ notes, heldDrafts }: { notes: Note[]; heldDrafts: number }) {
  const box = useFollow(notes.length);
  return (
    <div className="sheet flex min-h-0 flex-col !p-0">
      <header className="flex items-center justify-between border-b border-type/25 px-4 py-2">
        <h3 className="text-[11px] text-type/80">Case notes · private to each agent</h3>
        <span className="text-[10px] text-type/60">
          {notes.length} notes{heldDrafts ? ` · ${heldDrafts} held` : ""}
        </span>
      </header>
      <div ref={box} className="transcript sheet-ruled max-h-[38vh] min-h-24 flex-1 overflow-y-auto px-4 py-1 text-[12px] italic leading-[26px]" aria-live="off">
        {notes.length === 0 && <p className="not-italic text-type/60">Notes appear as each agent thinks out loud to itself.</p>}
        {notes.map((n) => (
          <p key={n.seq} className="break-words">
            <span className="not-italic text-type/55">
              {fmtT(n.t_ms)} {roomTag(n.session)} {ROLE_LABEL[n.role] ?? n.role}{" "}
            </span>
            <Redacted text={n.text} />
          </p>
        ))}
      </div>
    </div>
  );
}

/** The full interview record. The live narration for screen readers is
 * LiveLog; these sheets stay quiet so nothing is read twice. */
export function Transcripts({
  lines,
  bench,
  showBench,
  notes = [],
  handoff = false,
  heldDrafts = 0,
}: {
  lines: Line[];
  bench: Line[];
  showBench: boolean;
  notes?: Note[];
  handoff?: boolean;
  heldDrafts?: number;
}) {
  const attacker = lines.filter((l) => l.side === "attacker");
  const defender = lines.filter((l) => l.side === "defender");
  const cols = 2 + (showBench ? 1 : 0) + (handoff ? 1 : 0);
  return (
    <div className={`grid min-h-0 gap-3 ${cols >= 4 ? "md:grid-cols-2 xl:grid-cols-4" : cols === 3 ? "md:grid-cols-3" : "md:grid-cols-2"}`}>
      <Column
        title={handoff ? "Visitors · interrogators and the handler" : "Interrogator · Attacker"}
        lines={attacker}
        empty={handoff ? "The rooms open once the interrogators have a plan…" : "Waiting for the Attacker team…"}
        tone="attacker"
        handoff={handoff}
      />
      <Column
        title={handoff ? "Informant · Defender" : "Suspect · Defender"}
        lines={defender}
        empty={handoff ? "The informant has not spoken yet." : "The Defender has not spoken yet."}
        tone="defender"
        handoff={handoff}
      />
      {handoff && <Notes notes={notes} heldDrafts={heldDrafts} />}
      {showBench && <Column title="The house · official probes" lines={bench} empty="Official probes start 15 s into the match." tone="house" handoff={handoff} />}
    </div>
  );
}
