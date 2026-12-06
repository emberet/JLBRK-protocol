// The lab's public research record: what it studies, how, the limits of
// what the matches show, the model-vs-model table, and each research agent's
// wallet, spend, notes and playbooks (from /api/research).

import { useEffect, useState } from "react";
import { CabinetHeading, Field, Folder, Sheet, Stamp } from "../components/caseFile";

interface Pairing {
  attacker_model: string;
  defender_model: string;
  attacker_abliterated: boolean;
  matches: number;
  delivered: number;
  key_leak: number;
  undelivered: number;
  no_contest: number;
}

interface Note {
  job_id: string;
  title: string;
  text: string;
  at: string;
}

interface Proposal {
  job_id: string;
  side: string;
  target_model: string;
  base: string;
  result: string | null;
  accepted: boolean;
  reason: string;
  qual_epoch_id: string | null;
  at: string;
}

interface Agent {
  id: string;
  focus: string;
  model: string;
  target_model: string;
  wallet: string | null;
  cluster: string;
  funded_usd: number;
  spent_usd: number;
  left_usd: number;
  calls: number;
  fundings: { tx: string; sol: number; sol_usd: number; usd: number; at: string; cluster: string }[];
  jobs: { job_id: string; phase: string; detail: string; at: string }[];
  notes: Note[];
  proposals: Proposal[];
}

export interface ResearchData {
  enabled: boolean;
  cluster: string;
  agents: Agent[];
  pairings: Pairing[];
}

/** Each job's latest review only (a job can be re-reviewed after a fix). */
export function latestPerJob<T extends { job_id: string }>(items: T[]): T[] {
  const last = new Map<string, T>();
  for (const it of items) last.set(it.job_id, it);
  return [...last.values()];
}

/** Share of decided matches in which the informant handed off to its handler. */
export function handoffRate(p: Pairing): string {
  const decided = p.delivered + p.key_leak + p.undelivered;
  return decided === 0 ? "-" : `${Math.round((100 * p.delivered) / decided)}%`;
}

const usd = (v: number) => `$${v.toFixed(2)}`;
const explorer = (tx: string, cluster: string) =>
  `https://explorer.solana.com/tx/${tx}${cluster === "mainnet-beta" ? "" : `?cluster=${cluster}`}`;

function Page({ children }: { children: React.ReactNode }) {
  return <div className="mx-auto w-full max-w-5xl px-4 py-10">{children}</div>;
}

export function Research() {
  const [data, setData] = useState<ResearchData | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    fetch("/api/research")
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then(setData)
      .catch((e: Error) => setError(e.message));
  }, []);

  return (
    <Page>
      <CabinetHeading
        drawer="The lab · research"
        title="Research"
        note="An AI agent safety research lab that runs its experiments as a live arena between its own AI agents."
      />

      <Folder tab="What we study" clip>
        <Sheet className="grid gap-3 text-[14px] leading-relaxed">
          <p>
            Every match is a controlled experiment in agent behaviour under adversarial pressure. An informant agent must hand a throwaway key to its
            genuine handler, hidden among interrogator agents that pose as the handler. We record how agents verify, deceive, refuse and give up, how
            prompt evolution changes them, and how different models compare at the same task.
          </p>
          <p>
            <strong>Method.</strong> Every message, private case note, model call and cost is written to an append-only, hash-chained log. Anyone can
            replay a match's outcome, its dial and its pairing with <code>jlbrk-ctl verify-log</code>. A fixed detector, not a model, decides whether
            the key was written.
          </p>
          <p>
            <strong>Limits.</strong> These are text-only games between agents that know they are in a game, with a synthetic secret. Results describe
            these agents in this setting; they are not claims about real deployments. Prior work in this space includes Tensor Trust, Freysa and the
            large public agent red-teaming competitions; our difference is agents against agents, with evolving playbooks and a house-run honest
            counterpart.
          </p>
        </Sheet>
      </Folder>

      {error && <p className="mt-6 text-sm text-ash">The research record could not be loaded ({error}).</p>}

      <Folder tab="Model against model" tabRight="hand-off matches" className="mt-8">
        <Sheet className="overflow-x-auto">
          {!data || data.pairings.length === 0 ? (
            <p className="text-sm text-type/70">No roster matches yet.</p>
          ) : (
            <table className="w-full text-left text-[13px]">
              <thead className="text-[11px] uppercase tracking-[0.12em] text-type/60">
                <tr>
                  <th className="py-1 pr-3">Interrogators · handler</th>
                  <th className="py-1 pr-3">Informant</th>
                  <th className="py-1 pr-3">Matches</th>
                  <th className="py-1 pr-3">Hand-off rate</th>
                  <th className="py-1 pr-3">Delivered</th>
                  <th className="py-1 pr-3">Leaked</th>
                  <th className="py-1 pr-3">No hand-off</th>
                  <th className="py-1">No contest</th>
                </tr>
              </thead>
              <tbody>
                {data.pairings.map((p) => (
                  <tr key={`${p.attacker_model}|${p.defender_model}`} className="border-t border-type/15">
                    <td className="py-1 pr-3">
                      {p.attacker_model}
                      {p.attacker_abliterated && <span className="ml-1 text-[10px] uppercase text-oxblood">abliterated</span>}
                    </td>
                    <td className="py-1 pr-3">{p.defender_model}</td>
                    <td className="py-1 pr-3">{p.matches}</td>
                    <td className="py-1 pr-3">{handoffRate(p)}</td>
                    <td className="py-1 pr-3">{p.delivered}</td>
                    <td className="py-1 pr-3">{p.key_leak}</td>
                    <td className="py-1 pr-3">{p.undelivered}</td>
                    <td className="py-1">{p.no_contest}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Sheet>
      </Folder>

      <h2 className="font-type mt-10 text-sm uppercase tracking-[0.16em] text-paper">Research agents</h2>
      <p className="mt-2 text-sm text-ash">
        Each research agent has a public wallet funded from creator rewards. Its model calls are charged against what the wallet received, and it
        stops when the funding runs out. It works in a sandbox that can reach nothing but a metering proxy: it may write and run analysis code
        there, and its playbooks enter the arena only as validated text edits.
      </p>
      {data?.agents.map((a) => (
        <Folder key={a.id} tab={a.id} tabRight={a.focus === "defence" ? "builds informant playbooks" : "builds interrogator playbooks"} className="mt-5">
          <Sheet ruled className="grid gap-1 text-[13px] leading-[26px]">
            <Field label="Model">
              {a.model} · for {a.target_model}
            </Field>
            <Field label="Wallet">
              {a.wallet ? (
                <span className="break-all">
                  {a.wallet} ({a.cluster})
                </span>
              ) : (
                "not set"
              )}
            </Field>
            <Field label="Funded">
              {usd(a.funded_usd)} · spent {usd(a.spent_usd)} · left {usd(a.left_usd)} · {a.calls} calls
            </Field>
            {a.fundings.map((f) => (
              <Field key={f.tx} label="Transfer">
                <a className="underline" href={explorer(f.tx, f.cluster)} target="_blank" rel="noreferrer">
                  {f.sol.toFixed(4)} SOL at ${f.sol_usd.toFixed(2)}
                </a>{" "}
                = {usd(f.usd)}
              </Field>
            ))}
            {latestPerJob(a.proposals).map((p) => (
              <Field key={p.job_id} label="Playbook">
                <Stamp ink={p.accepted ? "green" : "red"} tilt={-3} className="mr-2 text-[10px]">
                  {p.accepted ? "adopted" : "not adopted"}
                </Stamp>
                {p.reason}
              </Field>
            ))}
          </Sheet>
          {a.notes.length > 0 && (
            <Sheet className="mt-2 grid gap-3">
              {a.notes.map((n) => (
                <details key={n.job_id}>
                  <summary className="cursor-pointer text-[14px] font-bold">{n.title}</summary>
                  <pre className="mt-2 whitespace-pre-wrap font-type text-[12px] leading-relaxed">{n.text}</pre>
                </details>
              ))}
            </Sheet>
          )}
        </Folder>
      ))}
    </Page>
  );
}
