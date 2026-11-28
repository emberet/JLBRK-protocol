import type { Compliance } from "../state/compliance";
import { Folder, Sheet } from "./caseFile";

/** Blocking 18+ question on first visit. "No" keeps a read-only spectator mode. */
export function AgeGate({ c, minYears }: { c: Compliance; minYears: number }) {
  if (c.ageOk !== null) return null;
  return (
    <div role="dialog" aria-modal="true" aria-labelledby="age-title" className="fixed inset-0 z-50 flex items-center justify-center bg-black/85 p-4">
      <Folder tab="Visitor's slip" tabRight="Front desk" className="w-full max-w-md" clip>
        <Sheet className="px-6 py-7 text-center">
          <p className="text-[10px] uppercase tracking-[0.2em] text-type/60">Before you take a seat</p>
          <h2 id="age-title" className="display mt-3 text-3xl text-type">
            Are you {minYears} or older?
          </h2>
          <p className="mt-4 text-sm leading-relaxed text-type/80">
            Wallets and the $1 escrow are only for adults. You can still watch the arena and read every report without
            answering yes.
          </p>
          <div className="mt-6 flex gap-3">
            <button className="btn-brass display flex-1 rounded-sm px-4 py-2.5 text-xs font-bold" onClick={() => c.answerAge(true)}>
              I am {minYears}+
            </button>
            <button className="display flex-1 rounded-sm border border-type/50 px-4 py-2.5 text-xs text-type" onClick={() => c.answerAge(false)}>
              Just watching
            </button>
          </div>
        </Sheet>
      </Folder>
    </div>
  );
}
