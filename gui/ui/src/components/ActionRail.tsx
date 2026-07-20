// The per-card action rail (spec DECK-F03/N03). Ported from gui/design/deck.html
// railButtons(): RALLY / RE-ARM / REQUEUE / ABORT / RECALL, gated per agent-state.
// Each control SURFACES its exact drover command (data-cmd + hover cmdline). RE-ARM
// is navigation → onReArm (opens the loadout editor), never a shell-out or confirm.
// Irreversible orders (ABORT/RECALL) route through onOrder → the Deck confirm modal.
import { useState } from "react";
import { ACTIONS, DEFAULT_NUDGE, commandLabel, type ActionDef } from "../lib/actions";
import type { AgentCard } from "../types";

export default function ActionRail({ card, onOrder, onReArm }: {
  card: AgentCard;
  onOrder: (action: ActionDef, args: string[]) => void;
  onReArm: (card: AgentCard) => void;
}) {
  const down = card.state === "DOWN";
  const taskId = card.task?.id ?? null;
  const [line, setLine] = useState<string>("$ drover — hover an action");

  const btn = (action: ActionDef, args: string[], cls: string, glyph: string, opts?: { disabled?: boolean }) => {
    const cmd = commandLabel(action, args);
    return (
      <button
        type="button"
        className={`ab ${cls}`}
        data-cmd={cmd}
        disabled={opts?.disabled}
        onMouseEnter={() => setLine(`$ ${cmd}`)}
        onFocus={() => setLine(`$ ${cmd}`)}
        onClick={(e) => { e.stopPropagation(); onOrder(action, args); }}
      >
        <span className="gi" aria-hidden="true">{glyph}</span>{action.label}
      </button>
    );
  };

  return (
    <div className="rail">
      <div className="rrow">
        {btn(ACTIONS.RALLY, [card.id, DEFAULT_NUDGE], "rally", "⇈", { disabled: down })}
        <button type="button" className="ab rearm"
          onMouseEnter={() => setLine("$ open loadout editor")} onFocus={() => setLine("$ open loadout editor")}
          onClick={(e) => { e.stopPropagation(); onReArm(card); }}>
          <span className="gi" aria-hidden="true">⟳</span>RE-ARM
        </button>
        {taskId && btn(ACTIONS.REQUEUE, [taskId], "requeue", "↺")}
        {taskId && !down && btn(ACTIONS.ABORT, [taskId], "abort", "✕")}
        {btn(ACTIONS.RECALL, [card.id], "recall", "⏻")}
      </div>
      <div className="cmdline">{line}</div>
    </div>
  );
}
