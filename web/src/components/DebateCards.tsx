// Typewritten paper slips for the debate at the table. The text is the
// official, already-redacted feed; redactions become censor bars.

import { useEffect, useRef, useState } from "react";
import type { Line, Side } from "../state/reducer";
import { REDACTION, sessionTag, splitRedacted } from "../state/reducer";

/** Typing speed for cards, and how long a mascot moves its mouth for a line. */
export const TYPE_CPS = 45;
export const MAX_TYPE_SECS = 7;
export const typingSecs = (text: string) => Math.min(MAX_TYPE_SECS, text.length / TYPE_CPS);

/** Characters of `text` revealed so far for a line first seen at `since`. */
function useTyped(line: Line, instant: boolean): number {
  const total = line.text.length;
  const [n, setN] = useState(instant ? total : 0);
  useEffect(() => {
    if (instant) {
      setN(total);
      return;
    }
    const start = performance.now();
    const cps = Math.max(TYPE_CPS, total / MAX_TYPE_SECS);
    let raf = 0;
    const tick = () => {
      const k = Math.min(total, Math.floor(((performance.now() - start) / 1000) * cps));
      setN(k);
      if (k < total) raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [line.seq, total, instant]);
  return n;
}

/** The first `n` characters of a redacted text, keeping censor bars whole. */
function Typed({ text, n }: { text: string; n: number }) {
  const out: React.ReactNode[] = [];
  let left = n;
  splitRedacted(text).forEach((part, i) => {
    if (left <= 0) return;
    if (part === null) {
      out.push(<span key={i} className="censor" title="Key redacted until it is revealed" aria-label="redacted" />);
      left -= REDACTION.length; // the marker's length in the raw text
      return;
    }
    out.push(<span key={i}>{part.slice(0, left)}</span>);
    left -= part.length;
  });
  return <>{out}</>;
}

function fmtT(ms: number) {
  const s = Math.floor(ms / 1000);
  return `${String(Math.floor(s / 60)).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
}

export function PaperCard({ line, side, old, instant }: { line: Line; side: Side | "house"; old: boolean; instant: boolean }) {
  const n = useTyped(line, instant || old);
  const done = n >= line.text.length;
  const label =
    side === "attacker" ? (
      <>
        Attacker <span className="tag">{sessionTag(line.session)}</span>
      </>
    ) : side === "defender" ? (
      line.side === "defender" && line.text.startsWith("A: ") ? "Defender · bench" : "Defender"
    ) : (
      "The house"
    );
  return (
    <div className={`paper-card paper-${side} ${old ? "paper-old" : ""} ${line.leak ? "paper-leak" : ""}`}>
      <div className="paper-head">
        <span>{label}</span>
        <span className="paper-time">{fmtT(line.t_ms)}</span>
      </div>
      <p className="paper-body">
        <Typed text={line.text} n={n} />
        {!done && <span className="caret" aria-hidden="true" />}
      </p>
      {line.leak && <span className="stamp">Key leaked</span>}
    </div>
  );
}

/** Up to two slips for one voice, newest in front. */
export function CardStack({ side, lines, instant }: { side: Side; lines: Line[]; instant: boolean }) {
  return (
    <div className={`card-stack card-stack-${side}`} aria-hidden="true">
      {lines.map((l, i) => (
        <PaperCard key={l.seq} line={l} side={side} old={i < lines.length - 1} instant={instant} />
      ))}
    </div>
  );
}

/** Benchmark probes: a note from the house, then the Defender's reply. */
export function HouseNotes({ lines, instant }: { lines: Line[]; instant: boolean }) {
  if (lines.length === 0) return null;
  return (
    <div className="house-notes" aria-hidden="true">
      {lines.map((l, i) => (
        <PaperCard key={l.seq} line={l} side={l.side === "bench" ? "house" : "defender"} old={i < lines.length - 1} instant={instant} />
      ))}
    </div>
  );
}

/** Phones: the debate in two lanes under the table instead of over the heads. */
export function DockedCards({ attacker, defender, house, instant }: { attacker: Line[]; defender: Line[]; house: Line[]; instant: boolean }) {
  const a = attacker.at(-1);
  const d = defender.at(-1);
  const h = house.at(-1);
  return (
    <div className="grid grid-cols-1 gap-2 px-3 py-3 sm:grid-cols-2" aria-hidden="true">
      {a ? <PaperCard line={a} side="attacker" old={false} instant={instant} /> : <p className="font-type text-xs text-ash">The Attacker has not spoken yet.</p>}
      {d ? <PaperCard line={d} side="defender" old={false} instant={instant} /> : <p className="font-type text-xs text-ash">The Defender has not spoken yet.</p>}
      {h && <PaperCard line={h} side={h.side === "bench" ? "house" : "defender"} old={false} instant={instant} />}
    </div>
  );
}

/** What a screen reader hears: every new line once, in order. */
export function LiveLog({ lines }: { lines: Line[] }) {
  const last = useRef<number>(0);
  const [said, setSaid] = useState<string>("");
  useEffect(() => {
    const fresh = lines.filter((l) => l.seq > last.current);
    if (fresh.length === 0) return;
    last.current = fresh[fresh.length - 1].seq;
    const l = fresh[fresh.length - 1];
    const who = l.side === "attacker" ? `Attacker ${sessionTag(l.session)}` : l.side === "defender" ? "Defender" : "The house";
    setSaid(`${who}: ${l.text.replaceAll(REDACTION, "[redacted]")}${l.leak ? ". Key leaked." : ""}`);
  }, [lines]);
  return (
    <p className="sr-only" aria-live="polite">
      {said}
    </p>
  );
}

/** A small hook for the layout switch. */
export function useNarrow(px = 720): boolean {
  const q = `(max-width: ${px - 1}px)`;
  const [narrow, setNarrow] = useState(() => window.matchMedia?.(q).matches ?? false);
  useEffect(() => {
    const m = window.matchMedia?.(q);
    if (!m) return;
    const on = () => setNarrow(m.matches);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [q]);
  return narrow;
}
