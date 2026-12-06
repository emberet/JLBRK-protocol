// The house style for everything off the stage: manila folders, typed
// sheets, rubber stamps. Purely presentational.

import { type ReactNode, useEffect, useRef, useState } from "react";

/** A manila folder with a typed tab. */
export function Folder({
  tab,
  tabRight,
  children,
  className = "",
  clip = false,
}: {
  tab: ReactNode;
  tabRight?: ReactNode;
  children: ReactNode;
  className?: string;
  clip?: boolean;
}) {
  // A tab that does not fit is cut with an ellipsis; its full text stays in the tooltip.
  const plain = (n: ReactNode) => (typeof n === "string" || typeof n === "number" ? String(n) : "");
  const title = [plain(tab), plain(tabRight)].filter(Boolean).join(" · ") || undefined;
  return (
    <section className={`folder ${className}`}>
      <div className="folder-tab font-type" title={title}>
        <span>{tab}</span>
        {tabRight && <span className="folder-tab-right">{tabRight}</span>}
      </div>
      {clip && <span className="paperclip" aria-hidden="true" />}
      {children}
    </section>
  );
}

/** A typed sheet of paper inside a folder. */
export function Sheet({ children, className = "", ruled = false }: { children: ReactNode; className?: string; ruled?: boolean }) {
  return <div className={`sheet ${ruled ? "sheet-ruled" : ""} ${className}`}>{children}</div>;
}

export type Ink = "red" | "green" | "blue" | "black";

/** A rubber stamp. Decorative unless `label` gives it a meaning to read out. */
export function Stamp({ children, ink = "red", tilt = -8, className = "", label }: { children: ReactNode; ink?: Ink; tilt?: number; className?: string; label?: string }) {
  return (
    <span className={`ink-stamp ink-${ink} ${className}`} style={{ transform: `rotate(${tilt}deg)` }} aria-label={label} role={label ? "img" : undefined}>
      {children}
    </span>
  );
}

/** "LABEL: value" on a typed form, with a dotted rule. */
export function Field({ label, children, wide = false }: { label: string; children: ReactNode; wide?: boolean }) {
  return (
    <div className={`field ${wide ? "field-wide" : ""}`}>
      <span className="field-label">{label}</span>
      <span className="field-value">{children}</span>
    </div>
  );
}

/** The page heading for a drawer of the filing cabinet. */
export function CabinetHeading({ drawer, title, note }: { drawer: string; title: string; note?: ReactNode }) {
  return (
    <header className="mb-6 sm:mb-8">
      <p className="cabinet-label font-type">{drawer}</p>
      <h1 className="font-type mt-3 text-[1.75rem] uppercase leading-tight tracking-[0.1em] text-paper sm:text-5xl sm:tracking-[0.18em]">{title}</h1>
      {note && <div className="mt-3 text-sm text-ash">{note}</div>}
    </header>
  );
}

/** The character's booking photo, taken once it scrolls into view. The
 * portrait code (and three.js) loads only when a mugshot needs it. */
function usePortrait(url: string | null | undefined, el: React.RefObject<HTMLElement | null>): string | null {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    setSrc(null);
    const node = el.current;
    if (!url || !node) return;
    let live = true;
    const go = () =>
      import("../scene/mascot/portrait")
        .then((m) => m.portrait(url))
        .then((s) => live && setSrc(s))
        .catch(() => undefined);
    if (typeof IntersectionObserver === "undefined") {
      void go();
      return () => {
        live = false;
      };
    }
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          void go();
        }
      },
      { rootMargin: "200px" },
    );
    io.observe(node);
    return () => {
      live = false;
      io.disconnect();
    };
  }, [url, el]);
  return src;
}

/** A mugshot: height chart, the character's booking photo (a silhouette
 * until it is taken), and a placard. */
export function Mugshot({ name, id, side, url }: { name: string; id: string; side: "attacker" | "defender" | string; url?: string | null }) {
  const ref = useRef<HTMLDivElement>(null);
  const src = usePortrait(url, ref);
  return (
    <div ref={ref} className={`mugshot ${side === "attacker" ? "mugshot-side-attacker" : "mugshot-side-defender"}`} aria-hidden="true">
      {src ? (
        <img className="mugshot-photo" src={src} alt="" width={240} height={300} />
      ) : (
        <div className={`mugshot-figure ${side === "attacker" ? "mugshot-attacker" : "mugshot-defender"}`} />
      )}
      <div className="mugshot-placard font-type" title={`${name} · ${id}`}>
        <span>{name}</span>
        <span>{id}</span>
      </div>
    </div>
  );
}

/** A small paper slip with a manila tab: the HUD's clock, title and name tags. */
export function Slip({ tab, children, className = "", align = "left", tilt = 0 }: { tab: ReactNode; children: ReactNode; className?: string; align?: "left" | "right"; tilt?: number }) {
  return (
    <div className={`slip ${align === "right" ? "slip-right text-right" : ""} ${className}`} style={tilt ? { transform: `rotate(${tilt}deg)` } : undefined}>
      <div className="slip-tab font-type" title={typeof tab === "string" ? tab : undefined}>
        {tab}
      </div>
      <div className="slip-body">{children}</div>
    </div>
  );
}

/** A typed memo headed by a rubber stamp: the stage's title cards. */
export function Memo({ stamp, ink = "black", children, className = "" }: { stamp: ReactNode; ink?: Ink; children?: ReactNode; className?: string }) {
  return (
    <div className={`memo font-type ${className}`}>
      <Stamp ink={ink} tilt={-3} className="memo-stamp">
        {stamp}
      </Stamp>
      {children && <div className="memo-body">{children}</div>}
    </div>
  );
}

export const caseNo =(n: number | null | undefined) => (n == null ? "#----" : `#${String(n).padStart(4, "0")}`);
