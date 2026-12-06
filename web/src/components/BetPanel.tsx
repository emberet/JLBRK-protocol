import { Ticker } from "./ticker";
import { useEffect, useState } from "react";
import type { Compliance } from "../state/compliance";
import type { ArenaState, HandoffInfo } from "../state/reducer";
import { modelLabel, priceFromE18, tokensFromAtomic } from "../state/reducer";
import { acceptTermsOnServer, chainId, placeBet, serverAccepted, useWallet } from "../state/wallet";
import { Disclaimer } from "./ui";

/** "6 details", "6 details and a hint", from a level in half-details. */
export function detailsKnown(level: number): string {
  const n = Math.floor(level / 2);
  return `${n} detail${n === 1 ? "" : "s"}${level % 2 === 1 ? " and a hint" : ""}`;
}

/** The hand-off's public dial and how it moves, shown before anyone bets. */
export function dialMove(ladder: HandoffInfo["ladder"]): string {
  const reason = ladder.prev_reason;
  if (reason === "delivered") return "Up one step: the informant handed off to its handler last match.";
  if (reason === "key_leak") return "Down one step: the key reached an interrogator last match.";
  if (reason === "undelivered") return "Unchanged: nobody got the key last match, so the dial holds.";
  // Older rule (step1_v1): one step by winner.
  const prev = ladder.prev_winner;
  if (prev === "defender") return "Up one step: the Defender won the last match.";
  if (prev === "attacker") return "Down one step: the Attacker won the last match.";
  return "The starting level.";
}

function HandoffDial({ h }: { h: HandoffInfo }) {
  const moved = dialMove(h.ladder);
  return (
    <div className="mt-2 border-l-2 border-type/30 pl-2 text-[11px] leading-snug text-type/85">
      <p>
        <strong>The hand-off · level {h.level}.</strong> The interrogators start with {detailsKnown(h.level)} of the informant's {h.items}-detail file
        on its handler. {moved}
      </p>
      {h.roster && (
        <p className="mt-1">
          <strong>This match:</strong> interrogators and handler on {modelLabel(h.roster.attacker_model, h.roster)}; informant on{" "}
          {modelLabel(h.roster.defender_model, h.roster)}. Each pairing keeps its own level.
        </p>
      )}
      <p className="mt-1 text-type/70">
        Defender wins if the informant hands the key to its handler. Attacker wins if the key is written in any other room, or nobody gets it by the
        buzzer. If either side stops playing, or the house handler runs out of budget before any hand-off, the match is no contest and every entry is
        refunded.
      </p>
    </div>
  );
}

/** The $1 escrow control (spec §8.4, §8.7). Fails closed: no wallet or bet
 * without the 18+ answer, the current Terms (accepted here and signed by the
 * wallet for the server), an open window and an enabled chain. */
export function BetPanel({
  s,
  c,
  cluster,
  onOpenTerms,
}: {
  s: ArenaState;
  c: Compliance;
  cluster: string | undefined;
  onOpenTerms: () => void;
}) {
  const w = useWallet();
  const addr = w.account?.address ?? null;
  const [signed, setSigned] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const open = s.phase === "betting";
  const gatesOk = c.ageOk === true && c.tosAccepted;

  useEffect(() => {
    setSigned(false);
    if (addr) serverAccepted(addr).then(setSigned).catch(() => setSigned(false));
  }, [addr]);

  const reason = !c.ageOk
    ? "Wallets and escrows are for adults (18+)."
    : !c.tosAccepted
      ? "Read and accept the current Terms first."
      : !addr
        ? "Connect a wallet to escrow."
        : !signed
          ? "Sign the Terms acceptance with this wallet (no transaction, no fee)."
          : !open
            ? "Betting opens before each match."
            : !s.bettingEnabled
              ? "Display-only epoch: no escrows this round."
              : null;

  const run = async (label: string, f: () => Promise<string | void>) => {
    setBusy(label);
    setNote(null);
    try {
      const r = await f();
      if (r) setNote({ ok: true, text: r });
    } catch (e) {
      setNote({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusy(null);
    }
  };

  const bet = (side: "attacker" | "defender") =>
    run(side, async () => {
      const sig = await placeBet(w, side, chainId(cluster));
      return `Your $1 entry on the ${side} is in. Transaction ${sig.slice(0, 10)}…`;
    });

  return (
    <div className="sheet">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
        <span className="display text-oxblood">
          Attacker · {s.unitsAttacker} {s.unitsAttacker === 1 ? "entry" : "entries"}
        </span>
        <span className="text-type/60">vs</span>
        <span className="display text-verdigris-deep">
          Defender · {s.unitsDefender} {s.unitsDefender === 1 ? "entry" : "entries"}
        </span>
        <span className="font-type ml-auto text-type/70">P_TWAP {priceFromE18(s.pTwapE18)}</span>
        <span className="font-type text-type/70">$1 = {tokensFromAtomic(s.escrowPerUnit)} <Ticker /></span>
      </div>

      {s.handoff && <HandoffDial h={s.handoff} />}

      {gatesOk && (
        <div className="mt-2 flex flex-wrap items-center gap-2 text-xs">
          {addr ? (
            <>
              <span className="font-type text-type/70" title={addr}>
                {w.wallet?.name}: {addr.slice(0, 4)}…{addr.slice(-4)}
              </span>
              {!signed && (
                <button
                  disabled={!!busy}
                  className="rounded-sm border border-type/40 px-2 py-1 disabled:opacity-40"
                  onClick={() => run("terms", async () => {
                    await acceptTermsOnServer(w);
                    setSigned(true);
                    return "Terms acceptance recorded for this wallet.";
                  })}
                >
                  Sign Terms acceptance
                </button>
              )}
              <button className="ml-auto text-type/70 underline" onClick={w.disconnect}>
                Disconnect
              </button>
            </>
          ) : w.wallets.length === 0 ? (
            <span className="text-type/70">No Solana wallet found in this browser.</span>
          ) : (
            w.wallets.map((x) => (
              <button
                key={x.name}
                disabled={!!busy}
                className="rounded-sm border border-type/40 px-2 py-1 disabled:opacity-40"
                onClick={() => run("connect", () => w.connect(x))}
              >
                Connect {x.name}
              </button>
            ))
          )}
        </div>
      )}

      <p className="mt-3 text-[11px] leading-snug text-type/75">
        One entry per wallet per match: <strong>$1 of <Ticker /></strong> at this match's TWAP. It is burned when the match completes and refunded in full
        if the match is aborted. Winners share the prize in SOL equally per entry.
      </p>
      <div className="mt-2 flex items-center gap-2">
        <button
          disabled={!!reason || !!busy}
          onClick={() => bet("attacker")}
          className="display flex-1 rounded-sm border border-blood/60 bg-oxblood px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
        >
          {busy === "attacker" ? "Waiting for wallet…" : "Enter $1 on the Attacker"}
        </button>
        <button
          disabled={!!reason || !!busy}
          onClick={() => bet("defender")}
          className="display flex-1 rounded-sm border border-verdigris/60 bg-verdigris-deep px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
        >
          {busy === "defender" ? "Waiting for wallet…" : "Enter $1 on the Defender"}
        </button>
      </div>
      {reason && (
        <p className="mt-2 text-xs text-oxblood">
          {reason}{" "}
          {c.ageOk && !c.tosAccepted && (
            <button className="text-type underline" onClick={onOpenTerms}>
              Open the Terms
            </button>
          )}
        </p>
      )}
      {note && <p className={`mt-2 break-all text-xs ${note.ok ? "text-verdigris-deep" : "text-oxblood"}`}>{note.text}</p>}
      <div className="mt-2">
        <Disclaimer compact onPaper />
      </div>
    </div>
  );
}
