import { useCallback, useEffect, useState } from "react";
import { AgeGate } from "./components/Gates";
import { Banner } from "./components/ui";
import { useCompliance } from "./state/compliance";
import { useArenaFeed, usePublicConfig } from "./state/feed";
import { useNarrow } from "./components/DebateCards";
import Live from "./pages/Live";
import { History, Rules, StadiumFull, Systems, Terms } from "./pages/Info";
import { AgentPage, TowerPage } from "./pages/Tower";
import { atTable, inRoom, parseRoute } from "./room/routes";

const NAV: [string, string][] = [
  ["/live", "The room"],
  ["/history", "Case files"],
  ["/tower", "The Tower"],
  ["/rules", "Rules"],
  ["/legal/terms", "Terms"],
];

function readPref(key: string, fallback: boolean): boolean {
  try {
    const v = localStorage.getItem(key);
    return v == null ? fallback : v === "1";
  } catch {
    return fallback;
  }
}

function writePref(key: string, v: boolean) {
  try {
    localStorage.setItem(key, v ? "1" : "0");
  } catch {
    // ignore
  }
}

export default function App() {
  const [path, setPath] = useState(location.pathname);
  const go = useCallback((p: string) => {
    if (p === location.pathname) return;
    const roomToRoom = inRoom(parseRoute(location.pathname).focus) && inRoom(parseRoute(p).focus);
    history.pushState(null, "", p);
    setPath(p);
    // Moving between objects in the room keeps the page where it is.
    if (!roomToRoom) window.scrollTo(0, 0);
  }, []);
  useEffect(() => {
    const onPop = () => setPath(location.pathname);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  const cfg = usePublicConfig();
  const feed = useArenaFeed();
  const c = useCompliance(cfg?.tos_version);
  const [reduceMotion, setReduceMotion] = useState(() =>
    readPref("jlbrk.reduce_motion", window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false),
  );
  const [highContrast, setHighContrast] = useState(() => readPref("jlbrk.high_contrast", false));

  const narrow = useNarrow();
  const parsed = parseRoute(path);
  useEffect(() => {
    if (parsed.redirect) {
      history.replaceState(null, "", parsed.redirect);
      setPath(parsed.redirect);
    }
  }, [parsed.redirect]);
  const focus = parsed.focus;
  // The room stays mounted across every route it can show; phones get pages
  // for the objects, the room for the table.
  const roomShown = inRoom(focus) && (!narrow || atTable(focus)) && !(feed.stadiumFull && focus.kind !== "landing");
  const onStage = roomShown;

  const page = (() => {
    if (feed.stadiumFull && focus.kind === "live") return <StadiumFull />;
    if (roomShown) {
      return <Live feed={feed} cfg={cfg} c={c} reduceMotion={reduceMotion} onOpenTerms={() => go("/legal/terms")} focus={focus} go={go} />;
    }
    switch (focus.kind) {
      case "history":
        return <History />;
      case "tower":
        return <TowerPage go={go} />;
      case "agent":
        return <AgentPage id={focus.id} go={go} />;
      case "rules":
        return <Rules />;
      case "terms":
        return <Terms cfg={cfg} c={c} />;
      case "systems":
        return <Systems />;
      case "stadium-full":
        return <StadiumFull />;
      default:
        return <StadiumFull />;
    }
  })();

  const link = (href: string, label: string, cls: string) => (
    <a
      key={`${href}:${label}`}
      href={href}
      onClick={(e) => {
        e.preventDefault();
        go(href);
      }}
      className={cls}
    >
      {label}
    </a>
  );

  return (
    <div className={`flex min-h-svh flex-col ${highContrast ? "hc" : ""} ${reduceMotion ? "reduce-motion" : ""}`}>
      <Banner show={cfg?.rehearsal_banner ?? true} />
      {/* The filing cabinet: each section is a folder tab on the rail. */}
      <nav className="flex flex-wrap items-end gap-x-1 gap-y-2 border-b-[3px] border-[#d2b274] bg-soot px-4 pt-2.5" aria-label="Sections">
        <a
          href="/"
          aria-label="JLBRK, home"
          onClick={(e) => {
            e.preventDefault();
            go("/");
          }}
          className="logo-label mr-5 mb-2 self-center"
        >
          <span className="ink-stamp ink-red" style={{ transform: "rotate(-2deg)" }}>
            JLBRK
          </span>
        </a>
        {NAV.map(([href, label]) => (
          <a
            key={href}
            href={href}
            aria-current={path === href || (href === "/tower" && path.startsWith("/tower")) || (href === "/rules" && path.startsWith("/rules")) ? "page" : undefined}
            onClick={(e) => {
              e.preventDefault();
              go(href);
            }}
            className="nav-tab"
          >
            {label}
          </a>
        ))}
        <div className="form-strip mb-2 ml-auto self-center">
          <label>
            <input
              type="checkbox"
              checked={reduceMotion}
              onChange={(e) => {
                setReduceMotion(e.target.checked);
                writePref("jlbrk.reduce_motion", e.target.checked);
              }}
            />
            Reduce motion
          </label>
          <label>
            <input
              type="checkbox"
              checked={highContrast}
              onChange={(e) => {
                setHighContrast(e.target.checked);
                writePref("jlbrk.high_contrast", e.target.checked);
              }}
            />
            High contrast
          </label>
        </div>
      </nav>
      <main className={`flex flex-1 flex-col ${onStage ? "" : "desk"}`}>{page}</main>
      <footer className="folder-foot px-4 py-3 text-[11px]">
        {link("/legal/terms", "Terms", "underline")} · {link("/rules", "Rules & disclaimer", "underline")} · Official times are UTC. Original noir
        design; mascots are CC0 avatars by Polygonal Mind (100Avatars). No affiliation with any game or studio.
      </footer>
      <AgeGate c={c} minYears={cfg?.age_gate_min_years ?? 18} />
    </div>
  );
}
