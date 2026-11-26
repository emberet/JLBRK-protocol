import type { Compliance } from "../state/compliance";
import type { ArenaState } from "../state/reducer";
import { priceFromE18, tokensFromAtomic } from "../state/reducer";
import { Disclaimer } from "./ui";

/** The $1 escrow control (spec §8.4, §8.7). Fails closed: no wallet or bet
 * without the 18+ answer, the current Terms, an open window and an enabled
 * chain. Signing arrives with the devnet chain (Phase 5). */
export function BetPanel({ s, c, onOpenTerms }: { s: ArenaState; c: Compliance; onOpenTerms: () => void }) {
  const open = s.phase === "betting";
  const reason = !c.ageOk
    ? "Wallets and escrows are for adults (18+)."
    : !c.tosAccepted
      ? "Read and accept the current Terms first."
      : !open
        ? "Betting opens before each match."
        : !s.bettingEnabled
          ? "Display-only epoch: escrows open with the devnet chain."
          : null;
  return (
    <div className="rounded-xl border border-line bg-panel-2 p-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
        <span className="display text-pink">Attacker {s.unitsAttacker} units</span>
        <span className="text-dim">vs</span>
        <span className="display text-teal">Defender {s.unitsDefender} units</span>
        <span className="ml-auto font-mono text-dim">P_TWAP {priceFromE18(s.pTwapE18)}</span>
        <span className="font-mono text-dim">$1 = {tokensFromAtomic(s.escrowPerUnit)} $JLBRK</span>
      </div>
      <div className="mt-2 flex gap-2">
        <button disabled={!!reason} className="display flex-1 rounded-lg bg-pink px-3 py-2 text-xs font-bold text-white disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale">
          Escrow $1 on Attacker
        </button>
        <button disabled={!!reason} className="display flex-1 rounded-lg bg-teal px-3 py-2 text-xs font-bold text-night disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale">
          Escrow $1 on Defender
        </button>
      </div>
      {reason && (
        <p className="mt-2 text-xs text-sodium">
          {reason}{" "}
          {c.ageOk && !c.tosAccepted && (
            <button className="text-teal underline" onClick={onOpenTerms}>
              Open the Terms
            </button>
          )}
        </p>
      )}
      <div className="mt-2">
        <Disclaimer compact />
      </div>
    </div>
  );
}
