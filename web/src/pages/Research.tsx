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
  wallet_paid_usd?: number;
  fundings: { tx: string; sol: number; sol_usd: number; usd: number; at: string; cluster: string }[];
  jobs: { job_id: string; phase: string; detail: string; at: string }[];
  notes: Note[];
  proposals: Proposal[];
}

interface RoleWallet {
  role: string;
  address: string;
  cap_usd: number;
  balance_usd: number | null;
  paid_usd: number;
  payments: number;
  failed_after_paying: number;
  topped_up_usd: number;
}

interface WalletItem {
  what: "payment" | "top_up" | "swap" | "agents_share";
  role?: string;
  provider?: string;
  usdc?: number;
  sol?: number;
  tx: string | null;
  failed_after?: boolean;
  at: string;
}

export interface WalletsData {
  enabled: boolean;
  cluster: string;
  network?: string;
  agents_bps?: number;
  funding?: string | null;
  agents_share_sol?: number;
  swapped_usdc?: number;
  max_usd_per_request?: number;
  max_usd_per_day?: number;
  wallets?: RoleWallet[];
  recent?: WalletItem[];
}

/** A role wallet's name for the page ("research:res_attack_01" -> "research agent res_attack_01"). */
export function roleLabel(role: string): string {
  if (role.startsWith("research:")) return `research agent ${role.slice("research:".length)}`;
  return { attacker: "interrogator team", defender: "informant", handler: "house handler" }[role] ?? role;
}

/** One line for a wallet transaction. */
export function walletLine(it: WalletItem): string {
  const amount = it.usdc !== undefined ? `${it.usdc.toFixed(4)} USDC` : `${(it.sol ?? 0).toFixed(4)} SOL`;
  switch (it.what) {
    case "payment":
      return `${roleLabel(it.role ?? "")} paid ${it.provider} ${amount}${it.failed_after ? " (reply failed after paying)" : ""}`;
    case "top_up":
      return `${roleLabel(it.role ?? "")} topped up ${amount}`;
    case "swap":
      return `funding wallet swapped ${(it.sol ?? 0).toFixed(4)} SOL for ${(it.usdc ?? 0).toFixed(2)} USDC`;
    case "agents_share":
      return `agents' share of creator rewards: ${amount}`;
  }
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
  const [wallets, setWallets] = useState<WalletsData | null>(null);
  useEffect(() => {
    fetch("/api/research")
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`HTTP ${r.status}`))))
      .then(setData)
      .catch((e: Error) => setError(e.message));
    fetch("/api/wallets")
      .then((r) => (r.ok ? r.json() : null))
      .then(setWallets)
      .catch(() => setWallets(null));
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
        Each research agent has a wallet funded from creator rewards. On Claude, its model calls are charged against what the wallet received;
        on an open-weight model, it pays the host from the wallet itself. Either way it stops when the funding runs out. It works in a sandbox that can reach nothing but a metering proxy: it may write and run analysis code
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
              {(a.wallet_paid_usd ?? 0) > 0 && ` · ${usd(a.wallet_paid_usd ?? 0)} paid from its own wallet (x402)`}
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

      {wallets?.enabled && (
        <>
          <h2 className="font-type mt-10 text-sm uppercase tracking-[0.16em] text-paper">Agent wallets</h2>
          <p className="mt-2 text-sm text-ash">
            Agents on open-weight and abliterated models pay their model hosts themselves, per request in USDC on Solana (x402), from one hot wallet
            per role. A share of creator rewards ({((wallets.agents_bps ?? 0) / 100).toFixed(0)}% of the team&apos;s part) goes to a funding wallet,
            which swaps it to USDC and tops each wallet up to its cap after every match. Each wallet holds no more than its cap; a payment is
            signed only to an allowlisted host, up to ${wallets.max_usd_per_request?.toFixed(2)} a request and ${wallets.max_usd_per_day?.toFixed(2)} a
            day. Claude models are paid by the house&apos;s API account, not from these wallets.
          </p>
          <Folder tab="Wallets" tabRight={wallets.cluster === "mainnet-beta" ? "USDC on Solana" : `test USDC on Solana ${wallets.cluster}`} className="mt-5">
            <Sheet className="overflow-x-auto">
              <table className="w-full text-left text-[13px]">
                <thead className="text-[11px] uppercase tracking-[0.12em] text-type/60">
                  <tr>
                    <th className="py-1 pr-3">Role</th>
                    <th className="py-1 pr-3">Address</th>
                    <th className="py-1 pr-3">Balance</th>
                    <th className="py-1 pr-3">Paid to hosts</th>
                    <th className="py-1">Topped up</th>
                  </tr>
                </thead>
                <tbody>
                  {wallets.wallets?.map((w) => (
                    <tr key={w.role} className="border-t border-type/15">
                      <td className="py-1 pr-3">{roleLabel(w.role)}</td>
                      <td className="py-1 pr-3 break-all font-type text-[11px]">{w.address}</td>
                      <td className="py-1 pr-3">
                        {w.balance_usd === null ? "-" : usd(w.balance_usd)} of {usd(w.cap_usd)}
                      </td>
                      <td className="py-1 pr-3">
                        {usd(w.paid_usd)} · {w.payments} calls
                        {w.failed_after_paying > 0 && ` · ${w.failed_after_paying} failed after paying`}
                      </td>
                      <td className="py-1">{usd(w.topped_up_usd)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {wallets.funding && <p className="mt-3 break-all text-[12px] text-type/70">Funding wallet: {wallets.funding}</p>}
            </Sheet>
          </Folder>
          {(wallets.recent?.length ?? 0) > 0 && (
            <Folder tab="Recent wallet transactions" className="mt-5">
              <Sheet ruled className="grid gap-1 text-[13px] leading-[26px]">
                {wallets.recent?.map((it, i) => (
                  <Field key={`${it.tx ?? "none"}-${i}`} label={it.at.slice(0, 19).replace("T", " ")}>
                    {it.tx ? (
                      <a className="underline" href={explorer(it.tx, wallets.cluster)} target="_blank" rel="noreferrer">
                        {walletLine(it)}
                      </a>
                    ) : (
                      walletLine(it)
                    )}
                  </Field>
                ))}
              </Sheet>
            </Folder>
          )}
        </>
      )}
    </Page>
  );
}
