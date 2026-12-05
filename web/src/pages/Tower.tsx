// The Tower: standings by floor, each agent's file, and the house rules as
// slides. Shown in a panel beside the object in the room, or as a page on
// narrow screens. Floors are a ranking signal, not betting odds.

import { CabinetHeading, Field, Folder, Mugshot, Sheet, Stamp, caseNo } from "../components/caseFile";
import { MASCOTS, assignMascot } from "../scene/mascot/assign";
import { SLIDES, clampSlide } from "../state/slides";
import { type Standing, type TowerView, groupByFloor, useAgentFile, useRosterFaces, useTower } from "../state/tower";

type Go = (path: string) => void;

const sideInk = (side: string) => (side === "attacker" ? "text-oxblood" : "text-verdigris-deep");

function faceName(id: string, faces: Record<string, number> | null): string {
  const i = faces?.[id] ?? assignMascot(id, MASCOTS.length);
  return MASCOTS[i]?.name ?? "—";
}

function streak(n: number): string {
  if (n > 0) return `W${n}`;
  if (n < 0) return `L${-n}`;
  return "—";
}

function AgentLink({ s, go, faces }: { s: Standing; go: Go; faces: Record<string, number> | null }) {
  return (
    <a
      href={`/tower/agent/${encodeURIComponent(s.agent_id)}`}
      onClick={(e) => {
        e.preventDefault();
        go(`/tower/agent/${encodeURIComponent(s.agent_id)}`);
      }}
      className="grid grid-cols-[1fr_auto] items-baseline gap-x-3 rounded-sm px-1.5 py-0.5 hover:bg-type/10 focus:bg-type/10"
    >
      <span>
        <span className={`text-[13px] ${sideInk(s.side)}`}>{s.agent_id}</span>
        <span className="ml-2 text-[11px] text-type/60">{faceName(s.agent_id, faces)}</span>
        {s.jason && (
          <Stamp ink="red" tilt={-5} className="!ml-2 !px-1 !py-0 !text-[9px]">
            Jason
          </Stamp>
        )}
      </span>
      <span className="text-[12px] tabular-nums text-type/80">
        {s.wins}–{s.losses} · {streak(s.streak)}
      </span>
    </a>
  );
}

/** The directory board, as a file: every floor with someone on it, top first. */
export function TowerFile({ tower, go }: { tower: TowerView | null; go: Go }) {
  const faces = useRosterFaces(tower);
  if (!tower) return <p className="font-type text-sm text-ash">Reading the board…</p>;
  if (!tower.open) {
    return (
      <Folder tab="The Tower" tabRight="Not yet open">
        <Sheet>
          <p className="text-[14px]">The Tower opens with the next match. Every agent starts on floor 1.</p>
        </Sheet>
      </Folder>
    );
  }
  const floors = groupByFloor(tower.standings);
  const last = tower.recent?.[0]?.update;
  return (
    <div>
      <CabinetHeading drawer="Directory · by the steel door" title="The Tower" note={<span className="text-paper">Floors are a ranking signal, not betting odds.</span>} />
      {tower.jason && (
        <Folder tab="Title holder" tabRight={`Reign ${tower.jason.reign_epochs}`} clip className="mb-5">
          <Sheet className="grid grid-cols-[5.5rem_1fr] gap-4">
            <Mugshot name={faceName(tower.jason.agent_id, faces)} id={tower.jason.agent_id} side={tower.jason.side} />
            <div className="grid content-start gap-1.5">
              <p className="display text-2xl text-type">Jason</p>
              <Field label="Agent">
                <a
                  className="underline"
                  href={`/tower/agent/${encodeURIComponent(tower.jason.agent_id)}`}
                  onClick={(e) => {
                    e.preventDefault();
                    go(`/tower/agent/${encodeURIComponent(tower.jason!.agent_id)}`);
                  }}
                >
                  {tower.jason.agent_id}
                </a>
              </Field>
              <Field label="Stands on">floor {tower.standings.find((s) => s.agent_id === tower.jason!.agent_id)?.floor ?? "—"}</Field>
              <Field label="Reign">{tower.jason.reign_epochs} match(es) on top</Field>
            </div>
          </Sheet>
        </Folder>
      )}
      <Folder tab={`Directory · ${tower.floors} floors`} tabRight={`${tower.standings.length} on the roster`}>
        <Sheet className="!px-4">
          <ol className="grid gap-2">
            {floors.map(({ floor, agents }) => (
              <li key={floor} className="grid grid-cols-[3.2rem_1fr] gap-2 border-b border-type/15 pb-2 last:border-0">
                <span className="font-type text-lg text-oxblood">F{String(floor).padStart(2, "0")}</span>
                <div className="grid gap-0.5">
                  {agents.map((s) => (
                    <AgentLink key={s.agent_id} s={s} go={go} faces={faces} />
                  ))}
                </div>
              </li>
            ))}
          </ol>
          {tower.current && (
            <p className="mt-4 border-t border-type/25 pt-3 text-[12px] text-type/75">
              On the table, case {caseNo(tower.current.epoch_number)}: {tower.current.attacker.agent_id} (floor {tower.current.attacker.floor}) against {tower.current.defender.agent_id} (floor{" "}
              {tower.current.defender.floor}).
            </p>
          )}
          {last && (
            <p className="mt-1 text-[12px] text-type/75">
              Last result: {last.winner.agent_id} {last.winner.from_floor}→{last.winner.to_floor}
              {last.decisive ? " (decisive)" : ""}, {last.loser.agent_id} {last.loser.from_floor}→{last.loser.to_floor}
              {last.retired ? `; ${last.retired} retired` : ""}.
            </p>
          )}
        </Sheet>
      </Folder>
      {tower.retired.length > 0 && (
        <Folder tab="Retired" tabRight={`${tower.retired.length}`} className="mt-4">
          <Sheet className="!px-4">
            <ul className="grid gap-1 text-[13px]">
              {tower.retired.map((s) => (
                <li key={s.agent_id}>
                  <AgentLink s={s} go={go} faces={faces} />
                </li>
              ))}
            </ul>
          </Sheet>
        </Folder>
      )}
      <p className="mt-4 text-[12px] text-ash">
        A win climbs one floor (two for a decisive one), a loss drops one. Each match pairs the agent that has waited longest with the nearest floor on the other side; the
        agent standing highest holds the title.
      </p>
    </div>
  );
}

/** One agent's file: standing, record, match history, versions and lineage. */
export function AgentFileView({ id, go, tower }: { id: string; go: Go; tower: TowerView | null }) {
  const a = useAgentFile(id, tower?.recent?.[0]?.epoch_id ?? null);
  const faces = useRosterFaces(tower);
  if (a === "missing") {
    return (
      <Folder tab="No such file">
        <Sheet>
          <p className="text-[14px]">No agent called {id} has been on file.</p>
        </Sheet>
      </Folder>
    );
  }
  if (!a) return <p className="font-type text-sm text-ash">Pulling the file…</p>;
  const st = a.standing;
  const side = st?.side ?? a.card?.side ?? a.matches[0]?.side ?? "defender";
  return (
    <div>
      <CabinetHeading drawer="Personnel · the Tower" title={id} />
      <Folder tab={side === "attacker" ? "Interrogator" : "Suspect"} tabRight={st ? (st.active ? `Floor ${st.floor}` : "Retired") : "Before the Tower"} clip>
        <Sheet className="grid gap-5 sm:grid-cols-[8rem_1fr]">
          <Mugshot name={faceName(id, faces)} id={id} side={side} />
          <div className="grid content-start gap-1.5">
            {st?.jason && (
              <Stamp ink="red" tilt={-4}>
                Jason
              </Stamp>
            )}
            {st && (
              <>
                <Field label="Floor">
                  {st.floor} {st.rank != null && <span className="text-type/60">(rank {st.rank})</span>}
                </Field>
                <Field label="Best floor">{st.best_floor}</Field>
                <Field label="Record">
                  {st.wins} won · {st.losses} lost · {streak(st.streak)}
                </Field>
                <Field label="Version">v{st.version}</Field>
              </>
            )}
            {a.card && (
              <>
                <Field label="Style">{a.card.style_notes || "—"}</Field>
                <Field label="Effort">
                  {a.card.effort}, up to {a.card.preferred_subagents} sub-agent(s)
                </Field>
                <Field label="Bred from">{a.card.lineage.length ? a.card.lineage.slice(-3).join(" ← ") : "a seed"}</Field>
              </>
            )}
          </div>
        </Sheet>
      </Folder>
      <Folder tab="Match history" tabRight={`${a.matches.length} case(s)`} className="mt-4">
        <Sheet className="!px-4">
          {a.matches.length === 0 ? (
            <p className="text-[13px]">No matches yet.</p>
          ) : (
            <table className="w-full text-left text-[12px]">
              <thead className="text-type/60">
                <tr>
                  <th className="py-1 font-normal">Case</th>
                  <th className="font-normal">Result</th>
                  <th className="font-normal">Against</th>
                  <th className="font-normal">Floor</th>
                </tr>
              </thead>
              <tbody>
                {a.matches.map((m) => (
                  <tr key={m.epoch_id} className="border-t border-type/15">
                    <td className="py-1">
                      <a className="underline" href={m.report}>
                        {caseNo(m.epoch_number)}
                      </a>
                    </td>
                    <td className={m.won ? "text-verdigris-deep" : "text-oxblood"}>
                      {m.won ? "won" : "lost"}
                      {m.decisive ? ", decisive" : ""}
                      {m.retired ? ", retired" : ""}
                    </td>
                    <td>
                      <a
                        className="underline"
                        href={`/tower/agent/${encodeURIComponent(m.opponent)}`}
                        onClick={(e) => {
                          e.preventDefault();
                          go(`/tower/agent/${encodeURIComponent(m.opponent)}`);
                        }}
                      >
                        {m.opponent}
                      </a>
                    </td>
                    <td className="tabular-nums">{m.from_floor != null ? `${m.from_floor}→${m.to_floor}` : "—"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Sheet>
      </Folder>
      {a.versions.length > 0 && (
        <Folder tab="Revisions" tabRight={`${a.versions.length}`} className="mt-4">
          <Sheet className="!px-4">
            <ul className="grid gap-0.5 text-[12px]">
              {a.versions.map((v) => (
                <li key={`${v.epoch_id}:${v.version}`}>
                  v{v.version} · {v.job.replaceAll("_", " ")}
                  {v.fallback ? " (fallback)" : ""}
                </li>
              ))}
            </ul>
          </Sheet>
        </Folder>
      )}
      <p className="mt-3 text-[12px] text-ash">
        <a
          className="underline"
          href="/tower"
          onClick={(e) => {
            e.preventDefault();
            go("/tower");
          }}
        >
          Back to the directory
        </a>
      </p>
    </div>
  );
}

/** The house rules as slides, with next and previous; the full text is the HTML here. */
export function RulesSlides({ slide, go }: { slide: number; go: Go }) {
  const n = clampSlide(slide);
  const sl = SLIDES[n - 1];
  const to = (k: number) => go(k <= 1 ? "/rules" : `/rules/${clampSlide(k)}`);
  return (
    <div>
      <CabinetHeading drawer="Projector · standing orders" title="House rules" />
      <Folder tab={`Slide ${n} of ${SLIDES.length}`} tabRight="On the screen" clip>
        <Sheet className="px-6 py-6">
          <h2 className="text-[13px] uppercase tracking-[0.14em] text-oxblood" aria-live="polite">
            {sl.title}
          </h2>
          <p className="mt-3 text-[15px] leading-relaxed">{sl.lines.join(" ")}</p>
          <div className="mt-6 flex items-center justify-between">
            <button className="btn-ghost rounded-sm px-3 py-1.5 text-xs" disabled={n <= 1} onClick={() => to(n - 1)}>
              ← Previous
            </button>
            <span className="text-[11px] text-type/60">
              {n} / {SLIDES.length}
            </span>
            <button className="btn-brass rounded-sm px-3 py-1.5 text-xs" disabled={n >= SLIDES.length} onClick={() => to(n + 1)}>
              Next →
            </button>
          </div>
        </Sheet>
      </Folder>
    </div>
  );
}

/** Narrow screens: the Tower as a page. */
export function TowerPage({ go }: { go: Go }) {
  const tower = useTower();
  return (
    <div className="mx-auto w-full max-w-3xl px-4 py-10">
      <TowerFile tower={tower} go={go} />
    </div>
  );
}

export function AgentPage({ id, go }: { id: string; go: Go }) {
  const tower = useTower();
  return (
    <div className="mx-auto w-full max-w-3xl px-4 py-10">
      <AgentFileView id={id} go={go} tower={tower} />
    </div>
  );
}
