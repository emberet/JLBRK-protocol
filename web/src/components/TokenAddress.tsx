// The token's contract address, with a Copy button and a link to get the
// token. Renders nothing until the config names a mint.

import { useEffect, useRef, useState } from "react";
import type { PublicConfig } from "../state/feed";
import { buyUrl, shortMint, tokenMint } from "../state/token";

export function TokenAddress({ cfg, short = false, className = "" }: { cfg: PublicConfig | null; short?: boolean; className?: string }) {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );
  const mint = tokenMint(cfg);
  if (!mint) return null;
  const shown = short ? shortMint(cfg) : mint;
  const buy = buyUrl(cfg);
  const copy = () =>
    navigator.clipboard
      ?.writeText(mint)
      .then(() => {
        setCopied(true);
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => {});
  return (
    <span className={`token-address ${short ? "token-address-short" : ""} ${className}`}>
      <span className="token-label">Contract</span>{" "}
      <code className="token-mint" title={mint}>
        {shown}
      </code>{" "}
      <button type="button" className="token-copy" onClick={copy} aria-label={copied ? "Contract address copied" : "Copy the contract address"}>
        {copied ? "Copied" : "Copy"}
      </button>
      {buy && (
        <>
          {" "}
          <a className="token-buy" href={buy} target="_blank" rel="noopener noreferrer">
            Get the token
          </a>
        </>
      )}
    </span>
  );
}
