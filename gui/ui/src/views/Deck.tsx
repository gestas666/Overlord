// The COMMAND DECK view root (spec P3c / DECK-F01). Full-page console like the
// HUD: it owns its own sub-bar mode toggle, hangar grid and right dock, so the
// shell hides ObjectiveHeader + RosterRail for it (App). Modes: COMMAND (issue
// live herd orders) / COMPOSE (build + DEPLOY a squad, Tasks 11/12). The default
// mode is derived from herd liveness on open (DECK-F01), then user-toggled via
// the sub-bar buttons or key "C" (handled in App). Ports gui/design/deck.html.
import { useCallback, useEffect, useState } from "react";
import { useGui } from "../store";
import { herdAction } from "../api";
import { LONG, commandLabel, consequence, type ActionDef } from "../lib/actions";
import SquadGrid from "../components/SquadGrid";
import ActionRail from "../components/ActionRail";
import OrderLedger from "../components/OrderLedger";
import MissionControlBar from "../components/MissionControlBar";
import TextEntry from "../components/TextEntry";
import ConfirmModal from "../components/ConfirmModal";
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
  const arena = useGui((s) => s.arena);
  // Deck-owned grid size (shared with the Compose branch, R6).
  const [gridSize, setGridSize] = useState(8);
  // Irreversible orders (COMPLETE/FRESH/ABORT/RECALL) route to a confirm seam that
  // <ConfirmModal/> reads; text-taking herd orders (REDIRECT/PROMPT/PLAN/CREATE)
  // open <TextEntry/>. Fire-then-observe never mutates domain state (N04). RE-ARM
  // opens the loadout drawer (Task 14 mounts <LoadoutEditor/> off editorTarget).
  const [confirm, setConfirm] = useState<{ action: ActionDef; args: string[]; target?: AgentCard } | null>(null);
  const [text, setText] = useState<{ action: ActionDef; def: string } | null>(null);
  const [, setEditorTarget] = useState<{ cls: string; agentId?: string } | null>(null);
  // The squad name THIS deck launched (Task 12 wires the setter); until then no
  // deck-launched team is known, so FRESH RESTART names "the running herd" (R7/N03).
  const [deployedTeam] = useState<string | null>(null);
  // Transient failure banner (N07): a shell-out/writer non-ok surfaces here.
  const [toast, setToast] = useState<{ label: string; command: string } | null>(null);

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
    // (N07) a failed order surfaces a toast alongside its Order-Ledger entry.
    if (!ok) setToast({ label: action.label, command });
  }, [pushOrder, setPending]);

  // Per-card orders: reversible+no-text → fire; irreversible → confirm. Per-card
  // actions never need text — that path is mission-control-only (onText below).
  const onOrder = useCallback((action: ActionDef, args: string[], target?: AgentCard) => {
    if (action.irreversible) setConfirm({ action, args, target });
    else void fire(action, args);
  }, [fire]);

  // Text-taking herd orders (REDIRECT/PROMPT/PLAN/CREATE) open the inline entry.
  const onText = useCallback((action: ActionDef, def = "") => setText({ action, def }), []);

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
          <SquadGrid gridSize={gridSize} onGridSize={setGridSize}
            control={<MissionControlBar onText={onText} onOrder={(a, args) => onOrder(a, args)} />}
            renderRail={(c) => (
              <ActionRail card={c}
                onOrder={(a, args) => onOrder(a, args, c)}
                onReArm={(card) => setEditorTarget({ cls: card.class, agentId: card.id })} />
            )} />
          <aside className="dock"><OrderLedger /></aside>

          {text && (
            <TextEntry
              label={text.action.label}
              placeholder={`${text.action.label.toLowerCase()}…`}
              defaultValue={text.def}
              onSubmit={(v) => { setText(null); void fire(text.action, [v]); }}
              onCancel={() => setText(null)}
            />
          )}
          {confirm && arena && (
            <ConfirmModal
              action={confirm.action}
              consequence={consequence(confirm.action, arena, confirm.target, deployedTeam)}
              command={commandLabel(confirm.action, confirm.args)}
              onAuthorize={() => { const c = confirm; setConfirm(null); void fire(c.action, c.args); }}
              onClose={() => setConfirm(null)}
            />
          )}
          {toast && (
            <div className="toastwrap">
              <div className="toast" role="alert" onClick={() => setToast(null)}>
                <span className="ti" aria-hidden="true">✕</span>{toast.label} failed
                <span className="cc">{toast.command}</span>
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="deckbody" data-testid="deck-compose">
          {/* Tasks 11/12 mount the Squad Builder + launch manifest */}
        </div>
      )}
    </div>
  );
}
