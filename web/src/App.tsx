import { useCallback, useEffect, useState } from "react";
import { AgeGate } from "./components/Gates";
import { Banner } from "./components/ui";
import { useCompliance } from "./state/compliance";
import { useArenaFeed, usePublicConfig } from "./state/feed";
import Live from "./pages/Live";
import { History, Leaderboard, Rules, StadiumFull, Systems, Terms } from "./pages/Info";

const NAV: [string, string][] = [
  ["/live", "The room"],
  ["/history", "Case files"],
  ["/leaderboard", "Records"],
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
    history.pushState(null, "", p);
    setPath(p);
    window.scrollTo(0, 0);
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

  const stage = (mode: "live" | "landing") => (
    <Live feed={feed} cfg={cfg} c={c} reduceMotion={reduceMotion} onOpenTerms={() => go("/legal/terms")} mode={mode} go={go} />
  );
  const onStage = path === "/" || path === "/live" || !["/history", "/leaderboard", "/rules", "/legal/terms", "/systems", "/stadium-full"].includes(path);

  const page = (() => {
    if (feed.stadiumFull && path === "/live") return <StadiumFull />;
    switch (path) {
      case "/":
        return stage("landing");
      case "/live":
        return stage("live");
      case "/history":
        return <History />;
      case "/leaderboard":
        return <Leaderboard />;
      case "/rules":
        return <Rules />;
      case "/legal/terms":
        return <Terms cfg={cfg} c={c} />;
      case "/systems":
        return <Systems />;
      case "/stadium-full":
        return <StadiumFull />;
      default:
        return stage("landing");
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
            aria-current={path === href ? "page" : undefined}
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
