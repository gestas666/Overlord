// The ObjectiveBoard as a dependency DAG (P4e): nodes laid out by dependency
// depth (layoutDag), edges drawn via the tracks.ts bezier engine (faded when the
// prereq is done), each node carrying its unified blocker badges. Read-only:
// clicking a node selects/emphasizes it (the seam a later slice hangs inline
// actions on). Positions are computed (layoutDag), not DOM-measured, so it
// renders correctly under jsdom with no layout.

import { useMemo, useState, type CSSProperties } from "react";
import { useGui } from "../store";
import { layoutDag } from "../lib/dag";
import type { TaskNode } from "../types";

/** Primary color class: done -> in-progress -> ready -> blocked (status + readiness). */
function stateClass(n: TaskNode): string {
  if (n.status === "done") return "st-done";
  if (n.status === "cancelled") return "st-cancel";
  if (n.status === "claimed" || n.status === "review") return "st-active";
  return n.ready ? "st-ready" : "st-blocked";
}

export default function ObjectiveBoard() {
  const board = useGui((s) => s.arena?.board ?? []);
  const depEdges = useGui((s) => s.arena?.dep_edges ?? []);
  const [selected, setSelected] = useState<string | null>(null);

  const nodes = useMemo(() => board.flatMap((l) => l.tasks), [board]);
  const { positioned, edges, width, height } = useMemo(
    () => layoutDag(nodes, depEdges),
    [nodes, depEdges],
  );

  if (nodes.length === 0) {
    return (
      <div className="scroller" id="board">
        <div className="dag-empty">no tasks yet</div>
      </div>
    );
  }

  return (
    <div className="scroller" id="board">
      <div className="dag" style={{ width, height, position: "relative" }}>
        <svg className="dag-edges" viewBox={`0 0 ${width} ${height}`} width={width} height={height}>
          {edges.map((e) => {
            const on = selected == null || selected === e.from || selected === e.to;
            return (
              <path
                key={`${e.from}-${e.to}`}
                d={e.d}
                fill="none"
                className={"dag-edge" + (e.satisfied ? " sat" : "") + (on ? "" : " dim")}
              />
            );
          })}
        </svg>
        {positioned.map((n) => {
          const on = selected == null || selected === n.id;
          const style = { left: n.x, top: n.y, width: n.w } as CSSProperties;
          return (
            <div
              key={n.id}
              data-id={n.id}
              className={`dag-node ${stateClass(n)}${selected === n.id ? " sel" : ""}${on ? "" : " dim"}`}
              style={style}
              onClick={() => setSelected((cur) => (cur === n.id ? null : n.id))}
            >
              <div className="dn-title">{n.title}</div>
              <div className="dn-meta">
                {n.assignee ? <span className="dn-owner">{n.assignee}</span> : null}
                {!n.assignee && n.target_role ? <span className="dn-pool">⇢ {n.target_role}</span> : null}
              </div>
              <div className="dn-badges">
                {!n.ready && n.blocked_by.length > 0 ? (
                  <span className="badge b-block">✕ BLOCKED ×{n.blocked_by.length}</span>
                ) : null}
                {n.gate_held ? <span className="badge b-gate">⛓ GATE</span> : null}
                {n.awaiting_answer ? <span className="badge b-ask">❓ AWAITING</span> : null}
                {n.stranded ? <span className="badge b-park">⚠ PARKED</span> : null}
                {n.ready && n.status === "queued" ? <span className="badge b-ready">▶ READY</span> : null}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
