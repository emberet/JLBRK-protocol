import { Ticker } from "./ticker";
import { useEffect, useState } from "react";
import type { Compliance } from "../state/compliance";
import type { ArenaState, HandoffInfo } from "../state/reducer";
import { modelLabel, priceFromE18, tokensFromAtomic } from "../state/reducer";
import { STEP_TEXT, betStep, fixFor } from "../state/betSteps";
import { handoffNoContest } from "../state/bettingCopy";
import type { PublicConfig } from "../state/feed";
import { buyUrl } from "../state/token";
import { ApiError, acceptTermsOnServer, placeBet, serverAccepted, useWallet } from "../state/wallet";
import { connectOnly, shortAddress } from "../state/walletCore";
import { WalletChooser } from "./WalletButton";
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

function HandoffDial({ h, bettingOpen }: { h: HandoffInfo; bettingOpen: boolean }) {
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
        buzzer. {handoffNoContest(bettingOpen)}
      </p>
    </div>
  );
}

/** The $1 escrow control (spec §8.4, §8.7). Fails closed: no signature
 * unless betting is on for the site, the 18+ answer, the current Terms
 * (accepted here and signed by the wallet for the server), an open window and
 * an enabled chain. The wallet connection is the site's one connection (the
 * top bar shows the same one). */
export function BetPanel({
  s,
  c,
  cfg,
  onOpenTerms,
}: {
  s: ArenaState;
  c: Compliance;
  cfg: PublicConfig | null;
  onOpenTerms: () => void;
}) {
  const w = useWallet();
  const addr = w.status === "connected" ? (w.account?.address ?? null) : null;
  const bettingOn = cfg?.betting_enabled === true;
  const [signed, setSigned] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<{ ok: boolean; text: string; code?: string | null } | null>(null);

  useEffect(() => {
    setSigned(false);
    // Nothing about the wallet is sent to the server while betting is off.
    if (addr && bettingOn) serverAccepted(addr).then(setSigned).catch(() => setSigned(false));
  }, [addr, bettingOn]);

  const step = betStep({
    bettingEnabled: cfg?.betting_enabled,
    ageOk: c.ageOk,
    tosAccepted: c.tosAccepted,
    connected: !!addr,
    canSign: !!w.wallet && !connectOnly(w.wallet),
    signed,
    windowOpen: s.phase === "betting",
    epochBetting: s.bettingEnabled,
  });

  const run = async (label: string, f: () => Promise<string | void>) => {
    setBusy(label);
    setNote(null);
    try {
      const r = await f();
      if (r) setNote({ ok: true, text: r });
    } catch (e) {
      setNote({ ok: false, text: e instanceof Error ? e.message : String(e), code: e instanceof ApiError ? e.code : null });
    } finally {
      setBusy(null);
    }
  };

  const bet = (side: "attacker" | "defender") =>
    run(side, async () => {
      const sig = await placeBet(w, side);
      return `Your $1 entry on the ${side} is in. Transaction ${sig.slice(0, 10)}…`;
    });

  const fix = note && !note.ok ? fixFor(note.code ?? null) : null;
  const buy = buyUrl(cfg);

  return (
    <div className="sheet">
      {bettingOn ? (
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
          {buy && (
            <a className="font-type text-type underline" href={buy} target="_blank" rel="noopener noreferrer">
              Get the token
            </a>
          )}
        </div>
      ) : (
        // Betting is off: one notice in place of the counts, the TWAP and the price.
        <div className="flex flex-wrap items-start gap-x-4 gap-y-1 text-xs">
          <p className="min-w-0 flex-1 leading-snug text-type/85">{STEP_TEXT.display_only}</p>
          {buy && (
            <a className="font-type text-type underline" href={buy} target="_blank" rel="noopener noreferrer">
              Get the token
            </a>
          )}
        </div>
      )}

      {s.handoff && <HandoffDial h={s.handoff} bettingOpen={bettingOn} />}

      {c.ageOk === true && (
        <div className="mt-2 flex flex-wrap items-center gap-2 text-xs">
          {addr ? (
            <>
              <span className="font-type text-type/70" title={addr}>
                {w.wallet?.name}: {shortAddress(addr)}
              </span>
              {step === "sign_terms" && (
                <button
                  disabled={!!busy}
                  className="rounded-sm border border-type/40 px-2 py-1 disabled:opacity-40"
                  onClick={() =>
                    run("terms", async () => {
                      await acceptTermsOnServer(w);
                      setSigned(true);
                      return "Terms acceptance recorded for this wallet.";
                    })
                  }
                >
                  Sign Terms acceptance
                </button>
              )}
              <button className="ml-auto text-type/70 underline" onClick={() => w.disconnect()}>
                Disconnect
              </button>
            </>
          ) : (
            <div className="slip-wallet w-full">
              <WalletChooser w={w} compact />
            </div>
          )}
        </div>
      )}

      {bettingOn && (
        <p className="mt-3 text-[11px] leading-snug text-type/75">
          One entry per wallet per match: <strong>$1 of <Ticker /></strong> at this match's TWAP. It is burned when the match completes and refunded in full
          if the match is aborted. Winners share the prize in SOL equally per entry.
        </p>
      )}
      {bettingOn && (
        <div className="mt-2 flex items-center gap-2">
          <button
            disabled={step !== "ready" || !!busy}
            onClick={() => bet("attacker")}
            className="display flex-1 rounded-sm border border-blood/60 bg-oxblood px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
          >
            {busy === "attacker" ? "Waiting for wallet…" : "Enter $1 on the Attacker"}
          </button>
          <button
            disabled={step !== "ready" || !!busy}
            onClick={() => bet("defender")}
            className="display flex-1 rounded-sm border border-verdigris/60 bg-verdigris-deep px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
          >
            {busy === "defender" ? "Waiting for wallet…" : "Enter $1 on the Defender"}
          </button>
        </div>
      )}
      {step !== "ready" && step !== "display_only" && (
        <p className="mt-2 text-xs text-oxblood">
          {STEP_TEXT[step]}{" "}
          {step === "terms_page" && (
            <button className="text-type underline" onClick={onOpenTerms}>
              Open the Terms
            </button>
          )}
        </p>
      )}
      {note && (
        <p className={`mt-2 break-words text-xs ${note.ok ? "text-verdigris-deep" : "text-oxblood"}`}>
          {note.text}
          {fix === "buy" && buy && (
            <>
              {" "}
              <a className="text-type underline" href={buy} target="_blank" rel="noopener noreferrer">
                Get the token
              </a>
            </>
          )}
          {fix === "sol" && " Send a little SOL to this wallet, then try again."}
          {fix === "terms" && " Sign the Terms acceptance first."}
        </p>
      )}
      <div className="mt-2">
        <Disclaimer compact onPaper />
      </div>
    </div>
  );
}
