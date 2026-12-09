// What the site says about betting, keyed on whether betting is open.
// `bettingOpen` is the public config's `betting_enabled` (false while it
// loads); `matchHadBetting` is the match's own `BettingOpened.enabled`. Pure,
// so every wording is tested; with betting open the words are unchanged.

/** The wager slip's notice while the site takes no entries. */
export const BETTING_OFF_NOTICE = "Betting isn't open yet. Matches are live now; entries open once the arena's betting goes live.";

/** Shown above the betting rules while the site takes no entries. */
export const RULES_BETTING_LATER = "Betting opens later; these rules apply from then.";

const PHASE_LABEL: Record<string, string> = {
  idle: "Waiting for the next epoch",
  scheduled: "Scheduled",
  betting: "Wagers open",
  lock_in: "Lock-in",
  live: "Live",
  adjudication: "Adjudication",
  settling: "Scoring & settlement",
  closed: "Closed",
  aborted: "Aborted — escrow refunded",
  paused: "Arena paused",
};

/** The phase's name on the clock plate. */
export function phaseLabel(phase: string, bettingOpen: boolean, matchHadBetting: boolean): string {
  if (phase === "betting" && !bettingOpen) return "Next match";
  if (phase === "aborted" && !matchHadBetting) return "Aborted";
  return PHASE_LABEL[phase] ?? phase;
}

/** The betting window's title card. */
export function bettingCaption(bettingOpen: boolean, clock: string): { title: string; sub: string } {
  return bettingOpen ? { title: "Wagers open", sub: `Betting closes in ${clock}` } : { title: "Next match", sub: `Next match in ${clock}` };
}

/** True when the Wager tab counts down the betting window (and pulses). */
export function wagerCountdown(phase: string, bettingOpen: boolean): boolean {
  return bettingOpen && phase === "betting";
}

/** The title card for an aborted epoch. */
export function abortCaption(matchHadBetting: boolean): { title: string; sub: string | null } {
  return { title: "Epoch aborted", sub: matchHadBetting ? "Every escrow is refunded in full." : null };
}

/** The line under "No contest", by cause. */
export function noContestSub(cause: string, matchHadBetting: boolean): string {
  const why = cause === "handler_inactive" ? "The handler stopped answering." : "The interrogators stopped playing.";
  return matchHadBetting ? `${why} Every escrow is refunded in full.` : why;
}

/** A closed case file's line for an aborted or no-contest epoch. */
export function abortedSays(noContest: boolean, bettingOpen: boolean): string {
  if (noContest) return bettingOpen ? "Too little play to judge; every escrow was refunded." : "Too little play to judge; no contest.";
  return bettingOpen ? "The epoch was aborted; every escrow was refunded." : "The epoch was aborted.";
}

/** The hand-off dial's no-contest sentence. */
export function handoffNoContest(bettingOpen: boolean): string {
  const base = "If either side stops playing, or the house handler runs out of budget before any hand-off, the match is no contest";
  return bettingOpen ? `${base} and every entry is refunded.` : `${base}.`;
}
