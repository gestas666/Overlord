// The ObjectiveBoard as a dependency DAG (P4e): nodes laid out by dependency
// depth (layoutDag), edges drawn via the tracks.ts bezier engine (faded when the
// prereq is done), each node carrying its unified blocker badges. WRITE-CAPABLE
// since P4f: selecting a `queued` node opens an edit rail — prereq chips with ✕ →
// `task_unblock`, `[+ prerequisite]` arms click-two-nodes pick-mode → `task_block`
// — both shelled through the `herd_action` funnel, so Rust re-validates every edit
// and the snapshot watcher re-projects it (no optimistic edge). A non-`queued`
// node's rail is read-only (D2). Positions are computed (layoutDag), not
// DOM-measured, so it renders correctly under jsdom with no layout.

import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { useGui } from "../store";
import { layoutDag, wouldCycle } from "../lib/dag";
import { herdAction } from "../api";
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
  const [picking, setPicking] = useState(false);
  const [editErr, setEditErr] = useState<string | null>(null);

  const nodes = useMemo(() => board.flatMap((l) => l.tasks), [board]);
  const selNode = useMemo(() => nodes.find((n) => n.id === selected) ?? null, [nodes, selected]);
  const selPrereqs = useMemo(
    () => (selNode ? depEdges.filter((e) => e.to === selNode.id).map((e) => e.from) : []),
    [depEdges, selNode],
  );
  const editable = selNode?.status === "queued";
  const { positioned, edges, width, height } = useMemo(
    () => layoutDag(nodes, depEdges),
    [nodes, depEdges],
  );

  // Fire an edge edit through the existing herd_action funnel, then rely on the
  // snapshot watcher (no optimistic domain mutation, N04). `herd_action` returns
  // Result<ActionOutcome, String>, so it REJECTS on a non-allow-listed verb, an
  // unresolvable drover CLI or no open workspace — guard both arms exactly like
  // Deck.tsx:87-89 / Deck.tsx:276-285, or the operator sees a silent no-op.
  async function edit(verb: "task_block" | "task_unblock", prereq: string) {
    if (!selNode) return;
    const dependent = selNode.id;
    setEditErr(null);
    setPicking(false);
    try {
      const r = await herdAction(verb, [dependent, "--after", prereq]);
      if (!r.ok) {
        // The honest refusal text comes from the store via the CLI's stderr
        // ("…would create a dependency cycle", "is already claimed", …).
        // `main()` returns anyhow::Result, so line 1 is prefixed "Error:".
        const first = (r.stderr ?? "").trim().split("\n")[0].replace(/^error:\s*/i, "");
        setEditErr(first || `exit ${r.code}`);
      }
    } catch (e) {
      setEditErr(e instanceof Error ? e.message : String(e));
    }
  }

  // Which nodes pick-mode may offer as a prerequisite. Deliberate layer split:
  // the store ALLOWS a `done` prereq (satisfied-from-birth); the board also hides
  // done/cancelled so pick-mode never offers a pointless or refused edge. Rust
  // stays authoritative for legality — this only narrows what we surface.
  function eligiblePrereq(candidate: string): boolean {
    if (!selNode || candidate === selNode.id) return false;
    if (selPrereqs.includes(candidate)) return false;
    const t = nodes.find((n) => n.id === candidate);
    if (t && (t.status === "done" || t.status === "cancelled")) return false;
    return !wouldCycle(depEdges, selNode.id, candidate);
  }

  // Spec §4d: `Esc` exits pick-mode. A window listener, not an element
  // `onKeyDown`: the nodes are plain divs with no `tabIndex`, so nothing inside
  // the DAG can hold focus or receive a key event. Bound ONLY while `picking` so
  // the board never swallows Escape for the rest of the app, and torn down on
  // unmount / when picking clears. Declared ABOVE the `nodes.length === 0` early
  // return — hooks must never be conditional.
  useEffect(() => {
    if (!picking) return;
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        setPicking(false);
        setEditErr(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [picking]);

  // A snapshot can claim the selected task mid-pick (the watcher re-projects every
  // ~1s): `editable` flips false and the rail correctly goes read-only per spec
  // §4d, so pick-mode MUST disarm too or the board asserts "read-only" while its
  // bright nodes still fire a `task_block` the store is certain to refuse.
  // `editErr` is deliberately NOT cleared — a refusal that landed just before the
  // claim snapshot has to stay readable.
  useEffect(() => {
    if (!editable) setPicking(false);
  }, [editable]);

  if (nodes.length === 0) {
    return (
      <div className="scroller" id="board">
        <div className="dag-empty">no tasks yet</div>
      </div>
    );
  }

  return (
    <div className="scroller" id="board">
      <div
        className="dag"
        style={{ width, height, position: "relative" }}
        onClick={(ev) => {
          // Spec §4d: an empty-canvas click exits pick-mode. `ev.target ===
          // ev.currentTarget` is the honest "landed on the canvas" test here:
          // every node is an absolutely-positioned CHILD and `.dag-edges` is
          // `pointer-events:none` (theme.css:1568), so this element is only ever
          // the target when the click hit bare canvas. A node click (or the
          // rail's `stopPropagation`) reports the node as `target` and is ignored,
          // leaving its own handler the only one that acts. Also drops the
          // selection so the edit rail closes with pick-mode.
          if (ev.target !== ev.currentTarget) return;
          setPicking(false);
          setEditErr(null);
          setSelected(null);
        }}
      >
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
          // In pick-mode an ELIGIBLE candidate must stay bright: `on` alone dims
          // every non-selected node, which would make pick-mode read as a dead
          // board and leave `.inelig` indistinguishable.
          const pickable = picking && selected !== n.id && eligiblePrereq(n.id);
          const on = selected == null || selected === n.id || pickable;
          const style = { left: n.x, top: n.y, width: n.w } as CSSProperties;
          return (
            <div
              key={n.id}
              data-id={n.id}
              className={
                `dag-node ${stateClass(n)}` +
                (selected === n.id ? " sel" : "") +
                (picking && selected !== n.id && !pickable ? " inelig" : "") +
                (on ? "" : " dim")
              }
              style={style}
              onClick={() => {
                if (picking && selected != null) {
                  // Clicking the node being edited is a pick-mode CANCEL with Esc's
                  // semantics — it must not also drop the selection and close the
                  // rail (the anchor node is the largest hit target on screen and
                  // is deliberately never dimmed, since `.inelig` would disable the
                  // rail's own ✕ / + buttons).
                  if (n.id === selected) {
                    setPicking(false);
                    setEditErr(null);
                    return;
                  }
                  if (pickable) void edit("task_block", n.id);
                  return;
                }
                setPicking(false);
                setEditErr(null);
                setSelected((cur) => (cur === n.id ? null : n.id));
              }}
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
              {selected === n.id ? (
                <div className="dn-edit" onClick={(ev) => ev.stopPropagation()}>
                  {selPrereqs.length > 0 ? (
                    <div className="dn-prereqs">
                      {selPrereqs.map((p) => (
                        <span key={p} className="pchip">
                          {p}
                          {editable ? (
                            <button type="button" aria-label={`remove ${p}`}
                              onClick={() => void edit("task_unblock", p)}>✕</button>
                          ) : null}
                        </span>
                      ))}
                    </div>
                  ) : null}
                  {editable ? (
                    <button type="button" className="addprereq"
                      onClick={() => { setPicking((v) => !v); setEditErr(null); }}>
                      {picking ? "pick a prerequisite…" : "+ prerequisite"}
                    </button>
                  ) : (
                    <span className="dn-ro">prereqs are read-only once {n.status}</span>
                  )}
                  {editErr ? <span className="ederr" role="alert">{editErr}</span> : null}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
    </div>
  );
}
