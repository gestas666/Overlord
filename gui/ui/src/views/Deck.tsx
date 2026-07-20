// The COMMAND DECK view root (spec P3c / DECK-F01). Full-page console like the
// HUD: it owns its own sub-bar mode toggle, hangar grid and right dock, so the
// shell hides ObjectiveHeader + RosterRail for it (App). Modes: COMMAND (issue
// live herd orders) / COMPOSE (build + DEPLOY a squad, Tasks 11/12). The default
// mode is derived from herd liveness on open (DECK-F01), then user-toggled via
// the sub-bar buttons or key "C" (handled in App). Ports gui/design/deck.html.
import { useEffect, useState } from "react";
import { useGui } from "../store";
import SquadGrid from "../components/SquadGrid";

/** A live herd opens in COMMAND; an idle/empty herd opens in COMPOSE (DECK-F01). */
function livenessMode(arena: ReturnType<typeof useGui.getState>["arena"]): "command" | "compose" {
  return arena && arena.roster.length > 0 && arena.objective.live ? "command" : "compose";
}

export default function Deck() {
  const deckMode = useGui((s) => s.deckMode);
  const setDeckMode = useGui((s) => s.setDeckMode);
  // Deck-owned grid size (shared with the Compose branch, R6).
  const [gridSize, setGridSize] = useState(8);

  // Derive the default mode from liveness each time the deck is opened. The
  // panel is lazily mounted (App), so this runs on every open — matching the
  // spec's "opens in Compose / opens in Command" language.
  useEffect(() => {
    setDeckMode(livenessMode(useGui.getState().arena));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="deck-full-inner">
      <div className="sub">
        <div className="modetog" role="group" aria-label="Deck mode">
          <button
            type="button"
            aria-pressed={deckMode === "command"}
            onClick={() => setDeckMode("command")}
          >
            <span className="g" aria-hidden="true">▦</span>COMMAND
          </button>
          <button
            type="button"
            aria-pressed={deckMode === "compose"}
            onClick={() => setDeckMode("compose")}
          >
            <span className="g" aria-hidden="true">＋</span>COMPOSE
          </button>
        </div>
      </div>

      {deckMode === "command" ? (
        <div className="deckbody" data-testid="deck-command">
          <SquadGrid gridSize={gridSize} onGridSize={setGridSize} />
          {/* Task 9 docks the <MissionControlBar/> + dock ledger */}
        </div>
      ) : (
        <div className="deckbody" data-testid="deck-compose">
          {/* Tasks 11/12 mount the Squad Builder + launch manifest */}
        </div>
      )}
    </div>
  );
}
