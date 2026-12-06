// A small Markdown renderer for the repository's own documents: headings,
// paragraphs, lists, block quotes, fenced code, tables, rules, and inline
// code, bold, italics and links. It builds React elements only (never raw
// HTML), and a link is followed only if it is http(s), an in-page anchor or a
// path the caller resolves.

import type { ReactNode } from "react";

export type Block =
  | { t: "h"; level: number; text: string; id: string }
  | { t: "p"; text: string }
  | { t: "list"; ordered: boolean; start: number; items: { text: string; depth: number }[] }
  | { t: "code"; lang: string; text: string }
  | { t: "quote"; text: string }
  | { t: "table"; head: string[]; rows: string[][] }
  | { t: "hr" };

export type Inline =
  | { t: "text"; v: string }
  | { t: "code"; v: string }
  | { t: "b"; v: Inline[] }
  | { t: "i"; v: Inline[] }
  | { t: "a"; href: string; v: Inline[] };

/** GitHub-style heading anchor: lower case, punctuation dropped, spaces to dashes. */
export function slugify(s: string): string {
  return s
    .toLowerCase()
    .replace(/[`*_[\]()]/g, "")
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .trim()
    .replace(/\s/g, "-");
}

const LIST = /^(\s*)([-*+]|(\d+)[.)])\s+(.*)$/;
const TABLE_SEP = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

function cells(line: string): string[] {
  const t = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  const out: string[] = [];
  let cur = "";
  let code = false;
  for (let i = 0; i < t.length; i++) {
    const ch = t[i];
    if (ch === "\\" && t[i + 1] === "|") {
      cur += "|";
      i++;
    } else if (ch === "`") {
      code = !code;
      cur += ch;
    } else if (ch === "|" && !code) {
      out.push(cur.trim());
      cur = "";
    } else cur += ch;
  }
  out.push(cur.trim());
  return out;
}

export function parseBlocks(md: string): Block[] {
  const lines = md.replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  const ids = new Map<string, number>();
  let i = 0;
  const blank = (l: string) => l.trim() === "";
  const startsBlock = (l: string) =>
    /^\s*(#{1,6})\s/.test(l) || /^\s*```/.test(l) || /^\s*>/.test(l) || LIST.test(l) || /^\s*(---+|\*\*\*+)\s*$/.test(l) || /^\s*\|/.test(l);
  while (i < lines.length) {
    const line = lines[i];
    if (blank(line)) {
      i++;
      continue;
    }
    const fence = /^(\s*)```\s*([\w+-]*)/.exec(line);
    if (fence) {
      // A fence inside a list item is indented: drop that indentation.
      const indent = new RegExp(`^ {0,${fence[1].length}}`);
      const body: string[] = [];
      i++;
      while (i < lines.length && !/^\s*```/.test(lines[i])) body.push(lines[i++].replace(indent, ""));
      i++;
      out.push({ t: "code", lang: fence[2] ?? "", text: body.join("\n") });
      continue;
    }
    const h = /^\s*(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (h) {
      const base = slugify(h[2]);
      const n = ids.get(base) ?? 0;
      ids.set(base, n + 1);
      out.push({ t: "h", level: h[1].length, text: h[2], id: n ? `${base}-${n}` : base });
      i++;
      continue;
    }
    if (/^\s*(---+|\*\*\*+)\s*$/.test(line)) {
      out.push({ t: "hr" });
      i++;
      continue;
    }
    if (/^\s*\|/.test(line) && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1])) {
      const head = cells(line);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && /^\s*\|/.test(lines[i])) rows.push(cells(lines[i++]));
      out.push({ t: "table", head, rows });
      continue;
    }
    if (/^\s*>/.test(line)) {
      const body: string[] = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) body.push(lines[i++].replace(/^\s*>\s?/, ""));
      out.push({ t: "quote", text: body.join(" ") });
      continue;
    }
    const first = LIST.exec(line);
    if (first) {
      const ordered = first[3] !== undefined;
      const start = ordered ? Number(first[3]) : 1;
      const base = first[1].length;
      const items: { text: string; depth: number }[] = [];
      while (i < lines.length) {
        const l = lines[i];
        // A code block ends the item (it renders as its own block).
        if (/^\s*```/.test(l)) break;
        const m = LIST.exec(l);
        // A top-level item of the other kind starts a new list.
        if (m && m[1].length <= base && (m[3] !== undefined) !== ordered) break;
        if (m) {
          items.push({ text: m[4], depth: Math.max(0, Math.floor((m[1].length - base) / 2)) });
          i++;
        } else if (!blank(l) && /^\s+/.test(l) && items.length) {
          items[items.length - 1].text += ` ${l.trim()}`;
          i++;
        } else if (blank(l) && i + 1 < lines.length && (LIST.exec(lines[i + 1]) || /^\s{2,}\S/.test(lines[i + 1]))) {
          i++;
        } else break;
      }
      out.push({ t: "list", ordered, start, items });
      continue;
    }
    const body: string[] = [];
    while (i < lines.length && !blank(lines[i]) && !(body.length && startsBlock(lines[i]))) body.push(lines[i++].trim());
    out.push({ t: "p", text: body.join(" ") });
  }
  return out;
}

export function parseInline(s: string): Inline[] {
  const out: Inline[] = [];
  let text = "";
  const flush = () => {
    if (text) out.push({ t: "text", v: text });
    text = "";
  };
  let i = 0;
  while (i < s.length) {
    const rest = s.slice(i);
    if (rest[0] === "\\" && rest.length > 1 && /[\\`*_[\]()#|]/.test(rest[1])) {
      text += rest[1];
      i += 2;
      continue;
    }
    const code = /^(`+)([\s\S]*?[^`])\1(?!`)/.exec(rest);
    if (code) {
      flush();
      out.push({ t: "code", v: code[2].trim() });
      i += code[0].length;
      continue;
    }
    const link = /^\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/.exec(rest);
    if (link) {
      flush();
      out.push({ t: "a", href: link[2], v: parseInline(link[1]) });
      i += link[0].length;
      continue;
    }
    const bold = /^(\*\*|__)(?=\S)([\s\S]*?\S)\1/.exec(rest);
    if (bold) {
      flush();
      out.push({ t: "b", v: parseInline(bold[2]) });
      i += bold[0].length;
      continue;
    }
    const prev = i === 0 ? " " : s[i - 1];
    const em = /^([*_])(?=\S)([\s\S]*?\S)\1(?![\w*])/.exec(rest);
    if (em && (em[1] === "*" || !/\w/.test(prev))) {
      flush();
      out.push({ t: "i", v: parseInline(em[2]) });
      i += em[0].length;
      continue;
    }
    const url = /^https?:\/\/[^\s<>()]+[^\s<>().,;:!?'"]/.exec(rest);
    if (url && !/\w/.test(prev)) {
      flush();
      out.push({ t: "a", href: url[0], v: [{ t: "text", v: url[0] }] });
      i += url[0].length;
      continue;
    }
    text += rest[0];
    i++;
  }
  flush();
  return out;
}

/** Where a link goes: an internal route (handled by the app), an external URL, or nothing. */
export type ResolvedLink = { href: string; internal: boolean } | null;

export interface MarkdownProps {
  text: string;
  /** Resolve a relative link (a repository path); absolute http(s) links are kept. */
  resolve?: (href: string) => ResolvedLink;
  onInternal?: (href: string) => void;
}

function safe(href: string, resolve?: (h: string) => ResolvedLink): ResolvedLink {
  if (/^https?:\/\//i.test(href)) return { href, internal: false };
  if (href.startsWith("#")) return { href, internal: false };
  if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return null; // javascript:, data:, mailto: …
  return resolve ? resolve(href) : null;
}

function Inlines({ nodes, p }: { nodes: Inline[]; p: MarkdownProps }): ReactNode {
  return nodes.map((n, k) => {
    switch (n.t) {
      case "text":
        return n.v;
      case "code":
        return (
          <code key={k} className="rounded-sm bg-type/10 px-1 font-type text-[0.92em]">
            {n.v}
          </code>
        );
      case "b":
        return (
          <strong key={k}>
            <Inlines nodes={n.v} p={p} />
          </strong>
        );
      case "i":
        return (
          <em key={k}>
            <Inlines nodes={n.v} p={p} />
          </em>
        );
      case "a": {
        const r = safe(n.href, p.resolve);
        if (!r) return <Inlines key={k} nodes={n.v} p={p} />;
        const external = /^https?:\/\//i.test(r.href);
        return (
          <a
            key={k}
            className="text-oxblood underline"
            href={r.href}
            {...(external ? { target: "_blank", rel: "noreferrer noopener" } : {})}
            onClick={
              r.internal && p.onInternal
                ? (e) => {
                    e.preventDefault();
                    p.onInternal?.(r.href);
                  }
                : undefined
            }
          >
            <Inlines nodes={n.v} p={p} />
          </a>
        );
      }
    }
  });
}

const H_CLASS = ["", "text-[22px]", "text-[18px]", "text-[16px]", "text-[15px]", "text-[14px]", "text-[14px]"];

export function Markdown(p: MarkdownProps) {
  const blocks = parseBlocks(p.text);
  const ins = (s: string) => <Inlines nodes={parseInline(s)} p={p} />;
  return (
    <div className="md grid gap-3 text-[14px] leading-relaxed">
      {blocks.map((b, k) => {
        switch (b.t) {
          case "h": {
            const Tag = `h${Math.min(b.level + 1, 6)}` as "h2";
            return (
              <Tag key={k} id={b.id} className={`${H_CLASS[b.level]} mt-3 scroll-mt-20 font-bold leading-snug`}>
                {ins(b.text)}
              </Tag>
            );
          }
          case "p":
            return <p key={k}>{ins(b.text)}</p>;
          case "hr":
            return <hr key={k} className="border-type/20" />;
          case "quote":
            return (
              <blockquote key={k} className="border-l-2 border-type/30 pl-3 text-type/80">
                {ins(b.text)}
              </blockquote>
            );
          case "code":
            return (
              <pre key={k} className="overflow-x-auto rounded-sm bg-[#1d1813] p-3 font-type text-[12px] leading-[1.45] text-[#efe3c8]" aria-label={b.lang ? `${b.lang} code` : "code"}>
                <code>{b.text}</code>
              </pre>
            );
          case "table":
            return (
              <div key={k} className="overflow-x-auto">
                <table className="w-full text-left text-[13px]">
                  <thead className="text-[11px] uppercase tracking-[0.1em] text-type/60">
                    <tr>
                      {b.head.map((c, j) => (
                        <th key={j} className="py-1 pr-3 align-bottom">
                          {ins(c)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {b.rows.map((r, ri) => (
                      <tr key={ri} className="border-t border-type/15 align-top">
                        {r.map((c, j) => (
                          <td key={j} className="py-1 pr-3">
                            {ins(c)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "list": {
            const items = b.items.map((it, j) => (
              <li key={j} style={{ marginLeft: `${it.depth * 1.25}rem` }}>
                {ins(it.text)}
              </li>
            ));
            return b.ordered ? (
              <ol key={k} start={b.start} className="list-decimal grid gap-1 pl-6">
                {items}
              </ol>
            ) : (
              <ul key={k} className="list-disc grid gap-1 pl-6">
                {items}
              </ul>
            );
          }
        }
      })}
    </div>
  );
}
