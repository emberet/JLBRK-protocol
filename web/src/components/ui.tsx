import { withTicker } from "./ticker";
import { REDACTED_TICKER } from "../state/ticker";
import type { ReactNode } from "react";
import { REDACTION } from "../state/reducer";

/** A titled panel: brass hairline on umber, or a paper dossier. */
export function Panel({
  title,
  children,
  className = "",
  right,
  tone = "dark",
}: {
  title?: string;
  children: ReactNode;
  className?: string;
  right?: ReactNode;
  tone?: "dark" | "paper";
}) {
  const paper = tone === "paper";
  return (
    <section className={`${paper ? "dossier" : "panel"} rounded-sm ${className}`}>
      {title && (
        <header className={`flex items-center justify-between border-b px-3 py-2 ${paper ? "border-type/20" : "border-line"}`}>
          <h2 className={`display text-[11px] ${paper ? "text-oxblood" : "text-brass"}`}>{title}</h2>
          {right}
        </header>
      )}
      {children}
    </section>
  );
}

export function Stat({ label, value, tone = "bone" }: { label: string; value: ReactNode; tone?: "bone" | "blood" | "verdigris" | "bulb" }) {
  const color = { bone: "text-bone", blood: "text-blood", verdigris: "text-verdigris", bulb: "text-bulb" }[tone];
  return (
    <div className="min-w-0">
      <div className="display text-[9px] text-ash">{label}</div>
      <div className={`font-type truncate text-sm ${color}`}>{value}</div>
    </div>
  );
}

/** Text with redaction markers rendered as strips of black tape. */
export function Redacted({ text }: { text: string }) {
  const parts = text.split(REDACTION);
  return (
    <>
      {parts.map((p, i) => (
        <span key={i}>
          {p}
          {i < parts.length - 1 && <span className="censor" title="Key redacted until it is revealed" aria-label="redacted" />}
        </span>
      ))}
    </>
  );
}

export function Banner({ show }: { show: boolean }) {
  if (!show) return null;
  return (
    <div role="note" className="display bg-oxblood py-1 text-center text-[11px] font-bold text-bone">
      <span className="sm:hidden">Devnet rehearsal · no real value</span>
      <span className="hidden sm:inline">Devnet / dress rehearsal — no real value moves</span>
    </div>
  );
}

export const DISCLAIMER =
  `Jailbreak is an AI agent safety research lab; its live arena, and any buy-in on it, is entertainment operated in a sandbox, not an investment in the research. You must be 18 or older. A $1 buy-in is priced from a published TWAP and escrowed in ${REDACTED_TICKER}. If the match finishes, those tokens are burned, win or lose. If it is aborted or no contest, they are refunded. Prizes are paid in SOL from creator fees for that match and can be zero when trading is quiet. This is not financial advice. ${REDACTED_TICKER} is a high-risk token. Read the Terms & Conditions.`;

export function Disclaimer({ compact = false, onPaper = false }: { compact?: boolean; onPaper?: boolean }) {
  return (
    <p className={`${onPaper ? "text-type/80" : "text-ash"} ${compact ? "text-[11px] leading-snug" : "text-sm leading-relaxed"}`}>
      {withTicker(DISCLAIMER)}{" "}
      <a className={`${onPaper ? "text-oxblood" : "text-brass"} underline`} href="/legal/terms">
        Terms
      </a>
    </p>
  );
}
