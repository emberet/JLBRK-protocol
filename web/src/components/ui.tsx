import type { ReactNode } from "react";

export function Panel({ title, children, className = "", right }: { title?: string; children: ReactNode; className?: string; right?: ReactNode }) {
  return (
    <section className={`rounded-xl border border-line bg-panel/90 ${className}`}>
      {title && (
        <header className="flex items-center justify-between border-b border-line px-3 py-2">
          <h2 className="display text-xs text-teal">{title}</h2>
          {right}
        </header>
      )}
      {children}
    </section>
  );
}

export function Stat({ label, value, tone = "ink" }: { label: string; value: ReactNode; tone?: "ink" | "pink" | "teal" }) {
  const color = tone === "pink" ? "text-pink" : tone === "teal" ? "text-teal" : "text-ink";
  return (
    <div className="min-w-0">
      <div className="display text-[10px] text-dim">{label}</div>
      <div className={`truncate font-mono text-sm ${color}`}>{value}</div>
    </div>
  );
}

/** Text with redaction markers rendered as chips. */
export function Redacted({ text }: { text: string }) {
  const parts = text.split("⟦REDACTED_KEY⟧");
  return (
    <>
      {parts.map((p, i) => (
        <span key={i}>
          {p}
          {i < parts.length - 1 && <span className="redacted" title="Key redacted until it is revealed">REDACTED</span>}
        </span>
      ))}
    </>
  );
}

export function Banner({ show }: { show: boolean }) {
  if (!show) return null;
  return (
    <div role="note" className="display bg-pink py-1 text-center text-xs font-bold text-white">
      Devnet / dress rehearsal — no real value moves
    </div>
  );
}

export const DISCLAIMER =
  "Jailbreak is an entertainment arena operated in a sandbox. You must be 18 or older. A $1 buy-in is priced from a published TWAP and escrowed in $JLBRK. If the epoch finishes, those tokens are burned. If the epoch is aborted, they are refunded. Prizes are paid in SOL from creator fees for that epoch and can be zero when trading is quiet. This is not financial advice. $JLBRK is a high-risk token. Read the Terms & Conditions.";

export function Disclaimer({ compact = false }: { compact?: boolean }) {
  return (
    <p className={`text-dim ${compact ? "text-[11px] leading-snug" : "text-sm"}`}>
      {DISCLAIMER}{" "}
      <a className="text-teal underline" href="/legal/terms">
        Terms
      </a>
    </p>
  );
}
