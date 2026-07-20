// The COMMAND DECK view root (spec P3c / DECK-F01). Full-page console like the
// HUD: it owns its own sub-bar mode toggle, hangar grid and right dock, so the
// shell hides ObjectiveHeader + RosterRail for it (App). Modes: COMMAND (issue
// live herd orders) / COMPOSE (build + DEPLOY a squad, Tasks 11/12). The default
// mode is derived from herd liveness on open (DECK-F01), then user-toggled via
// the sub-bar buttons or key "C" (handled in App). Ports gui/design/deck.html.
import { useCallback, useEffect, useState } from "react";
import { useGui } from "../store";
import { herdAction } from "../api";
import { LONG, commandLabel, type ActionDef } from "../lib/actions";
import SquadGrid from "../components/SquadGrid";
import ActionRail from "../components/ActionRail";
import OrderLedger from "../components/OrderLedger";
import type { AgentCard } from "../types";

/** A live herd opens in COMMAND; an idle/empty herd opens in COMPOSE (DECK-F01). */
function livenessMode(arena: ReturnType<typeof useGui.getState>["arena"]): "command" | "compose" {
  return arena && arena.roster.length > 0 && arena.objective.live ? "command" : "compose";
}

export default function Deck() {
  const deckMode = useGui((s) => s.deckMode);
  const setDeckMode = useGui((s) => s.setDeckMode);
  const pushOrder = useGui((s) => s.pushOrder);
  const setPending = useGui((s) => s.setPending);
  // Deck-owned grid size (shared with the Compose branch, R6).
  const [gridSize, setGridSize] = useState(8);
  // Irreversible orders (ABORT/RECALL) route to a confirm seam that Task 9's
  // <ConfirmModal/> reads; here we only need the setter (fire-then-observe never
  // mutates domain state, N04). RE-ARM opens the loadout drawer (Task 14 mounts
  // <LoadoutEditor/> off editorTarget) — here we only need the setter.
  const [, setConfirm] = useState<{ action: ActionDef; args: string[]; target?: AgentCard } | null>(null);
  const [, setEditorTarget] = useState<{ cls: string; agentId?: string } | null>(null);

  // Derive the default mode from liveness each time the deck is opened. The
  // panel is lazily mounted (App), so this runs on every open — matching the
  // spec's "opens in Compose / opens in Command" language.
  useEffect(() => {
    setDeckMode(livenessMode(useGui.getState().arena));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Fire a verb, then rely on the watcher (no optimistic domain mutation, N04).
  const fire = useCallback(async (action: ActionDef, args: string[]) => {
    const command = commandLabel(action, args);
    const long = LONG.has(action.key);
    if (long) setPending(command);
    let ok = false;
    try { ok = (await herdAction(action.key, args)).ok; }
    catch { ok = false; }
    finally { if (long) setPending(null); }
    pushOrder({ ts: Date.now(), label: action.label, command, ok });
    // (N07) a false ok also drives a toast — see Task 9's toast wiring.
  }, [pushOrder, setPending]);

  // Per-card orders: reversible+no-text → fire; irreversible → confirm. Per-card
  // actions never need text — that path is mission-control-only (Task 9's onText).
  const onOrder = useCallback((action: ActionDef, args: string[], target?: AgentCard) => {
    if (action.irreversible) setConfirm({ action, args, target });
    else void fire(action, args);
  }, [fire]);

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
          <SquadGrid gridSize={gridSize} onGridSize={setGridSize} renderRail={(c) => (
            <ActionRail card={c}
              onOrder={(a, args) => onOrder(a, args, c)}
              onReArm={(card) => setEditorTarget({ cls: card.class, agentId: card.id })} />
          )} />
          <aside className="dock"><OrderLedger /></aside>
        </div>
      ) : (
        <div className="deckbody" data-testid="deck-compose">
          {/* Tasks 11/12 mount the Squad Builder + launch manifest */}
        </div>
      )}
    </div>
  );
}
