// The `.head` — DROVER brand sigil, the [ARENA][ARMORY] tablist bound to the
// store's view routing, and the HUD cells (Mode / Herd LIVE / Mission Clock).
// Ports the mockup header markup + class names verbatim so the ported theme.css
// styles it identically. A stale chip appears when the watcher goes silent.

import { useEffect, useState } from "react";
import { useGui } from "../store";
import VoxStrip from "./VoxStrip";
import VoiceLog from "./VoiceLog";

/** Format a millisecond mission clock as `hh:mm:ss` (spec GUI-F09). */
function formatClock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const hh = String(Math.floor(s / 3600)).padStart(2, "0");
  const mm = String(Math.floor((s % 3600) / 60)).padStart(2, "0");
  const ss = String(s % 60).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export default function TopNav() {
  const view = useGui((s) => s.view);
  const setView = useGui((s) => s.setView);
  const conn = useGui((s) => s.conn);
  const objective = useGui((s) => s.arena?.objective);
  const [logOpen, setLogOpen] = useState(false);

  // Escape closes the popover, matching every other dismissible panel in the
  // app (ConfirmModal, LoadoutEditor). Only wired while open, same pattern as
  // those two, so it never intercepts Escape elsewhere.
  useEffect(() => {
    if (!logOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setLogOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [logOpen]);

  return (
    <header className="head">
      <div className="brand">
        <div className="sig" aria-hidden="true">♛</div>
        <div>
          <b>DROVER</b>
          <div className="sub">THE ARENA</div>
        </div>
      </div>

      <nav className="tabs" role="tablist" aria-label="Views">
        <button
          className="tab"
          id="tab-arena"
          role="tab"
          aria-selected={view === "arena"}
          aria-controls="arena"
          onClick={() => setView("arena")}
        >
          <span className="glyph">◈</span>Arena<span className="k">[1]</span>
        </button>
        <button
          className="tab"
          id="tab-armory"
          role="tab"
          aria-selected={view === "armory"}
          aria-controls="armory"
          onClick={() => setView("armory")}
        >
          <span className="glyph">⛨</span>Armory<span className="k">[2]</span>
        </button>
        <button
          className="tab"
          id="tab-hud"
          role="tab"
          aria-selected={view === "hud"}
          aria-controls="hud"
          onClick={() => setView("hud")}
        >
          <span className="glyph">◎</span>HUD<span className="k">[3]</span>
        </button>
        <button
          className="tab"
          id="tab-deck"
          role="tab"
          aria-selected={view === "deck"}
          aria-controls="deck"
          onClick={() => setView("deck")}
        >
          <span className="glyph">▦</span>Deck<span className="k">[4]</span>
        </button>
      </nav>

      <VoxStrip onOpenLog={() => setLogOpen((v) => !v)} />
      {logOpen ? (
        <div className="voxlog-pop">
          <VoiceLog onClose={() => setLogOpen(false)} />
        </div>
      ) : null}

      <div className="hud">
        <div className="cell">
          <div className="k">Mode</div>
          <div className="v" style={{ color: "var(--amber)" }}>
            {(objective?.mode ?? "").toUpperCase()}
          </div>
        </div>
        <div className="cell">
          <div className="k">Herd</div>
          <div className="v">
            {objective?.live ? (
              <span className="live">
                <span className="dot" />
                LIVE
              </span>
            ) : (
              <span className="idle">IDLE</span>
            )}
          </div>
        </div>
        <div className="cell">
          <div className="k">Mission Clock</div>
          <div className="v clock">{formatClock(objective?.clock_ms ?? 0)}</div>
        </div>
        {conn === "stale" && (
          <div className="stale" role="status">
            <span className="dot" />
            SIGNAL STALE
          </div>
        )}
      </div>
    </header>
  );
}
