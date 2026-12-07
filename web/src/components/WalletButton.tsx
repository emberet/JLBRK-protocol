// "Connect wallet" in the top bar, on every page. Connecting shows the site
// the wallet's public address and nothing else; it needs only the 18+ answer.
// Signing (the Terms message, an entry) happens in the wager slip, one click
// and one wallet approval each, and never while betting is off.

import type { Wallet } from "@wallet-standard/base";
import { useEffect, useRef, useState } from "react";
import type { Compliance } from "../state/compliance";
import type { PublicConfig } from "../state/feed";
import { type WalletState, useWallet } from "../state/wallet";
import { connectOnly, networkName, onChain, shortAddress } from "../state/walletCore";
import { INSTALL_LINKS, blockedReason, deepLinks, here } from "../state/walletLinks";

/** The list of wallets to connect, shared by the top bar and the wager slip. */
export function WalletChooser({ w, compact = false }: { w: WalletState; compact?: boolean }) {
  const page = here();
  const blocked = blockedReason(page);
  const phone = page.platform !== "desktop";
  if (blocked) return <p className="wallet-note">{blocked}</p>;
  const busy = w.status === "connecting" || w.status === "restoring";
  return (
    <div className="wallet-chooser">
      {w.wallets.length > 0 && (
        <ul className="wallet-list">
          {w.wallets.map((x: Wallet) => (
            <li key={x.name}>
              <button type="button" className="wallet-option" disabled={busy} onClick={() => w.connect(x).catch(() => {})}>
                {x.icon && <img src={x.icon} alt="" width={18} height={18} />}
                <span className="wallet-name">{x.name}</span>
                {connectOnly(x) && <span className="wallet-tag">connect only</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
      {w.status === "connecting" && <p className="wallet-note">Approve the connection in your wallet…</p>}
      {w.status === "restoring" && <p className="wallet-note">Reconnecting…</p>}
      {w.wallets.length === 0 && !phone && (
        <div className="wallet-note">
          No Solana wallet found in this browser. Install one, then reload:
          <span className="wallet-links">
            {INSTALL_LINKS.map((l) => (
              <a key={l.name} href={l.href} target="_blank" rel="noreferrer noopener">
                {l.name}
              </a>
            ))}
          </span>
        </div>
      )}
      {phone && (
        <div className="wallet-note">
          {w.wallets.length === 0 ? "On a phone, open this page in your wallet app:" : "Or open this page in your wallet app:"}
          <span className="wallet-links">
            {deepLinks(page.url, page.ref).map((l) => (
              <a key={l.name} href={l.href} rel="noreferrer noopener">
                Open in {l.name}
              </a>
            ))}
          </span>
        </div>
      )}
      {w.error && <p className="wallet-error">{w.error}</p>}
      {!compact && <p className="wallet-fine">Connecting shares only your public address. Nothing moves without your approval in the wallet.</p>}
    </div>
  );
}

function Connected({ w, cfg }: { w: WalletState; cfg: PublicConfig | null }) {
  const [copied, setCopied] = useState(false);
  const addr = w.account?.address ?? "";
  const wallet = w.wallet;
  const wrongNet = wallet && !onChain(wallet, w.chain);
  return (
    <div className="wallet-chooser">
      <p className="wallet-who">
        {wallet?.icon && <img src={wallet.icon} alt="" width={18} height={18} />}
        <span>{wallet?.name}</span>
      </p>
      <p className="wallet-addr" title={addr}>
        {addr}
      </p>
      <div className="wallet-actions">
        <button
          type="button"
          onClick={() =>
            navigator.clipboard
              ?.writeText(addr)
              .then(() => {
                setCopied(true);
                setTimeout(() => setCopied(false), 1500);
              })
              .catch(() => {})
          }
        >
          {copied ? "Copied" : "Copy address"}
        </button>
        <button type="button" onClick={() => w.disconnect()}>
          Disconnect
        </button>
      </div>
      {wallet && connectOnly(wallet) && <p className="wallet-note">This wallet can connect but cannot sign an entry.</p>}
      {wrongNet && <p className="wallet-note">This wallet does not list {networkName(w.chain)}. Switch it to {networkName(w.chain)} before entering.</p>}
      <p className="wallet-fine">
        {cfg?.betting_enabled
          ? "Each signature (the Terms, an entry) is its own click and its own approval in your wallet."
          : "Display-only site: this site will not ask your wallet to sign anything."}
      </p>
    </div>
  );
}

export function WalletButton({ cfg, c, narrow }: { cfg: PublicConfig | null; c: Compliance; narrow: boolean }) {
  const w = useWallet();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const minYears = cfg?.age_gate_min_years ?? 18;

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  // Close the panel once a connection is made from it.
  const connected = w.status === "connected";
  const was = useRef(connected);
  useEffect(() => {
    if (connected && !was.current) setOpen(false);
    was.current = connected;
  }, [connected]);

  const label = connected && w.account ? shortAddress(w.account.address) : narrow ? "Wallet" : "Connect wallet";
  return (
    <div ref={box} className={`wallet-menu relative mb-2 shrink-0 self-center ${narrow ? "" : "ml-auto"}`}>
      <button
        type="button"
        className={`wallet-button ${connected ? "is-on" : ""}`}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => setOpen((o) => !o)}
        title={connected ? w.account?.address : "Connect a Solana wallet"}
      >
        {connected && <span className="wallet-dot" aria-hidden />}
        {label}
      </button>
      {open && (
        <div role="dialog" aria-label="Wallet" className="wallet-panel">
          {c.ageOk === true ? (
            connected ? (
              <Connected w={w} cfg={cfg} />
            ) : (
              <WalletChooser w={w} />
            )
          ) : c.ageOk === false ? (
            <p className="wallet-note">Wallets are for adults ({minYears}+). You can still watch and read every report.</p>
          ) : (
            <div className="wallet-chooser">
              <p className="wallet-note">Connecting a wallet is for adults. Are you {minYears} or older?</p>
              <div className="wallet-actions">
                <button type="button" onClick={() => c.answerAge(true)}>
                  I am {minYears}+
                </button>
                <button type="button" onClick={() => c.answerAge(false)}>
                  Just watching
                </button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
