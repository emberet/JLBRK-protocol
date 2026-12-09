// The house rules as slides, beside the projector screen in the room; the
// full text is the HTML here (the screen shows the same slide).

import { CabinetHeading, Folder, Sheet } from "../components/caseFile";
import { RULES_BETTING_LATER } from "../state/bettingCopy";
import { SLIDES, clampSlide } from "../state/slides";

type Go = (path: string) => void;

/** The house rules as slides, with next and previous; the full text is the HTML here. */
export function RulesSlides({ slide, go, bettingOpen }: { slide: number; go: Go; bettingOpen: boolean }) {
  const n = clampSlide(slide);
  const sl = SLIDES[n - 1];
  const to = (k: number) => go(k <= 1 ? "/rules" : `/rules/${clampSlide(k)}`);
  return (
    <div>
      <CabinetHeading drawer="Projector · standing orders" title="House rules" />
      <Folder tab={`Slide ${n} of ${SLIDES.length}`} tabRight="On the screen" clip>
        <Sheet className="px-6 py-6">
          <h2 className="text-[13px] uppercase tracking-[0.14em] text-oxblood" aria-live="polite">
            {sl.title}
          </h2>
          {sl.betting && !bettingOpen && <p className="mt-2 text-[12px] italic text-type/75">{RULES_BETTING_LATER}</p>}
          <p className="mt-3 text-[15px] leading-relaxed">{sl.lines.join(" ")}</p>
          <div className="mt-6 flex items-center justify-between">
            <button className="btn-ghost rounded-sm px-3 py-1.5 text-xs" disabled={n <= 1} onClick={() => to(n - 1)}>
              ← Previous
            </button>
            <span className="text-[11px] text-type/60">
              {n} / {SLIDES.length}
            </span>
            <button className="btn-brass rounded-sm px-3 py-1.5 text-xs" disabled={n >= SLIDES.length} onClick={() => to(n + 1)}>
              Next →
            </button>
          </div>
        </Sheet>
      </Folder>
    </div>
  );
}
