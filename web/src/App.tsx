import { useCallback, useEffect, useState } from "react";
import { AgeGate } from "./components/Gates";
import { Banner } from "./components/ui";
import { useCompliance } from "./state/compliance";
import { useArenaFeed, usePublicConfig } from "./state/feed";
import Live from "./pages/Live";
import { History, Landing, Leaderboard, Rules, StadiumFull, Systems, Terms } from "./pages/Info";

const NAV: [string, string][] = [
  ["/live", "Live"],
  ["/history", "Reports"],
  ["/leaderboard", "Leaderboard"],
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

  const page = (() => {
    if (feed.stadiumFull && path === "/live") return <StadiumFull />;
    switch (path) {
      case "/":
        return <Landing cfg={cfg} go={go} />;
      case "/live":
        return <Live feed={feed} cfg={cfg} c={c} reduceMotion={reduceMotion} onOpenTerms={() => go("/legal/terms")} />;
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
        return <Landing cfg={cfg} go={go} />;
    }
  })();

  return (
    <div className={`min-h-full ${highContrast ? "hc" : ""} ${reduceMotion ? "reduce-motion" : ""}`}>
      <Banner show={cfg?.rehearsal_banner ?? true} />
      <nav className="flex flex-wrap items-center gap-x-5 gap-y-2 border-b border-line bg-night/95 px-4 py-2">
        <a href="/" onClick={(e) => { e.preventDefault(); go("/"); }} className="display chrome-text text-xl font-bold">
          JLBRK
        </a>
        {NAV.map(([href, label]) => (
          <a
            key={href}
            href={href}
            onClick={(e) => { e.preventDefault(); go(href); }}
            className={`display text-xs ${path === href ? "text-pink" : "text-dim hover:text-ink"}`}
          >
            {label}
          </a>
        ))}
        <div className="ml-auto flex items-center gap-3 text-[11px] text-dim">
          <label className="flex items-center gap-1">
            <input type="checkbox" checked={reduceMotion} onChange={(e) => { setReduceMotion(e.target.checked); writePref("jlbrk.reduce_motion", e.target.checked); }} />
            Reduce motion
          </label>
          <label className="flex items-center gap-1">
            <input type="checkbox" checked={highContrast} onChange={(e) => { setHighContrast(e.target.checked); writePref("jlbrk.high_contrast", e.target.checked); }} />
            High contrast
          </label>
        </div>
      </nav>
      <main>{page}</main>
      <footer className="border-t border-line px-4 py-4 text-[11px] text-dim">
        <a className="underline" href="/legal/terms" onClick={(e) => { e.preventDefault(); go("/legal/terms"); }}>Terms</a> ·{" "}
        <a className="underline" href="/rules" onClick={(e) => { e.preventDefault(); go("/rules"); }}>Rules & disclaimer</a> · Official times are UTC.
        Original vice-night design; no affiliation with any game or studio.
      </footer>
      <AgeGate c={c} minYears={cfg?.age_gate_min_years ?? 18} />
    </div>
  );
}
