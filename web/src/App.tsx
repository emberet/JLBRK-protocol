import { useCallback, useEffect, useState } from "react";
import { AgeGate } from "./components/Gates";
import { Banner } from "./components/ui";
import { useCompliance } from "./state/compliance";
import { useArenaFeed, usePublicConfig } from "./state/feed";
import { useNarrow } from "./components/DebateCards";
import { TokenAddress } from "./components/TokenAddress";
import { WalletButton } from "./components/WalletButton";
import { tokenMint } from "./state/token";
import { chainId } from "./state/wallet";
import { registerMobileWallet } from "./state/walletMobile";
import { walletStore } from "./state/walletStore";
import Live from "./pages/Live";
import { History, Leaderboard, Rules, StadiumFull, Systems, Terms } from "./pages/Info";
import { Research } from "./pages/Research";
import { Source } from "./pages/Source";
import { atTable, inRoom, parseRoute } from "./room/routes";

const NAV: [string, string][] = [
  ["/live", "The room"],
  ["/history", "Case files"],
  ["/leaderboard", "Records"],
  ["/research", "Research"],
  ["/source", "Open source"],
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
  // One wallet connection for the whole site: restored silently once, and
  // never asked to sign while betting is off.
  useEffect(() => {
    walletStore().setSigningAllowed(cfg?.betting_enabled === true);
  }, [cfg?.betting_enabled]);
  useEffect(() => {
    if (!cfg) return;
    walletStore().setChain(chainId(cfg.cluster));
    registerMobileWallet(cfg.cluster).catch(() => {});
    if (c.ageOk === true) walletStore().restore();
  }, [cfg, c.ageOk]);
  // On a phone the section rail scrolls sideways: keep the current tab in view.
  useEffect(() => {
    if (!narrow) return;
    document.querySelector('.nav-rail [aria-current="page"]')?.scrollIntoView({ block: "nearest", inline: "center", behavior: "instant" as ScrollBehavior });
  }, [path, narrow]);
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
        return <History bettingOpen={cfg?.betting_enabled === true} />;
      case "records":
        return <Leaderboard />;
      case "rules":
        return <Rules bettingOpen={cfg?.betting_enabled === true} />;
      case "terms":
        return <Terms cfg={cfg} c={c} />;
      case "systems":
        return <Systems />;
      case "research":
        return <Research />;
      case "source":
        return <Source doc={focus.doc} go={go} />;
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
      <Banner show={cfg?.rehearsal_banner === true} />
      {/* The filing cabinet: each section is a folder tab on the rail. On a
          phone the rail is one row that swipes sideways, and the two
          preferences sit behind a small menu. */}
      <nav
        className={`flex items-end border-b-[3px] border-[#d2b274] bg-soot ${narrow ? "gap-x-1 px-2 pt-2" : "flex-wrap gap-x-1 gap-y-2 px-4 pt-2.5"}`}
        aria-label="Sections"
      >
        <a
          href="/"
          aria-label="Jailbreak, home"
          onClick={(e) => {
            e.preventDefault();
            go("/");
          }}
          className={`logo-label mb-2 shrink-0 self-center ${narrow ? "logo-compact mr-1" : "mr-5"}`}
        >
          <span className="ink-stamp ink-red" style={{ transform: "rotate(-2deg)" }}>
            JLBRK
          </span>
        </a>
        <div className={narrow ? "nav-rail flex min-w-0 flex-1 items-end gap-x-1 overflow-x-auto" : "contents"}>
          {NAV.map(([href, label]) => (
            <a
              key={href}
              href={href}
              aria-current={path === href || (href === "/live" && path.startsWith("/live/")) || (href === "/leaderboard" && path === "/tower") || (href === "/rules" && path.startsWith("/rules")) ? "page" : undefined}
              onClick={(e) => {
                e.preventDefault();
                go(href);
              }}
              className="nav-tab shrink-0"
            >
              {label}
            </a>
          ))}
        </div>
        <WalletButton cfg={cfg} c={c} narrow={narrow} />
        {narrow ? (
          <details className="prefs-menu relative mb-2 shrink-0 self-center">
            <summary aria-label="Display settings" className="prefs-button">
              ⚙
            </summary>
            <div className="form-strip prefs-panel">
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
          </details>
        ) : (
          <div className="form-strip mb-2 ml-3 self-center">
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
        )}
      </nav>
      <main className={`flex flex-1 flex-col ${onStage ? "" : "desk"}`}>{page}</main>
      <footer className="folder-foot px-4 py-3 text-[11px]">
        {link("/legal/terms", "Terms", "underline")} · {link("/rules", "Rules & disclaimer", "underline")} · {link("/source", "Open source (Apache-2.0)", "underline")}
        {cfg?.source_url && (
          <>
            {" "}
            ·{" "}
            <a className="underline" href={cfg.source_url} target="_blank" rel="noreferrer noopener">
              GitHub
            </a>
          </>
        )}
        {cfg?.x_url && (
          <>
            {" "}
            ·{" "}
            <a className="underline" href={cfg.x_url} target="_blank" rel="noreferrer noopener">
              X @{cfg.x_url.replace(/\/+$/, "").split("/").pop()}
            </a>
          </>
        )}
        {tokenMint(cfg) && (
          <>
            {" "}
            · <TokenAddress cfg={cfg} short />
          </>
        )}{" "}
        · Official times are UTC. Original noir
        design; mascots are CC0 avatars by Polygonal Mind (100Avatars). No affiliation with any game or studio.
      </footer>
      <AgeGate c={c} minYears={cfg?.age_gate_min_years ?? 18} />
    </div>
  );
}
