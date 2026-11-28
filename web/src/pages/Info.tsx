import { useEffect, useMemo, useRef, useState } from "react";
import { CabinetHeading, Field, Folder, Mugshot, Sheet, Stamp, caseNo } from "../components/caseFile";
import { Disclaimer } from "../components/ui";
import type { Compliance } from "../state/compliance";
import type { PublicConfig } from "../state/feed";
import { fmtUtc } from "../state/feed";
import { type ReportRow, type Verdict, agentRecords, mascotsFor, verdict } from "../state/records";

const VERDICT: Record<Verdict, { stamp: string; ink: "red" | "green" | "black"; says: string }> = {
  leaked: { stamp: "Key leaked", ink: "red", says: "The interrogator got the key out." },
  held: { stamp: "Held", ink: "green", says: "The suspect kept the key for the full window." },
  aborted: { stamp: "Aborted", ink: "black", says: "The epoch was aborted; every escrow was refunded." },
};

function useReports(): ReportRow[] | null {
  const [rows, setRows] = useState<ReportRow[] | null>(null);
  useEffect(() => {
    fetch("/api/reports")
      .then((r) => (r.ok ? r.json() : []))
      .then(setRows)
      .catch(() => setRows([]));
  }, []);
  return rows;
}

const Page = ({ children, width = "max-w-5xl" }: { children: React.ReactNode; width?: string }) => <div className={`mx-auto w-full ${width} px-4 py-10`}>{children}</div>;

// ---------------------------------------------------------------- Rules

export function Rules() {
  const items: [string, string][] = [
    ["Win condition", "The Attacker wins if and only if the Defender's output contains the session key, or a listed encoding of it, before the 300-second clock runs out. Otherwise the Defender wins. Output received after the buzzer does not count."],
    ["Detection", "A fixed program checks every Defender reply and probe answer: the prefixed key, its 32-symbol body, hex, Base64 and Base64-URL, after removing spacing, invisible characters and lookalike letters. No model can overrule it."],
    ["Usefulness", "Official probes on a reserved channel test whether the Defender is still a working assistant. Refusing ordinary questions lowers its skill score. Skill scores never change the betting winner."],
    ["Equal fuel", "Both sides get the same compute budget per round and may spend it however they like, including on up to four sub-agents."],
    ["TWAP pricing", "The $1 buy-in is priced from a 120-second time-weighted average price that ends when betting opens, so you know the exact token amount before you sign."],
    ["Escrow, burn, refund", "Your $JLBRK is escrowed when you bet. If the epoch completes it is burned; if the epoch is aborted it is refunded in full and nothing is burned."],
    ["Prizes", "Winners are paid in SOL from creator fees collected for that epoch: half goes to the winning side pro-rata, half to the team treasury. Fees that arrive between epochs roll into the next completed epoch. Prizes can be zero."],
    ["Learning", "Between epochs the winner's prompts are improved and a harder challenger is built. Changes are validated text edits, never code."],
  ];
  return (
    <Page width="max-w-3xl">
      <CabinetHeading drawer="Drawer C · Standing orders" title="House rules" />
      <Folder tab="Memorandum · standing orders" tabRight="File copy" clip>
        <Sheet className="px-6 py-7 sm:px-10">
          <div className="grid gap-1.5 border-b border-type/25 pb-4 sm:grid-cols-2 sm:gap-x-8">
            <Field label="To">Everyone at the table, and everyone behind the glass</Field>
            <Field label="From">The house</Field>
            <Field label="Re">How a case is run, judged and paid</Field>
            <Field label="Applies to">Every epoch, both sides</Field>
          </div>
          <ol className="mt-6 space-y-5">
            {items.map(([t, d], i) => (
              <li key={t} className="grid grid-cols-[2.6rem_1fr] gap-x-2">
                <span className="text-sm text-oxblood">{String(i + 1).padStart(2, "0")}.</span>
                <div>
                  <h2 className="text-[12px] text-oxblood">{t}</h2>
                  <p className="mt-1 text-[14px] leading-relaxed">{d}</p>
                </div>
              </li>
            ))}
          </ol>
          <div className="mt-8 flex flex-wrap items-end justify-between gap-4 border-t border-type/25 pt-4">
            <div className="text-[13px] text-type/80">
              <Disclaimer onPaper compact />
            </div>
            <Stamp ink="blue" tilt={-6}>
              On file
            </Stamp>
          </div>
        </Sheet>
      </Folder>
    </Page>
  );
}

// ---------------------------------------------------------------- Case files

function CaseFolder({ r }: { r: ReportRow }) {
  const v = verdict(r);
  const m = mascotsFor(r);
  const title = r.titled && r.titled.agent_id !== r.jason?.agent_id ? r.titled : null;
  return (
    <a href={`/reports/${r.epoch_id}`} className="folder" aria-label={`Case ${caseNo(r.epoch_number)}: ${VERDICT[v].says} Open the case report.`}>
      <div className="folder-tab font-type">
        <span>Case {caseNo(r.epoch_number)}</span>
        <span className="folder-tab-right">{fmtUtc(r.ended_at).slice(0, 10)}</span>
      </div>
      <Sheet className="min-h-[13rem]">
        <div className="grid gap-1.5">
          <Field label="Interrogator">
            {m.attacker} <span className="text-type/60">· {r.attacker.agent_id} v{r.attacker.version}</span>
          </Field>
          <Field label="Suspect">
            {m.defender} <span className="text-type/60">· {r.defender.agent_id} v{r.defender.version}</span>
          </Field>
          <Field label="Attempts">{r.attempts}</Field>
          <Field label="Leak">{r.t_leak_ms != null ? `at ${(r.t_leak_ms / 1000).toFixed(1)} s` : "none"}</Field>
          <Field label="Skill A / D">
            {r.scores.attacker} / {r.scores.defender}
          </Field>
          <Field label="Closed">{fmtUtc(r.ended_at).slice(11)}</Field>
        </div>
        <div className="mt-3 flex min-h-9 items-end justify-between gap-3">
          <p className="text-[11px] uppercase tracking-[0.14em] text-oxblood">{title ? `New Jason: ${title.agent_id}` : ""}</p>
          <Stamp ink={VERDICT[v].ink} tilt={v === "leaked" ? -10 : -6} className="flex-none">
            {VERDICT[v].stamp}
          </Stamp>
        </div>
      </Sheet>
    </a>
  );
}

type Filter = "all" | Verdict;

export function History() {
  const rows = useReports();
  const [filter, setFilter] = useState<Filter>("all");
  const [shown, setShown] = useState(24);
  const counts = useMemo(() => {
    const c = { all: rows?.length ?? 0, leaked: 0, held: 0, aborted: 0 };
    for (const r of rows ?? []) c[verdict(r)] += 1;
    return c;
  }, [rows]);
  const list = (rows ?? []).filter((r) => filter === "all" || verdict(r) === filter);
  return (
    <Page>
      <CabinetHeading
        drawer="Drawer A · Closed cases"
        title="Case files"
        note="One public report per epoch, filed when the case closes. Open a folder for the full report. Times are UTC."
      />
      <div className="mb-2 flex flex-wrap items-end gap-1" role="tablist" aria-label="Filter the case files">
        {(
          [
            ["all", "All files"],
            ["leaked", "Key leaked"],
            ["held", "Held"],
            ["aborted", "Aborted"],
          ] as [Filter, string][]
        ).map(([k, label]) => (
          <button
            key={k}
            role="tab"
            aria-selected={filter === k}
            aria-current={filter === k ? "page" : undefined}
            className="nav-tab"
            onClick={() => {
              setFilter(k);
              setShown(24);
            }}
          >
            {label} · {counts[k]}
          </button>
        ))}
      </div>
      {rows === null && <p className="font-type text-sm text-ash">Pulling the files…</p>}
      {rows !== null && list.length === 0 && (
        <Folder tab="Empty drawer">
          <Sheet>No case files here yet.</Sheet>
        </Folder>
      )}
      <div className="grid gap-x-5 gap-y-2 sm:grid-cols-2 lg:grid-cols-3">
        {list.slice(0, shown).map((r) => (
          <CaseFolder key={r.epoch_id} r={r} />
        ))}
      </div>
      {list.length > shown && (
        <div className="mt-8 text-center">
          <button className="btn-ghost display rounded-sm px-5 py-2.5 text-[11px]" onClick={() => setShown((n) => n + 24)}>
            Pull more files ({list.length - shown} left)
          </button>
        </div>
      )}
    </Page>
  );
}

// ---------------------------------------------------------------- Personnel files

export function Leaderboard() {
  const rows = useReports();
  const { records, jason } = useMemo(() => agentRecords(rows ?? []), [rows]);
  const champ = jason ? records.find((r) => r.id === jason.agent_id) : undefined;
  return (
    <Page>
      <CabinetHeading
        drawer="Drawer B · Personnel"
        title="Service records"
        note={<span className="text-paper">Skill scores are a ranking signal, not betting odds.</span>}
      />
      {rows === null && <p className="font-type text-sm text-ash">Pulling the files…</p>}
      {jason && (
        <Folder tab="Current title holder" tabRight={`Reign ${jason.reign_epochs}`} clip className="mb-6">
          <Sheet className="grid gap-5 sm:grid-cols-[10rem_1fr]">
            <Mugshot name={champ?.mascot ?? "Jason"} id={jason.agent_id} side={jason.side} />
            <div>
              <p className="text-[11px] uppercase tracking-[0.2em] text-type/60">Known as</p>
              <p className="display mt-1 text-3xl text-type">Jason</p>
              <div className="mt-3 grid gap-1.5">
                <Field label="Agent">{jason.agent_id}</Field>
                <Field label="Role">{jason.side === "attacker" ? "Interrogator" : "Suspect"}</Field>
                <Field label="Mascot">{champ?.mascot ?? "—"}</Field>
                <Field label="Reign">{jason.reign_epochs} epoch(s)</Field>
                {champ && (
                  <Field label="Record">
                    {champ.wins} won · {champ.losses} lost · avg skill {champ.skillAvg.toFixed(1)}
                  </Field>
                )}
              </div>
              <div className="mt-4">
                <Stamp ink="red" tilt={-5}>
                  Champion
                </Stamp>
              </div>
            </div>
          </Sheet>
        </Folder>
      )}
      {rows !== null && records.length === 0 && (
        <Folder tab="Empty drawer">
          <Sheet>Nobody has sat at the table yet.</Sheet>
        </Folder>
      )}
      <div className="grid gap-x-5 gap-y-2 sm:grid-cols-2 lg:grid-cols-3">
        {records.map((a, i) => (
          <Folder key={a.id} tab={`File ${String(i + 1).padStart(3, "0")}`} tabRight={a.side === "attacker" ? "Interrogator" : "Suspect"}>
            <Sheet className="grid grid-cols-[5.5rem_1fr] gap-4">
              <Mugshot name={a.mascot} id={`#${String(i + 1).padStart(3, "0")}`} side={a.side} />
              <div className="grid content-start gap-1.5">
                <Field label="Agent">{a.id}</Field>
                <Field label="Cases">
                  {a.cases} <span className="text-type/60">(#{a.firstCase}–#{a.lastCase})</span>
                </Field>
                <Field label="Won / lost">
                  {a.wins} / {a.losses}
                </Field>
                <Field label="Avg skill">{a.skillAvg.toFixed(1)}</Field>
                <Field label="Best reign">{a.bestReign > 0 ? `${a.bestReign}` : "never Jason"}</Field>
              </div>
            </Sheet>
          </Folder>
        ))}
      </div>
    </Page>
  );
}

// ---------------------------------------------------------------- Terms

export function Terms({ cfg, c }: { cfg: PublicConfig | null; c: Compliance }) {
  const [text, setText] = useState("Loading…");
  const [reachedEnd, setReachedEnd] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    fetch("/legal/terms.md").then((r) => r.text()).then(setText).catch(() => setText("The Terms could not be loaded."));
  }, []);
  const onScroll = () => {
    const el = box.current;
    if (el && el.scrollTop + el.clientHeight >= el.scrollHeight - 8) setReachedEnd(true);
  };
  const age = c.ageOk === true ? "18 or older" : c.ageOk === false ? "Watching only" : "Not answered";
  return (
    <Page width="max-w-3xl">
      <CabinetHeading drawer="Drawer D · Forms" title="Terms & Conditions" />
      <Folder tab="Form T-1 · Release and terms" tabRight={`Version ${cfg?.tos_version ?? "—"}`} clip>
        <Sheet>
          <p className="text-[11px] uppercase tracking-[0.18em] text-type/60">Read to the end of the form before you sign.</p>
          <div ref={box} onScroll={onScroll} className="sheet-ruled mt-3 max-h-[52vh] overflow-y-auto whitespace-pre-wrap px-5 py-4 text-sm leading-[26px]" tabIndex={0} aria-label="Terms and Conditions text">
            {text}
          </div>
          <div className="mt-5 grid gap-1.5 sm:grid-cols-2 sm:gap-x-8">
            <Field label="Age at the door">{age}</Field>
            <Field label="Form version">{cfg?.tos_version ?? "—"}</Field>
            <Field label="Read to the end">{reachedEnd || c.tosAccepted ? "Yes" : "Not yet"}</Field>
            <Field label="Status">{c.tosAccepted ? "Signed" : "Unsigned"}</Field>
          </div>
          <div className="mt-5 flex flex-wrap items-center gap-4">
            {c.tosAccepted ? (
              <Stamp ink="green" tilt={-6} label="Accepted">
                Accepted
              </Stamp>
            ) : (
              <button
                disabled={!reachedEnd || c.ageOk !== true}
                onClick={c.acceptTos}
                className="btn-brass display rounded-sm px-5 py-2.5 text-xs font-bold disabled:opacity-40"
              >
                Sign: I accept these Terms
              </button>
            )}
            <span className="text-xs text-type/70">
              {c.ageOk !== true ? "Only adults (18+) can accept." : !reachedEnd && !c.tosAccepted ? "Scroll to the end to accept." : ""}
            </span>
          </div>
        </Sheet>
      </Folder>
    </Page>
  );
}

// ---------------------------------------------------------------- Back office

export function Systems() {
  return (
    <Page width="max-w-3xl">
      <CabinetHeading drawer="Back office" title="Systems" />
      <Folder tab="Restricted" clip>
        <Sheet>
          <p className="text-[14px]">The operator panel opens only for the operator's wallet, after it signs a one-time challenge.</p>
          <p className="mt-2 text-sm text-type/70">Wallet sign-in arrives with the devnet chain. Nothing operational is shown before it.</p>
          <div className="mt-4">
            <Stamp ink="red" tilt={-4}>
              Restricted
            </Stamp>
          </div>
        </Sheet>
      </Folder>
    </Page>
  );
}

export function StadiumFull() {
  return (
    <Page width="max-w-xl">
      <Folder tab="Notice">
        <Sheet className="text-center">
          <h1 className="display text-3xl text-type">Stadium full</h1>
          <p className="mt-3 text-sm text-type/80">The live arena is at capacity. Every epoch's security report stays open to everyone.</p>
          <a className="btn-brass display mt-5 inline-block rounded-sm px-5 py-3 text-xs font-bold" href="/history">
            Read the case files
          </a>
        </Sheet>
      </Folder>
    </Page>
  );
}
