import { ACTIONS, type ActionDef } from "../lib/actions";
import { useGui } from "../store";

/** The pending-gates tray (DSURF-F05): every un-cleared dispatch gate with a
 * one-click APPROVE (and a HOLD to re-withhold / undo an approve). Lives on the
 * write-capable Command Deck; empty → renders nothing (no idle clutter). A
 * self-contained `.psec` so a future questions tray can sit beside it. */
export default function GatesTray({
  onGate,
}: {
  onGate: (action: ActionDef, taskId: string) => void;
}) {
  const gates = useGui((s) => s.arena?.gates ?? []);
  if (gates.length === 0) return null;
  return (
    <div className="psec gates">
      <h4>
        Gates <span className="r">{gates.length} awaiting you</span>
      </h4>
      <div className="gaterows">
        {gates.map((g) => (
          <div className={`gaterow ${g.state}`} key={g.task_id}>
            <span className="gt">
              <b>{g.title}</b>
              <span className="gi">
                {g.task_id}
                {g.state === "held" ? " · HELD" : ""}
              </span>
            </span>
            <span className="gbtns">
              <button
                type="button"
                className="gbtn approve"
                onClick={() => onGate(ACTIONS.GATE_APPROVE, g.task_id)}
              >
                APPROVE
              </button>
              <button
                type="button"
                className="gbtn hold"
                onClick={() => onGate(ACTIONS.GATE_HOLD, g.task_id)}
              >
                HOLD
              </button>
            </span>
          </div>
        ))}
      </div>
    </div>
  );
}
