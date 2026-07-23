// The herd-wide mission-control bar (spec DECK-F04). Ports gui/design/deck.html's
// .herdbar. Each button surfaces its real drover verb. Text-taking verbs open a
// TextEntry (handled by the Deck via onText); COMPLETE/FRESH are irreversible →
// the Deck confirm modal (onOrder). Disabled with a reason when no herd is running.
import { ACTIONS, commandLabel, type ActionDef } from "../lib/actions";
import { useGui } from "../store";

export default function MissionControlBar({ onText, onOrder }: {
  onText: (action: ActionDef, defaultValue?: string) => void;   // REDIRECT/PROMPT/PLAN/CREATE
  onOrder: (action: ActionDef, args: string[]) => void;         // COMPLETE/FRESH (irreversible)
}) {
  const arena = useGui((s) => s.arena);
  const herdLive = !!arena?.objective.live && (arena?.roster.length ?? 0) > 0;
  const objective = arena?.objective.text ?? "";
  const reason = herdLive ? undefined : "No herd running — deploy or open a live workspace";
  const dispatchMode = arena?.dispatch_mode ?? "auto";
  const dispatchSource = arena?.dispatch_mode_source ?? "default";
  const MODES = ["auto", "gated", "manual"] as const;

  // The command hint shows each verb's REAL drover prefix (via VERB_WORDS inside
  // commandLabel) — REDIRECT→"drover goal set", PROMPT→"drover prompt", etc. — so
  // no button reads a bare "drover" (data honesty, N03).
  const cmd = (action: ActionDef, cls: string, onClick: () => void) => (
    <button type="button" className={`hcmd ${cls}`} disabled={!herdLive} title={reason} onClick={onClick}>
      {action.label}<span className="cc">{commandLabel(action, [])}</span>
    </button>
  );

  return (
    <div className="herdbar">
      {cmd(ACTIONS.REDIRECT, "", () => onText(ACTIONS.REDIRECT))}
      {cmd(ACTIONS.PROMPT, "", () => onText(ACTIONS.PROMPT))}
      {cmd(ACTIONS.PLAN, "toggle", () => onText(ACTIONS.PLAN))}
      {cmd(ACTIONS.CREATE, "", () => onText(ACTIONS.CREATE))}
      {/* COMPLETE's summary is the CURRENT objective, non-editable by design —
          the bar passes [objective] straight to the confirm/goal-done command. */}
      {cmd(ACTIONS.COMPLETE, "danger", () => onOrder(ACTIONS.COMPLETE, [objective]))}
      {cmd(ACTIONS.FRESH_RESTART, "danger", () => onOrder(ACTIONS.FRESH_RESTART, []))}
      <div className="dispatchmode" role="group" aria-label="Dispatch mode">
        <span className="dm-k">Dispatch</span>
        {MODES.map((m) => (
          <button
            key={m}
            type="button"
            className={"dm-seg" + (m === dispatchMode ? " on" : "")}
            aria-pressed={m === dispatchMode}
            disabled={!herdLive}
            title={reason}
            onClick={() => onOrder(ACTIONS.DISPATCH_MODE, [m])}
          >
            {m}
          </button>
        ))}
        <span className="dm-src">({dispatchSource})</span>
      </div>
    </div>
  );
}
