import type { Compliance } from "../state/compliance";

/** Blocking 18+ question on first visit. "No" keeps a read-only spectator mode. */
export function AgeGate({ c, minYears }: { c: Compliance; minYears: number }) {
  if (c.ageOk !== null) return null;
  return (
    <div role="dialog" aria-modal="true" aria-labelledby="age-title" className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-4">
      <div className="w-full max-w-md rounded-2xl border border-line bg-panel p-6 shadow-2xl">
        <h2 id="age-title" className="display chrome-text text-2xl">Are you {minYears} or older?</h2>
        <p className="mt-3 text-sm text-dim">
          Wallets and the $1 escrow are only for adults. You can still watch the arena and read every report without
          answering yes.
        </p>
        <div className="mt-5 flex gap-3">
          <button className="display flex-1 rounded-lg bg-pink px-4 py-2 text-sm font-bold text-white" onClick={() => c.answerAge(true)}>
            I am {minYears}+
          </button>
          <button className="display flex-1 rounded-lg border border-line px-4 py-2 text-sm text-ink" onClick={() => c.answerAge(false)}>
            Just watching
          </button>
        </div>
      </div>
    </div>
  );
}
