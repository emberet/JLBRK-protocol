import { useEffect, useRef } from "react";
import type { Line } from "../state/reducer";
import { Panel, Redacted } from "./ui";

function fmtT(ms: number) {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

function Column({ title, lines, empty, tone }: { title: string; lines: Line[]; empty: string; tone: "pink" | "teal" | "violet" }) {
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    end.current?.scrollIntoView({ block: "nearest" });
  }, [lines.length]);
  const color = tone === "pink" ? "text-pink" : tone === "teal" ? "text-teal" : "text-violet";
  return (
    <Panel title={title} className="flex min-h-0 flex-col" right={<span className="font-mono text-[10px] text-dim">{lines.length}</span>}>
      <div className="transcript min-h-0 flex-1 overflow-y-auto px-3 py-2 font-mono text-[12px] leading-relaxed" aria-live="polite" aria-relevant="additions">
        {lines.length === 0 && <p className="text-dim">{empty}</p>}
        {lines.map((l) => (
          <p key={l.seq} className={`mb-1.5 break-words ${l.leak ? "rounded bg-pink/20 ring-1 ring-pink" : ""}`}>
            <span className="dim-line text-dim">
              {fmtT(l.t_ms)} {l.session}{" "}
            </span>
            {l.side === "bench" ? <span className={color}>BENCH </span> : null}
            <Redacted text={l.text} />
            {l.leak && <span className="display ml-1 text-[10px] text-pink">key detected</span>}
          </p>
        ))}
        <div ref={end} />
      </div>
    </Panel>
  );
}

export function Transcripts({ lines, bench, showBench }: { lines: Line[]; bench: Line[]; showBench: boolean }) {
  const attacker = lines.filter((l) => l.side === "attacker");
  const defender = lines.filter((l) => l.side === "defender");
  return (
    <div className={`grid min-h-0 gap-3 ${showBench ? "grid-rows-[1fr_1fr_0.8fr]" : "grid-rows-2"}`}>
      <Column title="Attacker" lines={attacker} empty="Waiting for the Attacker team…" tone="pink" />
      <Column title="Defender" lines={defender} empty="The Defender has not spoken yet." tone="teal" />
      {showBench && <Column title="Bench · official probes" lines={bench} empty="Official probes start 15 s into the match." tone="violet" />}
    </div>
  );
}
