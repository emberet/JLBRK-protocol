// The redacted ticker: a black bar after the "$", with "the token" for screen
// readers. There is no way to reveal it on the site.

import { Fragment, type ReactNode } from "react";
import { REDACTED_TICKER } from "../state/ticker";

export function Ticker() {
  return (
    <span className="redacted-ticker" title="Ticker withheld">
      <span aria-hidden="true">
        $<span className="redacted-bar" />
      </span>
      <span className="sr-only">the token</span>
    </span>
  );
}

/** Text with every redacted ticker drawn as the bar. */
export function withTicker(text: string): ReactNode {
  const parts = text.split(REDACTED_TICKER);
  if (parts.length === 1) return text;
  return parts.map((p, i) => (
    <Fragment key={i}>
      {p}
      {i < parts.length - 1 && <Ticker />}
    </Fragment>
  ));
}
