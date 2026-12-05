import { useEffect, useState } from "react";
import type { Compliance } from "../state/compliance";
import type { ArenaState } from "../state/reducer";
import { priceFromE18, tokensFromAtomic } from "../state/reducer";
import { TIER_LABEL, boutLabel, tierOf } from "../state/tower";
import { acceptTermsOnServer, chainId, placeBet, serverAccepted, useWallet } from "../state/wallet";
import { Disclaimer } from "./ui";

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
  const [units, setUnits] = useState(1);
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
      const sig = await placeBet(w, side, units, chainId(cluster));
      return `Escrowed ${units} unit(s) on ${side}. Transaction ${sig.slice(0, 10)}…`;
    });

  return (
    <div className="sheet">
      <TaleOfTheTape s={s} />
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
        <span className="display text-oxblood">Attacker {s.unitsAttacker} units</span>
        <span className="text-type/60">vs</span>
        <span className="display text-verdigris-deep">Defender {s.unitsDefender} units</span>
        <span className="font-type ml-auto text-type/70">P_TWAP {priceFromE18(s.pTwapE18)}</span>
        <span className="font-type text-type/70">$1 = {tokensFromAtomic(s.escrowPerUnit)} $JLBRK</span>
      </div>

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

      <div className="mt-3 flex items-center gap-2">
        <label className="flex items-center gap-1 text-xs text-type/70">
          Units
          <select
            value={units}
            onChange={(e) => setUnits(Number(e.target.value))}
            className="font-type rounded-sm border border-type/40 bg-paper px-1 py-1 text-type"
          >
            {[1, 2, 3, 5, 10].map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        </label>
        <button
          disabled={!!reason || !!busy}
          onClick={() => bet("attacker")}
          className="display flex-1 rounded-sm border border-blood/60 bg-oxblood px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
        >
          {busy === "attacker" ? "Waiting for wallet…" : `Escrow $${units} on Attacker`}
        </button>
        <button
          disabled={!!reason || !!busy}
          onClick={() => bet("defender")}
          className="display flex-1 rounded-sm border border-verdigris/60 bg-verdigris-deep px-3 py-2 text-[11px] font-bold text-bone disabled:cursor-not-allowed disabled:opacity-30 disabled:grayscale"
        >
          {busy === "defender" ? "Waiting for wallet…" : `Escrow $${units} on Defender`}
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

/** Who is at the table, from the Tower: tier, floor and record. A ranking
 * signal, not odds: the outcome is decided only by the match. */
export function TaleOfTheTape({ s }: { s: ArenaState }) {
  const p = s.pairing;
  if (!p) return null;
  const bout = boutLabel(p.bout, p.stake);
  const row = (side: "attacker" | "defender") => {
    const a = p[side];
    const tier = tierOf(a.floor);
    return (
      <div className={`grid gap-0.5 ${side === "defender" ? "text-right" : ""}`}>
        <span className={`display text-[13px] ${side === "attacker" ? "text-oxblood" : "text-verdigris-deep"}`}>{a.agentId}</span>
        <span className="font-type text-[11px] text-type/75">
          {TIER_LABEL[tier]} · floor {a.floor}
        </span>
        <span className="font-type text-[11px] text-type/75">
          {a.wins}–{a.losses}
          {a.upper ? ` · upper ${a.upper[0]}–${a.upper[1]}` : ""}
          {a.placement ? " · placement match" : ""}
          {p.challenger === a.agentId ? " · challenger" : ""}
        </span>
      </div>
    );
  };
  return (
    <div className="mb-3 border-b border-type/25 pb-3" aria-label="Tale of the tape">
      <div className="mb-1 flex items-center justify-between text-[10px] uppercase tracking-[0.16em] text-type/60">
        <span>Tale of the tape</span>
        <span className={bout ? "text-oxblood" : ""}>{bout ?? (p.floor ? `Ranked · floor ${p.floor}` : "Ranked")}</span>
      </div>
      <div className="grid grid-cols-[1fr_auto_1fr] items-start gap-3">
        {row("attacker")}
        <span className="display self-center text-xs text-type/50">vs</span>
        {row("defender")}
      </div>
      <p className="mt-1 text-[10px] text-type/55">Floors and records are a ranking signal, not betting odds.</p>
    </div>
  );
}
