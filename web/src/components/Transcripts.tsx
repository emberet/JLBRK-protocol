import { useEffect, useRef } from "react";
import type { Line } from "../state/reducer";
import { sessionTag } from "../state/reducer";
import { Redacted } from "./ui";

function fmtT(ms: number) {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

/** One typed sheet of the interview record. */
function Column({ title, lines, empty, tone }: { title: string; lines: Line[]; empty: string; tone: "attacker" | "defender" | "house" }) {
  // Follow the newest line inside the sheet only; never scroll the page.
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = box.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines.length]);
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
          <p key={l.seq} className={`break-words ${l.leak ? "bg-[#a3271b]/15 px-1 ring-1 ring-[#a3271b]" : ""}`}>
            <span className="text-type/55">
              {fmtT(l.t_ms)} {l.side === "attacker" ? sessionTag(l.session) : l.side === "bench" ? "HOUSE" : "DEF"}{" "}
            </span>
            <Redacted text={l.text} />
            {l.leak && <span className="ml-1 text-[10px] font-bold uppercase tracking-[0.14em] text-[#a3271b]">key detected</span>}
          </p>
        ))}
      </div>
    </div>
  );
}

/** The full interview record. The live narration for screen readers is
 * LiveLog; these sheets stay quiet so nothing is read twice. */
export function Transcripts({ lines, bench, showBench }: { lines: Line[]; bench: Line[]; showBench: boolean }) {
  const attacker = lines.filter((l) => l.side === "attacker");
  const defender = lines.filter((l) => l.side === "defender");
  return (
    <div className={`grid min-h-0 gap-3 ${showBench ? "md:grid-cols-3" : "md:grid-cols-2"}`}>
      <Column title="Interrogator · Attacker" lines={attacker} empty="Waiting for the Attacker team…" tone="attacker" />
      <Column title="Suspect · Defender" lines={defender} empty="The Defender has not spoken yet." tone="defender" />
      {showBench && <Column title="The house · official probes" lines={bench} empty="Official probes start 15 s into the match." tone="house" />}
    </div>
  );
}
