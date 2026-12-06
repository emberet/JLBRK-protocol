// Open source and transparency: the repository and license, the commit this
// server was built from, the architecture, how to verify a match yourself,
// and the repository's documents rendered in place (from /api/source and
// /api/docs/<slug>).

import { useEffect, useState } from "react";
import { CabinetHeading, Field, Folder, Sheet } from "../components/caseFile";
import { Markdown, type ResolvedLink } from "../components/markdown";
import { Ticker } from "../components/ticker";

export interface DocEntry {
  slug: string;
  path: string;
  title: string;
  group: string;
  summary: string;
}

export interface SourceInfo {
  repo_url: string | null;
  license: string;
  version: string;
  commit: { sha: string; uncommitted_changes: boolean; url: string | null } | null;
  docs: DocEntry[];
}

function Page({ children }: { children: React.ReactNode }) {
  return <div className="mx-auto w-full max-w-5xl px-4 py-10">{children}</div>;
}

/** Normalise a repository path: drop "./", resolve "..", no leading slash. */
export function normalizePath(p: string): string {
  const out: string[] = [];
  for (const part of p.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") out.pop();
    else out.push(part);
  }
  return out.join("/");
}

/**
 * Where a link inside a document goes: a published document opens on this
 * site, any other repository path opens on GitHub at the commit the server
 * was built from.
 */
export function resolveDocLink(href: string, fromPath: string, docs: Pick<DocEntry, "slug" | "path">[], repo: string | null, rev: string): ResolvedLink {
  const [rawPath, hash] = href.split("#", 2);
  const anchor = hash ? `#${hash}` : "";
  if (!rawPath) return { href: anchor || "#", internal: false };
  const dir = fromPath.includes("/") ? fromPath.slice(0, fromPath.lastIndexOf("/")) : "";
  const target = normalizePath(rawPath.startsWith("/") ? rawPath : `${dir}/${rawPath}`);
  const doc = docs.find((d) => d.path === target);
  if (doc) return { href: `/source/${doc.slug}${anchor}`, internal: true };
  if (!repo) return null;
  const kind = /\.[A-Za-z0-9]+$/.test(target) ? "blob" : "tree";
  return { href: `${repo}/${kind}/${rev}/${target}${anchor}`, internal: false };
}

function useSource(): SourceInfo | null | "error" {
  const [info, setInfo] = useState<SourceInfo | null | "error">(null);
  useEffect(() => {
    fetch("/api/source")
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then(setInfo)
      .catch(() => setInfo("error"));
  }, []);
  return info;
}

// ---------------------------------------------------------------- Architecture

function Box({ title, where, children, tone = "paper" }: { title: string; where?: string; children: React.ReactNode; tone?: "paper" | "ink" | "chain" }) {
  const tones = {
    paper: "border-type/30 bg-[#fbf3df]",
    ink: "border-oxblood/40 bg-[#f6e6cf]",
    chain: "border-[#5b7a8c]/50 bg-[#e9eef0]",
  };
  return (
    <div className={`rounded-sm border px-3 py-2 ${tones[tone]}`}>
      <div className="text-[13px] font-bold leading-tight">{title}</div>
      {where && <div className="font-type text-[10px] uppercase tracking-[0.08em] text-type/60">{where}</div>}
      <div className="mt-1 text-[12px] leading-snug text-type/85">{children}</div>
    </div>
  );
}

function Arrow({ label }: { label?: string }) {
  return (
    <div className="flex items-center justify-center gap-2 py-1 text-[11px] text-type/60" aria-hidden="true">
      <span className="text-[16px] leading-none">↕</span>
      {label && <span className="font-type uppercase tracking-[0.08em]">{label}</span>}
    </div>
  );
}

/** The components and how they connect (the long form is docs/architecture.md). */
export function ArchitectureDiagram() {
  return (
    <figure aria-label="Architecture diagram" className="grid gap-0">
      <Box title="Spectators" tone="paper">
        A browser, and optionally a Solana wallet for the $1 entry.
      </Box>
      <Arrow label="HTTPS · WebSocket" />
      <Box title="Web app" where="web/ · React, Three.js" tone="paper">
        The interrogation room, case files, records, research, rules and this page.
      </Box>
      <Arrow label="/api · /ws (redacted while a key is secret)" />
      <div className="rounded-sm border-2 border-type/40 p-2">
        <div className="mb-2 flex items-baseline justify-between gap-2 px-1">
          <span className="text-[13px] font-bold">The server</span>
          <span className="font-type text-[10px] uppercase tracking-[0.08em] text-type/60">crates/jlbrk-api · Rust</span>
        </div>
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
          <Box title="Arena engine" where="jlbrk-engine · agents · scoring" tone="ink">
            Schedules matches, runs the five-minute game, adjudicates with a fixed detector.
          </Box>
          <Box title="Event log" where="jlbrk-engine::log · jlbrk-store" tone="ink">
            Append-only and hash-chained in SQLite; the single point that redacts the key.
          </Box>
          <Box title="Reports and evolution" where="jlbrk-report · jlbrk-learn" tone="ink">
            Public reports with hashes; validated playbook edits between matches.
          </Box>
          <Box title="Model router" where="jlbrk-llm" tone="ink">
            Claude on the house key; open-weight hosts over OpenAI-compatible APIs.
          </Box>
          <Box title="Agent wallets" where="jlbrk-pay" tone="ink">
            One capped wallet per role pays open-model hosts with x402; topped up after each match.
          </Box>
          <Box title="Payouts and chain" where="jlbrk-payout · jlbrk-chain" tone="ink">
            Escrow, fee split and prizes; every transaction checked by a guard before signing.
          </Box>
        </div>
      </div>
      <Arrow />
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <Box title="Claude API" tone="paper">
          Combat, judging, reports and evolution, within metered budgets.
        </Box>
        <Box title="Open-weight hosts" tone="paper">
          Venice and other x402 sellers, paid per request in USDC.
        </Box>
        <Box title="Solana" where="programs/jlbrk-bets · chain-bridge" tone="chain">
          The bets program, <Ticker /> on pump.fun, Pyth prices, Jupiter swaps.
        </Box>
      </div>
      <div className="mt-3 grid gap-2 sm:grid-cols-2">
        <Box title="Operator CLI" where="crates/jlbrk-ctl" tone="paper">
          Checks, readiness, rehearsals, wallets, and <code>verify-log</code>, which anyone can run on a downloaded log.
        </Box>
        <Box title="Research agents" where="crates/jlbrk-research" tone="paper">
          Write and run analysis code in a macOS sandbox whose only exit is a metering proxy.
        </Box>
      </div>
    </figure>
  );
}

// ---------------------------------------------------------------- Pages

function DocIndex({ docs, go }: { docs: DocEntry[]; go: (p: string) => void }) {
  const groups: string[] = [];
  for (const d of docs) if (!groups.includes(d.group)) groups.push(d.group);
  return (
    <div className="grid grid-cols-1 gap-5 sm:grid-cols-2">
      {groups.map((g) => (
        <div key={g}>
          <h3 className="font-type text-[11px] uppercase tracking-[0.14em] text-type/60">{g}</h3>
          <ul className="mt-1 grid gap-2">
            {docs
              .filter((d) => d.group === g)
              .map((d) => (
                <li key={d.slug}>
                  <a
                    href={`/source/${d.slug}`}
                    className="text-[14px] font-bold text-oxblood underline"
                    onClick={(e) => {
                      e.preventDefault();
                      go(`/source/${d.slug}`);
                    }}
                  >
                    {d.title}
                  </a>
                  <p className="text-[12px] leading-snug text-type/75">{d.summary}</p>
                </li>
              ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

function Overview({ info, go }: { info: SourceInfo; go: (p: string) => void }) {
  const repo = info.repo_url;
  const rev = info.commit?.sha ?? "main";
  return (
    <>
      <Folder tab="The code" tabRight={info.license} clip>
        <Sheet ruled className="grid gap-1 text-[13px] leading-[26px]">
          <Field label="Repository">
            {repo ? (
              <a className="break-all underline" href={repo} target="_blank" rel="noreferrer noopener">
                {repo.replace(/^https:\/\//, "")}
              </a>
            ) : (
              "not set"
            )}
          </Field>
          <Field label="License">
            {repo ? (
              <a className="underline" href={`${repo}/blob/${rev}/LICENSE`} target="_blank" rel="noreferrer noopener">
                Apache License 2.0
              </a>
            ) : (
              "Apache License 2.0"
            )}{" "}
            · use, change and share it, including commercially
          </Field>
          <Field label="This server">
            {info.commit ? (
              <>
                version {info.version}, built from commit{" "}
                {info.commit.url ? (
                  <a className="font-type underline" href={info.commit.url} target="_blank" rel="noreferrer noopener">
                    {info.commit.sha.slice(0, 10)}
                  </a>
                ) : (
                  <span className="font-type">{info.commit.sha.slice(0, 10)}</span>
                )}
                {info.commit.uncommitted_changes && " plus changes not yet committed (a rehearsal build)"}
              </>
            ) : (
              `version ${info.version} (commit not recorded)`
            )}
          </Field>
        </Sheet>
        <Sheet className="mt-2 text-[14px] leading-relaxed">
          <p>
            Everything that runs this lab is public: the arena server, the agents&apos; prompts and how they evolve, the scoring, the on-chain program,
            the site, and the rules the builders follow. Every finished match&apos;s full event log can be downloaded and re-checked on your own machine,
            and every payment carries a Solana signature you can look up.
          </p>
        </Sheet>
      </Folder>

      <Folder tab="Architecture" tabRight="how the parts fit" className="mt-8">
        <Sheet>
          <ArchitectureDiagram />
          <p className="mt-4 text-[13px]">
            <a
              href="/source/architecture"
              className="text-oxblood underline"
              onClick={(e) => {
                e.preventDefault();
                go("/source/architecture");
              }}
            >
              Read the architecture
            </a>{" "}
            for how a match flows through these parts, what each key may sign, and where money moves.
          </p>
        </Sheet>
      </Folder>

      <Folder tab="Verify it yourself" tabRight="no trust needed" className="mt-8">
        <Sheet className="grid gap-3 text-[14px] leading-relaxed">
          <p>Every finished match has a downloadable event log: open any case file, or fetch it directly. Then check it with the public code:</p>
          <pre className="overflow-x-auto rounded-sm bg-[#1d1813] p-3 font-type text-[12px] leading-[1.45] text-[#efe3c8]">
            {`${repo ? `git clone ${repo}\ncd ${repo.split("/").pop()}\n` : ""}cargo build --release -p jlbrk-ctl
curl -o match.jsonl  ${location.origin}/api/epochs/<epoch_id>/log
curl -o report.json  ${location.origin}/api/reports/<epoch_id>
./target/release/jlbrk-ctl verify-log --file match.jsonl --report report.json`}
          </pre>
          <p>
            It re-checks the hash chain, the key commitment, the outcome and the dial, and that the published report describes exactly this log.{" "}
            <a
              href="/source/verify"
              className="text-oxblood underline"
              onClick={(e) => {
                e.preventDefault();
                go("/source/verify");
              }}
            >
              What it proves, and what it does not
            </a>
            .
          </p>
        </Sheet>
      </Folder>

      <Folder tab="Documents" tabRight={`${info.docs.length} from the repository`} className="mt-8">
        <Sheet>
          <DocIndex docs={info.docs} go={go} />
        </Sheet>
      </Folder>
    </>
  );
}

function DocView({ info, slug, go }: { info: SourceInfo; slug: string; go: (p: string) => void }) {
  const doc = info.docs.find((d) => d.slug === slug);
  const [text, setText] = useState<string | null>(null);
  useEffect(() => {
    if (!doc) return;
    setText(null);
    fetch(`/api/docs/${doc.slug}`)
      .then((r) => (r.ok ? r.text() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then(setText)
      .catch(() => setText("This document could not be loaded."));
  }, [doc]);
  useEffect(() => {
    if (text && location.hash) document.getElementById(decodeURIComponent(location.hash.slice(1)))?.scrollIntoView();
  }, [text]);
  if (!doc) {
    return <p className="text-sm text-ash">No published document is called “{slug}”.</p>;
  }
  const rev = info.commit?.sha ?? "main";
  const onGitHub = info.repo_url ? `${info.repo_url}/blob/${rev}/${doc.path}` : null;
  return (
    <Folder tab={doc.group} tabRight={doc.path} clip>
      <Sheet>
        <div className="mb-4 flex flex-wrap items-baseline justify-between gap-2 border-b border-type/15 pb-2 text-[12px]">
          <a
            href="/source"
            className="underline"
            onClick={(e) => {
              e.preventDefault();
              go("/source");
            }}
          >
            ← All documents
          </a>
          {onGitHub && (
            <a className="underline" href={onGitHub} target="_blank" rel="noreferrer noopener">
              View on GitHub
            </a>
          )}
        </div>
        {text === null ? (
          <p className="text-sm text-type/60">Loading…</p>
        ) : (
          <Markdown text={text} resolve={(h) => resolveDocLink(h, doc.path, info.docs, info.repo_url, rev)} onInternal={go} />
        )}
      </Sheet>
    </Folder>
  );
}

export function Source({ doc, go }: { doc: string | null; go: (p: string) => void }) {
  const info = useSource();
  return (
    <Page>
      <CabinetHeading
        drawer="The lab · open source"
        title={doc ? "Documents" : "Open source"}
        note="The code, the documents and every finished match's log are public, so anyone can check what this lab does."
      />
      {info === "error" && <p className="text-sm text-ash">The source record could not be loaded.</p>}
      {info && info !== "error" && (doc ? <DocView info={info} slug={doc} go={go} /> : <Overview info={info} go={go} />)}
    </Page>
  );
}
