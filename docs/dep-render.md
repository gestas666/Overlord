# Dependency DAG on the ObjectiveBoard (P4e)

The **ObjectiveBoard** (Arena tab) renders the compiled task-dependency graph the
orchestrator builds when it slices a backlog item into tasks (P4b-1). Instead of a flat
kanban, you see the whole plan: what depends on what, what is ready, and where a blocker
stalls a cascade.

## Reading the board

**Edges (arrows)** point **prerequisite → dependent** ("must finish before"). An edge is
drawn **faded** once its prerequisite is `done` (satisfied), so the overall plan shape
*and* the still-blocked frontier are both visible at a glance.

**Node color** (left border) is the node's *primary* state, one per node, by priority:

| State | Meaning |
|-------|---------|
| `done` | terminal — the task completed (dimmed) |
| in-progress | claimed or in review |
| ready | queued and every prerequisite is `done` |
| blocked | queued with at least one unmet prerequisite |
| cancelled | cancelled (muted) |

**Badges** stack on a node and carry the *orthogonal* holds — a node can honestly show
several at once (e.g. blocked ×1 **and** awaiting an answer):

- `✕ BLOCKED ×n` — n prerequisites are not yet done (the specific prereqs are named in the data).
- `⛓ GATE` — a dispatch gate on this task is un-cleared (P4b-2/P4c).
- `❓ AWAITING` — an open operator question concerns this task (P4d).
- `⚠ PARKED` — the task was poison-parked or stranded during dispatch (P4c).
- `▶ READY` — queued with all prerequisites met.

## Acting on the board

Clicking a node selects and emphasizes it (and its edges). As of **v0.15.0 (P4f)** that
selection seam carries real actions: a selected **queued** node opens an edit rail where you
can drop a prerequisite (`✕`) or add one by clicking a second node — see
[dep-editing.md](dep-editing.md). A selected non-queued node shows the same rail read-only,
because a prerequisite can only withhold a task that has not started.

Everything else on the board remains read-only visualization. To clear a gate or answer a
question, use the Command Deck's existing trays — approve/hold a gate, or reply in the
clarification tray. On the next snapshot the node's badge clears.

## Degradation

- **No dependencies among tasks** → the nodes lay out as a readable grid (a zero-edge DAG
  is still a board).
- **No tasks** → the empty state.
- **A legacy pre-v0.10 herd.db** (no `task_deps` table) → nodes render with no edges and no
  blocker badges — its honest state, never an error.

All *state* (readiness, blockers, holds, edge-satisfied) is computed in Rust and sent to the
webview; only node **placement** (x/y) is computed in the browser. The board never derives
readiness itself.
