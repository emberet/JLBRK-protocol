// The house rules as slides for the pull-down screen: a cover, then one slide
// per rule, with text wrapped to a fixed column width for a canvas texture.

import { BETTING_RULE_TITLES, RULE_ITEMS } from "./rules";

export interface Slide {
  /** 1-based, as in /rules/{n}. */
  index: number;
  title: string;
  lines: string[];
  /** A rule about entries, escrow or prizes. */
  betting?: boolean;
}

export const SLIDE_COLUMNS = 46;

/** Wrap `text` into lines of at most `cols` characters, breaking at spaces. */
export function wrap(text: string, cols = SLIDE_COLUMNS): string[] {
  const out: string[] = [];
  let line = "";
  for (const word of text.split(/\s+/).filter(Boolean)) {
    if (!line) line = word;
    else if (line.length + 1 + word.length <= cols) line += ` ${word}`;
    else {
      out.push(line);
      line = word;
    }
    while (line.length > cols) {
      out.push(line.slice(0, cols));
      line = line.slice(cols);
    }
  }
  if (line) out.push(line);
  return out;
}

export const SLIDES: Slide[] = [
  {
    index: 1,
    title: "House rules",
    lines: wrap("How a case is run, judged and paid. Every epoch, both sides. Use the arrows to go through the standing orders."),
  },
  ...RULE_ITEMS.map(([title, text], i) => ({
    index: i + 2,
    title: `${String(i + 1).padStart(2, "0")}. ${title}`,
    lines: wrap(text),
    betting: BETTING_RULE_TITLES.has(title),
  })),
];

export function clampSlide(n: number): number {
  if (!Number.isFinite(n)) return 1;
  return Math.min(SLIDES.length, Math.max(1, Math.round(n)));
}
