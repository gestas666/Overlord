// The arena shell (spec GUI-F01/F07). On mount it wires the watcher and
// auto-opens the last valid workspace; until a workspace is open it shows the
// WorkspaceGate, then swaps to the full arena chrome (ambient backdrop, top
// nav, objective header) with the routed body. Global keyboard nav lives here:
// 1/2 switch views, ↑/↓ cycle the roster, Enter → armory — all skipped while a
// text field or interactive control has focus.

import { useEffect } from "react";
import { useGui } from "./store";
import {
  initListeners,
  listRecents,
  openWorkspace,
  pickFolder,
  setSelectedHero,
} from "./api";
import AmbientField from "./components/AmbientField";
import WorkspaceGate from "./components/WorkspaceGate";
import TopNav from "./components/TopNav";
import ObjectiveHeader from "./components/ObjectiveHeader";
import RosterRail from "./components/RosterRail";
import Arena from "./views/Arena";
import Armory from "./views/Armory";
import Hud from "./views/Hud";

/** True when a keystroke should be left to the focused element, not hijacked. */
function isTypingTarget(t: EventTarget | null): boolean {
  const el = t as HTMLElement | null;
  if (!el) return false;
  return (
    el.tagName === "INPUT" ||
    el.tagName === "TEXTAREA" ||
    el.isContentEditable === true
  );
}

export default function App() {
  const workspace = useGui((s) => s.workspace);
  const view = useGui((s) => s.view);

  // Wire the watcher, then auto-open the last valid workspace (GUI-F01).
  useEffect(() => {
    let cleanup: (() => void) | undefined;
    let cancelled = false;
    void (async () => {
      cleanup = await initListeners();
      const { last_valid } = await listRecents();
      if (!cancelled && last_valid) {
        try {
          await openWorkspace(last_valid);
        } catch {
          /* stale recent — stay on the gate */
        }
      }
    })();
    return () => {
      cancelled = true;
      cleanup?.();
    };
  }, []);

  // Global keyboard navigation (spec GUI-F07).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (isTypingTarget(e.target)) return;
      const st = useGui.getState();
      if (!st.workspace) return;
      const el = e.target as HTMLElement | null;

      switch (e.key) {
        case "1":
          st.setView("arena");
          break;
        case "2":
          st.setView("armory");
          break;
        case "3":
          st.setView("hud");
          break;
        case "Enter": {
          // Let native activation win on buttons/tabs/links (the tab guard).
          const role = el?.getAttribute("role");
          if (el && (el.tagName === "BUTTON" || el.tagName === "A" || role === "tab")) {
            return;
          }
          st.setView("armory");
          break;
        }
        case "ArrowDown":
        case "ArrowUp": {
          const roster = st.arena?.roster ?? [];
          if (roster.length === 0) return;
          const idx = roster.findIndex((r) => r.id === st.selected);
          const dir = e.key === "ArrowDown" ? 1 : -1;
          const next = roster[(idx + dir + roster.length) % roster.length];
          if (next) {
            st.selectHero(next.id);
            setSelectedHero(next.id);
          }
          e.preventDefault();
          break;
        }
        default:
          return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!workspace) {
    return (
      <>
        <AmbientField />
        <WorkspaceGate
          onPick={async (path) => {
            const target = path || (await pickFolder());
            if (!target) return;
            try {
              await openWorkspace(target);
            } catch {
              /* invalid workspace — stay on the gate */
            }
          }}
        />
      </>
    );
  }

  return (
    <>
      <AmbientField />
      {/* The HUD is a full-page command console (spec P3b-D1): it owns the whole
          canvas, so the arena chrome (objective sub-bar + roster rail) is hidden
          and the grid collapses those tracks — matching gui/design/hud-flow.html
          (header + stage + panel only). The right-rail HerdPulse carries the
          tempo the objective bar would show. */}
      <div className={view === "hud" ? "app hud-full" : "app"}>
        <TopNav />
        {view !== "hud" && <ObjectiveHeader />}
        <div className="body">
          {view !== "hud" && <RosterRail />}
          <div className="main">
            {/* Only the active view's body is mounted — inactive tabpanels stay
                empty (spec P3b Task 10). Beyond avoiding three views' effects
                (FlowTracks measuring, persona fetches) running at once, this keeps
                each view's text out of the others' queries: the selected hero's
                loadout tier (e.g. APEX) is rendered by the arena/armory builds AND
                the HUD inspector, so co-mounting would duplicate it. */}
            <section
              className={view === "arena" ? "view on" : "view"}
              id="arena"
              role="tabpanel"
              aria-labelledby="tab-arena"
              hidden={view !== "arena"}
            >
              {view === "arena" ? <Arena /> : null}
            </section>
            <section
              className={view === "armory" ? "view on" : "view"}
              id="armory"
              role="tabpanel"
              aria-labelledby="tab-armory"
              hidden={view !== "armory"}
            >
              {view === "armory" ? <Armory /> : null}
            </section>
            <section
              className={view === "hud" ? "view on" : "view"}
              id="hud"
              role="tabpanel"
              aria-labelledby="tab-hud"
              hidden={view !== "hud"}
            >
              {view === "hud" ? <Hud /> : null}
            </section>
          </div>
        </div>
        <footer className="foot">
          <span className="hint">
            <span className="kbd">↑↓</span> Navigate herd
          </span>
          <span className="hint">
            <span className="kbd">⏎</span> Open armory
          </span>
          <span className="hint">
            <span className="kbd">1</span>/<span className="kbd">2</span>/<span className="kbd">3</span> Arena · Armory · HUD
          </span>
          <span className="spacer" />
          <span className="integ">
            <span className="em">♛</span> The herd
          </span>
        </footer>
      </div>
    </>
  );
}
