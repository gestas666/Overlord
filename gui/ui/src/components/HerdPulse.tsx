// The overview rail's HERD PULSE grid (spec P3b Task 9): four `.pcell` stats,
// every value derived from the real `ObjectiveDto` + roster (spec HUD-N05/D11) —
// throughput (mean of `objective.tempo`, peak `objective.tempo_peak`), avg
// delivery (`objective.reaction_ms`), tasks complete (`done/total`) and agents
// live (roster where `state !== "DOWN"`). No mockup literals.

import { useGui } from "../store";

export default function HerdPulse() {
  const objective = useGui((s) => s.arena?.objective);
  const roster = useGui((s) => s.arena?.roster ?? []);
  if (!objective) return null;

  const tempo = objective.tempo;
  const throughput = tempo.length
    ? tempo.reduce((a, b) => a + b, 0) / tempo.length
    : 0;
  const live = roster.filter((r) => r.state !== "DOWN").length;

  return (
    <div className="pulse">
      <div className="pcell">
        <span className="pl">Throughput 60s</span>
        <span className="pv">
          {throughput.toFixed(1)}
          <small>/s peak {objective.tempo_peak}</small>
        </span>
      </div>
      <div className="pcell">
        <span className="pl">Avg delivery</span>
        <span className="pv">
          {objective.reaction_ms == null ? "—" : Math.round(objective.reaction_ms)}
          <small>ms</small>
        </span>
      </div>
      <div className="pcell">
        <span className="pl">Tasks complete</span>
        <span className="pv">
          {objective.done}
          <small>/{objective.total}</small>
        </span>
      </div>
      <div className="pcell">
        <span className="pl">Agents live</span>
        <span className="pv">
          {live}
          <small>/{roster.length}</small>
        </span>
      </div>
    </div>
  );
}
