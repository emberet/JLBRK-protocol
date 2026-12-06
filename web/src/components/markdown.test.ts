import { describe, expect, it } from "vitest";
import { parseBlocks, parseInline, slugify } from "./markdown";
import { normalizePath, resolveDocLink } from "../pages/Source";

describe("markdown blocks", () => {
  it("reads headings, paragraphs, lists, code, quotes, rules and tables", () => {
    const md = [
      "# Title",
      "",
      "One paragraph",
      "over two lines.",
      "",
      "- first",
      "  continued",
      "  - nested",
      "- second",
      "",
      "3. three",
      "4. four",
      "",
      "```bash",
      "cargo test --workspace",
      "# not a heading",
      "```",
      "> quoted",
      "",
      "---",
      "",
      "| A | B |",
      "|---|:-:|",
      "| `a|b` | x \\| y |",
    ].join("\n");
    const b = parseBlocks(md);
    expect(b[0]).toEqual({ t: "h", level: 1, text: "Title", id: "title" });
    expect(b[1]).toEqual({ t: "p", text: "One paragraph over two lines." });
    expect(b[2]).toEqual({
      t: "list",
      ordered: false,
      start: 1,
      items: [
        { text: "first continued", depth: 0 },
        { text: "nested", depth: 1 },
        { text: "second", depth: 0 },
      ],
    });
    expect(b[3]).toMatchObject({ t: "list", ordered: true, start: 3 });
    expect(b[4]).toEqual({ t: "code", lang: "bash", text: "cargo test --workspace\n# not a heading" });
    expect(b[5]).toEqual({ t: "quote", text: "quoted" });
    expect(b[6]).toEqual({ t: "hr" });
    expect(b[7]).toEqual({ t: "table", head: ["A", "B"], rows: [["`a|b`", "x | y"]] });
  });

  it("ends a list item at an indented code block and keeps the numbering", () => {
    const b = parseBlocks("1. Download:\n\n   ```bash\n   curl -o a b\n   ```\n\n   More text.\n2. Verify.");
    expect(b.map((x) => x.t)).toEqual(["list", "code", "p", "list"]);
    expect(b[1]).toEqual({ t: "code", lang: "bash", text: "curl -o a b" });
    expect(b[3]).toMatchObject({ start: 2, items: [{ text: "Verify.", depth: 0 }] });
  });

  it("gives repeated headings distinct anchors", () => {
    const ids = parseBlocks("## Steps\n\n## Steps\n\n## 5b. Before the flip: things `ready` cannot check").map((x) => (x.t === "h" ? x.id : ""));
    expect(ids).toEqual(["steps", "steps-1", "5b-before-the-flip-things-ready-cannot-check"]);
    expect(slugify("Keys and money")).toBe("keys-and-money");
  });
});

describe("markdown inline", () => {
  it("reads code, links, bold and italics, and leaves snake_case alone", () => {
    expect(parseInline("run `verify-log` on **the [log](docs/verify.md)** and *check* fees.agents_bps")).toEqual([
      { t: "text", v: "run " },
      { t: "code", v: "verify-log" },
      { t: "text", v: " on " },
      { t: "b", v: [{ t: "text", v: "the " }, { t: "a", href: "docs/verify.md", v: [{ t: "text", v: "log" }] }] },
      { t: "text", v: " and " },
      { t: "i", v: [{ t: "text", v: "check" }] },
      { t: "text", v: " fees.agents_bps" },
    ]);
  });
  it("links bare URLs", () => {
    expect(parseInline("see https://jlbrk.com.")).toEqual([
      { t: "text", v: "see " },
      { t: "a", href: "https://jlbrk.com", v: [{ t: "text", v: "https://jlbrk.com" }] },
      { t: "text", v: "." },
    ]);
  });
});

describe("document links", () => {
  const docs = [
    { slug: "verify", path: "docs/verify.md" },
    { slug: "rules-for-builders", path: "AGENTS.md" },
    { slug: "methods", path: "docs/research/methods-and-limitations.md" },
  ];
  const repo = "https://github.com/emberet/JLBRK-protocol";
  it("opens published documents on the site and anything else on GitHub at the built commit", () => {
    expect(normalizePath("docs/research/../verify.md")).toBe("docs/verify.md");
    expect(resolveDocLink("../AGENTS.md", "docs/verify.md", docs, repo, "abc")).toEqual({ href: "/source/rules-for-builders", internal: true });
    expect(resolveDocLink("research/methods-and-limitations.md#limits", "docs/verify.md", docs, repo, "abc")).toEqual({
      href: "/source/methods#limits",
      internal: true,
    });
    expect(resolveDocLink("crates/jlbrk-pay/src/x402.rs", "README.md", docs, repo, "abc")).toEqual({
      href: `${repo}/blob/abc/crates/jlbrk-pay/src/x402.rs`,
      internal: false,
    });
    expect(resolveDocLink("docs/research/", "README.md", docs, repo, "main")).toEqual({ href: `${repo}/tree/main/docs/research`, internal: false });
    expect(resolveDocLink("#steps", "docs/verify.md", docs, repo, "abc")).toEqual({ href: "#steps", internal: false });
    expect(resolveDocLink("LICENSE", "README.md", docs, null, "abc")).toBeNull();
  });
});
