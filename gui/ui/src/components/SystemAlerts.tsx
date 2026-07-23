// The overview rail's SYSTEM ALERTS list (spec P3b Task 9). One `.arow` per
// `arena.alerts` entry — a severity dot (`.sv`), the `.at` head (`<b>`) + `.aa`
// body — ported from the mockup's alerts markup. Clicking a row calls
// `onSelect(agent)` (the flagged agent id), which the panel routes into the
// inspector. Every field derives from the real `AlertDto` (spec HUD-N05/D11);
// nothing is hardcoded.

import { useGui } from "../store";

export default function SystemAlerts({
  onSelect,
}: {
  onSelect: (agent: string) => void;
}) {
  const alerts = useGui((s) => s.arena?.alerts ?? []);
  return (
    <div className="alerts">
      {alerts.map((a, i) => (
        <div
          className={`arow ${a.severity}`}
          key={`${a.agent}-${a.kind}-${i}`}
          // Agentless alerts (strand/parked) point at a task, not a hero — don't
          // route the click into the hero inspector.
          style={{ cursor: a.agent ? "pointer" : "default" }}
          onClick={() => a.agent && onSelect(a.agent)}
        >
          <span className="sv" />
          <span className="at">
            <b>{a.head}</b>
            <span className="aa">{a.body}</span>
          </span>
        </div>
      ))}
    </div>
  );
}
