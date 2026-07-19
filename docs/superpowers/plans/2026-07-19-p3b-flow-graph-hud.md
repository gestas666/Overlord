# P3b — Live Herd Flow-Graph HUD Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add the HUD — a third view rendering the herd as a squad-grouped grid of portrait persona cards with animated flow tracks between them, a system-alerts + herd-pulse + chronicle overview, and a per-agent inspector — all derived honestly from real data.

**Architecture:** Reuse the shipped read-only pipeline (`watcher.rs` → `snapshot`/`events` IPC). Grow `ArenaDto` in `dto.rs` with `graph.edges`, `alerts`, and per-card `task`+`comms`, all derived in Rust from `Snapshot`. The webview adds a `Hud.tsx` view: a CSS-grid card layout + a runtime-measured SVG track/particle overlay + a context-sensitive right rail. No new Tauri command, no second watcher, no React Flow / PixiJS.

**Tech Stack:** Rust + Tauri v2 (backend, read-only), React 18 + Vite + TypeScript + zustand (webview), Vitest (frontend TDD), `serde` golden fixture as the cargo↔Vitest contract. SVG `animateMotion` for particles.

## Global Constraints

*(Copied verbatim from `docs/superpowers/specs/2026-07-19-p3b-flow-graph-hud-design.md` §3. Every task's requirements implicitly include these.)*

- Read-only absolute: no write-shaped command or IPC; DB via `Store::open_read_only` (HUD-N01).
- All domain derivation in Rust (`build_arena_dto`); webview computes no domain state — layout/presentation/particles/feed-filtering only (HUD-N02).
- Self-contained + CSP-safe: no external hosts/fonts/CDNs; particles are SVG/rAF; persona bytes over IPC as data URLs (HUD-N03).
- No new IPC channel and no second watcher: the enlarged `ArenaDto` rides the existing `snapshot` push; `events` unchanged (HUD-N04, HUD-D9).
- Data honesty absolute: every edge/alert/card field derives from real `Snapshot` data — no literals, no fabricated topology; pinned by Rust tests against the golden fixture (HUD-N05, HUD-D11).
- Rendering = custom CSS grid + SVG track/particle overlay; **no React Flow / AntV G6 / PixiJS** for v1 (HUD-D6, HUD-D7).
- Prod persona art is full-res via the existing `persona_image` IPC — no crops in prod (HUD-D10).
- Visual values fixed by `gui/design/hud-flow.html` (HUD-D12): card ≈184px tall (COMMAND 196px), inter-card gutter 76px, inter-band gap 42px, squad bands COMMAND/OPERATIVES/RECON, message tracks colored by source, assignment tracks faint dashed, DOWN cards desaturated, alert badge on flagged cards, tier badges APEX/ELITE/SCOUT.
- Version bump v0.5.0 → **v0.6.0** (HUD-D13).

**Branch first:** `git checkout -b p3b-flow-graph-hud` (spec + plan already committed on master).

---

### Task 1: Graph edges DTO (messages + task-assignment)

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (add `EdgeDto`, `GraphDto`, `graph_of`; call from `build_arena_dto`)
- Test: `gui/src-tauri/src/dto.rs` (`#[cfg(test)]`)

**Interfaces:**
- Consumes: `drover::snapshot::Snapshot` (`messages: Vec<MessageRecord>`, `tasks: Vec<TaskRecord>`), `drover::snapshot::agent_hex`, `drover::roles::canonical_role`.
- Produces: `pub struct EdgeDto { from, to, kind, count, last_kind, color }`, `pub struct GraphDto { edges: Vec<EdgeDto> }`, `pub fn graph_of(snap: &Snapshot) -> GraphDto`. `ArenaDto` gains `pub graph: GraphDto`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn graph_edges_derive_from_messages_and_tasks() {
    let ws = seed_workspace();
    let dto = build_arena_dto(&fixture_snapshot(), ws.path());
    let edges = &dto.graph.edges;
    // task-assignment: orchestrator created every task; assigned_to becomes a distinct assign edge
    let assign: Vec<_> = edges.iter().filter(|e| e.kind == "assign").collect();
    assert!(assign.iter().any(|e| e.from == "orchestrator" && e.to == "worker-1"));
    // no self-edges, no null assignees
    assert!(edges.iter().all(|e| e.from != e.to));
    // message edges carry a real count + source color (agent_hex of `from`)
    // fixture_snapshot() seeds two worker-1 -> reviewer-1 messages (added below)
    let msg = edges.iter().find(|e| e.kind == "msg" && e.from == "worker-1" && e.to == "reviewer-1")
        .expect("missing worker-1 -> reviewer-1 message edge");
    assert_eq!(msg.count, 2);
    assert_eq!(msg.last_kind, "send");
    assert_eq!(msg.color, drover::snapshot::agent_hex("worker-1", "worker"));
}
```

Extend `fixture_snapshot()` to seed messages (currently `messages: Vec::new()`):

```rust
// inside fixture_snapshot(), replace `messages: Vec::new(),`
messages: vec![
    MessageRecord { id: 1, from_agent: "worker-1".into(), to_agent: "reviewer-1".into(),
        content: "please review".into(), created_at: now - 40_000, read_at: None,
        kind: "send".into(), task_id: Some("t-c00001".into()), reply_to: None },
    MessageRecord { id: 2, from_agent: "worker-1".into(), to_agent: "reviewer-1".into(),
        content: "bump".into(), created_at: now - 20_000, read_at: None,
        kind: "send".into(), task_id: None, reply_to: Some(1) },
    MessageRecord { id: 3, from_agent: "reviewer-1".into(), to_agent: "orchestrator".into(),
        content: "verdict READY".into(), created_at: now - 8_000, read_at: None,
        kind: "send".into(), task_id: None, reply_to: None },
],
```
(add `use drover::store::MessageRecord;` to the test module imports.)

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover-gui graph_edges_derive -- --nocapture`
Expected: FAIL — `no field graph on ArenaDto` / `graph_of not found`.

- [ ] **Step 3: Write minimal implementation**

Add the types + deriver to `dto.rs`:

```rust
#[derive(Debug, Clone, Serialize)]
pub struct EdgeDto {
    pub from: String,
    pub to: String,
    pub kind: String, // "msg" | "assign"
    pub count: i64,
    pub last_kind: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphDto {
    pub edges: Vec<EdgeDto>,
}

/// Honest edges: message edges aggregate `messages` by (from,to); assignment
/// edges are the distinct (created_by, assigned_to) of assigned tasks. No
/// self-edges, no null endpoints, no fabricated topology (spec HUD-F04/D11).
pub fn graph_of(snap: &Snapshot) -> GraphDto {
    use std::collections::BTreeMap;
    // message edges, aggregated + ordered by (from,to)
    let mut agg: BTreeMap<(String, String), (i64, String)> = BTreeMap::new();
    for m in &snap.messages {
        if m.from_agent == m.to_agent {
            continue;
        }
        let e = agg
            .entry((m.from_agent.clone(), m.to_agent.clone()))
            .or_insert((0, String::new()));
        e.0 += 1;
        e.1 = m.kind.clone(); // messages arrive in id order → last wins
    }
    let mut edges: Vec<EdgeDto> = agg
        .into_iter()
        .map(|((from, to), (count, last_kind))| {
            let role = snap
                .agents
                .iter()
                .find(|a| a.id == from)
                .map(|a| a.role.as_str())
                .unwrap_or("worker");
            let color = snapshot::agent_hex(&from, role).to_string();
            EdgeDto { from, to, kind: "msg".into(), count, last_kind, color }
        })
        .collect();
    // task-assignment edges: distinct (created_by, assigned_to)
    let mut seen: std::collections::BTreeSet<(String, String)> = Default::default();
    for t in &snap.tasks {
        if let Some(to) = &t.assigned_to {
            if &t.created_by == to {
                continue;
            }
            if seen.insert((t.created_by.clone(), to.clone())) {
                edges.push(EdgeDto {
                    from: t.created_by.clone(),
                    to: to.clone(),
                    kind: "assign".into(),
                    count: 0,
                    last_kind: String::new(),
                    color: String::new(),
                });
            }
        }
    }
    GraphDto { edges }
}
```

Add `pub graph: GraphDto,` to `struct ArenaDto`, and in `build_arena_dto`, before the final `ArenaDto { ... }`:
```rust
let graph = graph_of(snap);
```
then add `graph,` to the returned struct literal.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p drover-gui graph_edges_derive`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs
git commit -m "feat(gui): derive honest flow-graph edges (messages + task-assignment) in ArenaDto"
```

---

### Task 2: System-alerts DTO (health, danger-first)

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (add `AlertDto`, `alerts_of`; call from `build_arena_dto`)
- Test: `gui/src-tauri/src/dto.rs`

**Interfaces:**
- Consumes: `Snapshot` (`agents`, `tasks`, `events`), `drover::snapshot::{presence, STALE_MS}`.
- Produces: `pub struct AlertDto { severity, agent, kind, head, body }`, `pub fn alerts_of(snap: &Snapshot) -> Vec<AlertDto>`. `ArenaDto` gains `pub alerts: Vec<AlertDto>`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn alerts_derive_danger_first_from_state() {
    let ws = seed_workspace();
    let dto = build_arena_dto(&fixture_snapshot(), ws.path());
    let a = &dto.alerts;
    assert!(!a.is_empty());
    // danger (a DOWN agent) sorts before any warn
    assert_eq!(a[0].severity, "danger");
    assert_eq!(a[0].agent, "researcher-1"); // presence == dead in the fixture
    assert!(a.iter().all(|x| x.severity == "danger" || x.severity == "warn"));
    // a review bottleneck warn exists (reviewer-1 holds 2 review-lane tasks)
    assert!(a.iter().any(|x| x.kind == "bottleneck" && x.agent == "reviewer-1"));
    // a loop-guard warn exists (fixture logs loop_break for worker-1)
    assert!(a.iter().any(|x| x.kind == "loop" && x.agent == "worker-1"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover-gui alerts_derive`
Expected: FAIL — `no field alerts` / `alerts_of not found`.

- [ ] **Step 3: Write minimal implementation**

```rust
#[derive(Debug, Clone, Serialize)]
pub struct AlertDto {
    pub severity: String, // "danger" | "warn"
    pub agent: String,
    pub kind: String, // "down" | "bottleneck" | "lease" | "loop" | "idle"
    pub head: String,
    pub body: String,
}

const LEASE_WARN_MS: i64 = 3 * 60_000; // surface a lease within 3 min of expiry
const REVIEW_BOTTLENECK: usize = 2; // >=2 review-lane tasks on one reviewer

/// Health alerts derived from real state, ordered danger-first (spec HUD-F08).
pub fn alerts_of(snap: &Snapshot) -> Vec<AlertDto> {
    let now = snap.now;
    let mut out: Vec<AlertDto> = Vec::new();

    // DOWN agents (danger)
    for a in &snap.agents {
        if snapshot::presence(a.last_seen, a.joined_at, now) == "dead" {
            let ago = fmt_ago(a.last_seen.unwrap_or(a.joined_at), now);
            out.push(AlertDto {
                severity: "danger".into(), agent: a.id.clone(), kind: "down".into(),
                head: format!("{} DOWN", a.id),
                body: format!("Last seen {ago} · relaunch to resume"),
            });
        }
    }
    // review bottleneck (warn): >=2 review-lane tasks on one assignee
    {
        use std::collections::BTreeMap;
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for t in &snap.tasks {
            if t.status == "review" {
                if let Some(to) = &t.assigned_to {
                    *by.entry(to.as_str()).or_insert(0) += 1;
                }
            }
        }
        for (agent, n) in by {
            if n >= REVIEW_BOTTLENECK {
                out.push(AlertDto {
                    severity: "warn".into(), agent: agent.into(), kind: "bottleneck".into(),
                    head: "Review bottleneck".into(),
                    body: format!("{agent} · {n} tasks converging"),
                });
            }
        }
    }
    // lease expiring (warn)
    for t in &snap.tasks {
        if let (Some(exp), Some(to)) = (t.lease_expires_at, &t.assigned_to) {
            let left = exp - now;
            if left > 0 && left <= LEASE_WARN_MS {
                out.push(AlertDto {
                    severity: "warn".into(), agent: to.clone(), kind: "lease".into(),
                    head: "Lease expiring".into(),
                    body: format!("{to} · {} · {}m left", t.id, (left / 60_000).max(0) + 1),
                });
            }
        }
    }
    // loop guard (warn): an agent with a loop_break event
    {
        use std::collections::BTreeSet;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in &snap.events {
            if e.kind == "loop_break" {
                if let Some(a) = &e.agent {
                    if seen.insert(a.as_str()) {
                        out.push(AlertDto {
                            severity: "warn".into(), agent: a.clone(), kind: "loop".into(),
                            head: "Loop guard tripped".into(),
                            body: format!("{a} · repeat detected, nudged"),
                        });
                    }
                }
            }
        }
    }
    // idle/nudged (warn): a stale agent that was recently nudged
    for a in &snap.agents {
        let stale = snapshot::presence(a.last_seen, a.joined_at, now) == "stale";
        let nudged = snap
            .events
            .iter()
            .any(|e| e.kind == "nudge" && e.agent.as_deref() == Some(a.id.as_str()));
        if stale && nudged {
            let ago = fmt_ago(a.last_seen.unwrap_or(a.joined_at), now);
            out.push(AlertDto {
                severity: "warn".into(), agent: a.id.clone(), kind: "idle".into(),
                head: "Agent idle".into(),
                body: format!("{} · {ago} silent · nudged", a.id),
            });
        }
    }
    out.sort_by_key(|x| if x.severity == "danger" { 0 } else { 1 });
    out
}
```

Add `pub alerts: Vec<AlertDto>,` to `ArenaDto`; in `build_arena_dto` add `let alerts = alerts_of(snap);` and `alerts,` to the literal. Ensure the fixture logs a `nudge` for a stale agent (it already logs `loop_break`); if the presence/nudge assertions need it, add `event(105, "nudge", Some("worker-2"), 3_000)` to the fixture events and set `worker-2` last_seen to a stale delta.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p drover-gui alerts_derive`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs
git commit -m "feat(gui): derive danger-first system alerts (down/bottleneck/lease/loop/idle)"
```

---

### Task 3: Per-agent inspector enrichment (task + comms)

**Files:**
- Modify: `gui/src-tauri/src/dto.rs` (add `AgentTaskDto`, `CommDto`; add `task`+`comms` to `AgentCardDto`; fill in `build_arena_dto`)
- Test: `gui/src-tauri/src/dto.rs`

**Interfaces:**
- Consumes: `Snapshot` (`tasks`, `messages`), `drover::util::fmt_ago`.
- Produces: `pub struct AgentTaskDto { id, title, status, lease_pct }`, `pub struct CommDto { dir, peer, text, ago }`. `AgentCardDto` gains `pub task: Option<AgentTaskDto>` and `pub comms: Vec<CommDto>`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn card_task_and_comms_enrich_from_snapshot() {
    let ws = seed_workspace();
    let dto = build_arena_dto(&fixture_snapshot(), ws.path());
    let by: std::collections::HashMap<_, _> = dto.roster.iter().map(|c| (c.id.as_str(), c)).collect();
    // worker-1 has an active claimed task (from fixture t-c00001)
    let t = by["worker-1"].task.as_ref().expect("worker-1 has an active task");
    assert_eq!(t.id, "t-c00001");
    assert_eq!(t.status, "claimed");
    // worker-1 sent 2 messages to reviewer-1 → outbound comms present, honest peer
    let out = by["worker-1"].comms.iter().find(|c| c.dir == "out").expect("outbound comm");
    assert_eq!(out.peer, "reviewer-1");
    // an idle agent has no active task
    assert!(by["worker-2"].task.is_none() || by["worker-2"].task.as_ref().unwrap().status != "claimed");
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p drover-gui card_task_and_comms`
Expected: FAIL — `no field task/comms on AgentCardDto`.

- [ ] **Step 3: Write minimal implementation**

```rust
#[derive(Debug, Clone, Serialize)]
pub struct AgentTaskDto {
    pub id: String,
    pub title: String,
    pub status: String,
    pub lease_pct: Option<f64>, // 0.0..1.0 remaining, if leased
}

#[derive(Debug, Clone, Serialize)]
pub struct CommDto {
    pub dir: String, // "out" | "in"
    pub peer: String,
    pub text: String,
    pub ago: String,
}

const TASK_LEASE_MS: i64 = 15 * 60_000; // mirror the supervisor lease window

fn agent_task(snap: &Snapshot, id: &str) -> Option<AgentTaskDto> {
    // the most-recently-updated non-terminal task assigned to this agent
    snap.tasks
        .iter()
        .filter(|t| t.assigned_to.as_deref() == Some(id) && matches!(t.status.as_str(), "claimed" | "review"))
        .max_by_key(|t| t.updated_at)
        .map(|t| AgentTaskDto {
            id: t.id.clone(),
            title: t.title.clone(),
            status: t.status.clone(),
            lease_pct: t.lease_expires_at.map(|exp| {
                (((exp - snap.now) as f64) / (TASK_LEASE_MS as f64)).clamp(0.0, 1.0)
            }),
        })
}

fn agent_comms(snap: &Snapshot, id: &str) -> Vec<CommDto> {
    let mut v: Vec<CommDto> = snap
        .messages
        .iter()
        .filter(|m| m.from_agent == id || m.to_agent == id)
        .map(|m| {
            let out = m.from_agent == id;
            CommDto {
                dir: if out { "out" } else { "in" }.into(),
                peer: if out { m.to_agent.clone() } else { m.from_agent.clone() },
                text: m.content.clone(),
                ago: fmt_ago(m.created_at, snap.now),
            }
        })
        .collect();
    // most-recent first, capped
    v.reverse();
    v.truncate(4);
    v
}
```

In `build_arena_dto`, inside the roster `.map(|a| { ... })`, add to the `AgentCardDto` literal:
```rust
task: agent_task(snap, &a.id),
comms: agent_comms(snap, &a.id),
```
and add `pub task: Option<AgentTaskDto>,` and `pub comms: Vec<CommDto>,` to `struct AgentCardDto`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p drover-gui card_task_and_comms`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs
git commit -m "feat(gui): enrich agent cards with active task + recent comms for the inspector"
```

---

### Task 4: Regenerate the golden fixture + mirror the TS types

**Files:**
- Modify: `gui/ui/src/fixtures/arena.json` (regenerated by the ignored Rust test)
- Modify: `gui/ui/src/types.ts` (add `Edge`, `Graph`, `Alert`, `AgentTask`, `Comm`; enrich `AgentCard`; extend `Arena`)
- Test: existing `dto::golden_fixture_is_current` now also covers the new fields.

**Interfaces:**
- Produces: TS `Arena` with `graph: Graph`, `alerts: Alert[]`; `AgentCard` with `task: AgentTask | null`, `comms: Comm[]`.

- [ ] **Step 1: Regenerate the fixture, confirm the current test then fails-then-passes**

Run: `cargo test -p drover-gui golden_fixture_is_current`
Expected: FAIL — "arena.json out of date" (the DTO grew in Tasks 1–3).

Regenerate: `cargo test -p drover-gui regenerate_golden_fixture -- --ignored`
Then: `cargo test -p drover-gui golden_fixture_is_current`
Expected: PASS.

- [ ] **Step 2: Write the TS mirrors (types.ts)**

```typescript
/** Mirrors `EdgeDto`. */
export interface Edge {
  from: string;
  to: string;
  kind: "msg" | "assign";
  count: number;
  last_kind: string;
  color: string;
}
/** Mirrors `GraphDto`. */
export interface Graph { edges: Edge[]; }
/** Mirrors `AlertDto`. */
export interface Alert {
  severity: "danger" | "warn";
  agent: string;
  kind: string;
  head: string;
  body: string;
}
/** Mirrors `AgentTaskDto`. */
export interface AgentTask { id: string; title: string; status: string; lease_pct: number | null; }
/** Mirrors `CommDto`. */
export interface Comm { dir: "out" | "in"; peer: string; text: string; ago: string; }
```

Add to `interface AgentCard`: `task: AgentTask | null;` and `comms: Comm[];`
Add to `interface Arena`: `graph: Graph;` and `alerts: Alert[];`

- [ ] **Step 3: Verify the frontend still type-checks + the fixture parses**

Run: `cd gui/ui && npx tsc --noEmit && npx vitest run store.test.ts`
Expected: PASS (types compile; store still loads the fixture).

- [ ] **Step 4: Commit**

```bash
git add gui/ui/src/fixtures/arena.json gui/ui/src/types.ts
git commit -m "feat(gui): regenerate golden fixture + mirror graph/alerts/inspector TS types"
```

---

### Task 5: Route the HUD view (store + App + TopNav)

**Files:**
- Modify: `gui/ui/src/store.ts` (`View` union + comment)
- Modify: `gui/ui/src/App.tsx` (key `3`, third `<section>`, mount `Hud`)
- Modify: `gui/ui/src/components/TopNav.tsx` (HUD tab)
- Create: `gui/ui/src/views/Hud.tsx` (scaffold)
- Test: `gui/ui/src/components/shell.test.tsx` (or a new `hud.test.tsx`)

**Interfaces:**
- Consumes: `useGui` store (`view`, `setView`, `arena`, `selected`, `selectHero`).
- Produces: `<Hud/>` default export; store `View = "arena" | "armory" | "hud"`.

- [ ] **Step 1: Write the failing test**

```tsx
// gui/ui/src/components/hud.test.tsx
import { render, screen, fireEvent } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test } from "vitest";

beforeEach(() => {
  useGui.getState().reset();
  useGui.getState().applyInitial({ workspace: "/ws", arena: arena as unknown as Arena, feed: [], selected: null });
});

test("key 3 routes to the HUD; 1/2/3 switch views", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(useGui.getState().view).toBe("hud");
  fireEvent.keyDown(window, { key: "1" });
  expect(useGui.getState().view).toBe("arena");
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — key `3` does not set view; `Hud` missing.

- [ ] **Step 3: Write minimal implementation**

`store.ts`: `export type View = "arena" | "armory" | "hud";`

`App.tsx` keyboard switch — add a `"3"` case beside `"1"`/`"2"`:
```tsx
case "3":
  st.setView("hud");
  break;
```
Add a third routed section in the `.main` block (mirror the arena/armory sections):
```tsx
<section className={view === "hud" ? "view on" : "view"} id="hud"
  role="tabpanel" aria-labelledby="tab-hud" hidden={view !== "hud"}>
  <Hud />
</section>
```
and `import Hud from "./views/Hud";`.

`TopNav.tsx`: add a third tab button (`id="tab-hud"`, label "HUD", key hint `3`) calling `setView("hud")`, mirroring the existing arena/armory tabs.

`views/Hud.tsx` (scaffold — filled in Tasks 6–10):
```tsx
import { useGui } from "../store";
export default function Hud() {
  const arena = useGui((s) => s.arena);
  if (!arena) return null;
  return <div className="hud" data-testid="hud-root" />;
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/store.ts gui/ui/src/App.tsx gui/ui/src/components/TopNav.tsx gui/ui/src/views/Hud.tsx gui/ui/src/components/hud.test.tsx
git commit -m "feat(gui): route a third HUD view (tab 3 / key 3)"
```

---

### Task 6: Card grid — squad bands of portrait persona cards

**Files:**
- Create: `gui/ui/src/components/AgentGridCard.tsx`, `gui/ui/src/components/CardGrid.tsx`
- Modify: `gui/ui/src/views/Hud.tsx` (mount `CardGrid`), `gui/ui/src/theme.css` (HUD card classes)
- Test: `gui/ui/src/components/hud.test.tsx`

**Interfaces:**
- Consumes: `Arena.roster: AgentCard[]`, `personaImage(class)` from `api.ts`, `useGui` (`selected`, `selectHero`, `setSelectedHero`).
- Produces: `<CardGrid/>` grouping roster by `group` into COMMAND/OPERATIVES/RECON bands; `<AgentGridCard card=... selected=... onSelect=.../>`.

> **Styling is the committed source of truth** — port the `.card`, `.band`, `.art`, `.scrim`, `.rim`, `.emblem`, `.statepill`, `.abadge`, `.tier`, `.lvtag` rules and the squad-band layout **verbatim from `gui/design/hud-flow.html`** into `theme.css` (namespaced under `.hud`). Keep D12's exact values: card height 184px (COMMAND 196px), band `gap:76px`, stage inter-band `gap:42px`, DOWN → `filter:grayscale(1) brightness(.4)`, alert badge on `.card.flagged`.

- [ ] **Step 1: Write the failing test**

```tsx
test("HUD renders squad bands with one card per roster agent", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // one card per fixture agent (7)
  expect(screen.getAllByTestId("agent-card")).toHaveLength(7);
  // squad bands present
  expect(screen.getByText("COMMAND")).toBeInTheDocument();
  expect(screen.getByText("OPERATIVES")).toBeInTheDocument();
  expect(screen.getByText("RECON")).toBeInTheDocument();
  // the down agent's card is flagged desaturated
  const down = screen.getByTestId("agent-card-researcher-1");
  expect(down.className).toMatch(/\bdown\b/);
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — no `agent-card` testids; bands missing.

- [ ] **Step 3: Write minimal implementation**

`AgentGridCard.tsx` — port the card markup from the mockup's `NODES.forEach` card template (the `.card` innerHTML), reading from an `AgentCard`. Use `personaImage(card.class)` for the `.art` background (cached in the store `personas` map; fall back to a neutral fill until loaded). Data-testids: `agent-card`, `agent-card-${card.id}`. Class list: `card` + `cmd`(if group COMMAND) + `down`(if state DOWN) + `flagged`(if the store's alerts include this agent) + `sel`(if selected). Fields: emblem, state pill, `task?.title ?? "idle"/"offline"`, name, `group` + tier (from the matching `Arena.loadouts` entry's `model_tier`), level + `xp_pct` bar.

`CardGrid.tsx`:
```tsx
import { useGui } from "../store";
import AgentGridCard from "./AgentGridCard";
import { setSelectedHero } from "../api";
const BANDS: [string, string[]][] = [
  ["COMMAND", ["orchestrator"]],
  ["OPERATIVES", ["worker", "coder"]],
  ["RECON", ["reviewer", "researcher", "security"]],
];
export default function CardGrid() {
  const roster = useGui((s) => s.arena?.roster ?? []);
  const selected = useGui((s) => s.selected);
  const select = (id: string) => { useGui.getState().selectHero(id); setSelectedHero(id); };
  return (
    <div className="stage">
      {BANDS.map(([squad, classes]) => {
        const cards = roster.filter((c) => classes.includes(c.class));
        if (cards.length === 0) return null;
        return (
          <div className="band" key={squad}>
            <span className="bandtag">{squad}</span>
            {cards.map((c) => (
              <AgentGridCard key={c.id} card={c} selected={selected === c.id} onSelect={() => select(c.id)} />
            ))}
          </div>
        );
      })}
    </div>
  );
}
```
Mount `<CardGrid/>` in `Hud.tsx`. Add the ported `.hud .stage/.band/.card/...` CSS to `theme.css`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/AgentGridCard.tsx gui/ui/src/components/CardGrid.tsx gui/ui/src/views/Hud.tsx gui/ui/src/theme.css gui/ui/src/components/hud.test.tsx
git commit -m "feat(gui): HUD squad-band grid of portrait persona cards"
```

---

### Task 7: Flow tracks — runtime-measured SVG overlay + ambient particles

**Files:**
- Create: `gui/ui/src/components/FlowTracks.tsx`, `gui/ui/src/lib/tracks.ts`
- Modify: `gui/ui/src/views/Hud.tsx` (overlay `FlowTracks` under the grid)
- Test: `gui/ui/src/lib/tracks.test.ts`

**Interfaces:**
- Consumes: `Arena.graph.edges: Edge[]`, card DOM rects (measured via refs/ids), a stage ref.
- Produces: `pub` `routePath(a: Rect, b: Rect, route: "down"|"up"|"leftReturn", stage: Rect): string` in `lib/tracks.ts`; `<FlowTracks/>` rendering `<path>` per edge + `<animateMotion>` particles.

> Port the SVG track/particle logic **verbatim in structure from `gui/design/hud-flow.html`** (`buildTracks`, `anchor`, `spawnParticle`, the glow `<filter>`): measure each card's rect relative to the stage, build a cubic path per edge, attach 4 ambient `animateMotion` dots on message edges colored by `edge.color`, faint dashed for `assign`. Rebuild on resize (debounced) and when `graph.edges` changes. Route selection: same-band-below → `"down"`, below→above → `"up"`, reviewer/RECON→COMMAND → `"leftReturn"` (elbow around a left channel).

- [ ] **Step 1: Write the failing test (pure routing math)**

```ts
// gui/ui/src/lib/tracks.test.ts
import { routePath } from "./tracks";
import { expect, test } from "vitest";
const R = (x: number, y: number, w = 100, h = 180) => ({ left: x, top: y, right: x + w, bottom: y + h, width: w, height: h } as DOMRect);
const stage = R(0, 0, 900, 700);

test("down route starts at source bottom-center and ends at target top-center", () => {
  const d = routePath(R(100, 50), R(120, 400), "down", stage);
  expect(d.startsWith("M 150 230")).toBe(true); // src bottom-center (100+50, 50+180)
  expect(d.trim().endsWith("170 400")).toBe(true); // tgt top-center (120+50, 400)
});
test("leftReturn elbows around a left channel", () => {
  const d = routePath(R(300, 500), R(400, 50), "leftReturn", stage);
  expect(d).toMatch(/^M 300 590 C /); // starts at source left-center
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run lib/tracks.test.ts`
Expected: FAIL — `routePath` not found.

- [ ] **Step 3: Write minimal implementation**

`lib/tracks.ts`:
```ts
type Rect = { left: number; top: number; right: number; bottom: number; width: number; height: number };
export type Route = "down" | "up" | "leftReturn";
const rel = (r: Rect, s: Rect) => ({ l: r.left - s.left, t: r.top - s.top, r: r.right - s.left, b: r.bottom - s.top,
  cx: r.left - s.left + r.width / 2, cy: r.top - s.top + r.height / 2 });
export function routePath(a: Rect, b: Rect, route: Route, stage: Rect): string {
  const s = rel(a, stage), t = rel(b, stage);
  if (route === "down") { const my = (s.b + t.t) / 2; return `M ${s.cx} ${s.b} C ${s.cx} ${my} ${t.cx} ${my} ${t.cx} ${t.t}`; }
  if (route === "up") { const my = (s.t + t.b) / 2; return `M ${s.cx} ${s.t} C ${s.cx} ${my} ${t.cx} ${my} ${t.cx} ${t.b}`; }
  const lx = Math.min(s.l, t.l) - 26; return `M ${s.l} ${s.cy} C ${lx} ${s.cy} ${lx} ${t.cy} ${t.l} ${t.cy}`;
}
```
`FlowTracks.tsx` — port the mockup's `buildTracks`/`spawnParticle`/glow-filter into a React component that takes card refs (or queries `[data-agent-card-id]`), measures rects, builds one `<path id="trk-i">` per edge via `routePath`, and appends `<circle><animateMotion mpath href="#trk-i"/></circle>` ambient particles (4 per message edge). Choose `route` from the band index of `from`/`to` (COMMAND=0, OPERATIVES=1, RECON=2): `from<to`→`down`, `from>to`→`up`, RECON→COMMAND→`leftReturn`. Rebuild via a `ResizeObserver` on the stage (debounced 150ms) and when `edges` identity changes.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run lib/tracks.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/lib/tracks.ts gui/ui/src/lib/tracks.test.ts gui/ui/src/components/FlowTracks.tsx gui/ui/src/views/Hud.tsx
git commit -m "feat(gui): flow tracks — runtime-measured SVG overlay with particles"
```

---

### Task 8: Event bursts + target-card flash

**Files:**
- Modify: `gui/ui/src/components/FlowTracks.tsx` (subscribe to feed tail → burst), `gui/ui/src/components/AgentGridCard.tsx` (flash state)
- Test: `gui/ui/src/components/hud.test.tsx`

**Interfaces:**
- Consumes: `useGui` `feed` (last item id), `Arena.graph.edges`.
- Produces: on a new feed item whose `agent`+`kind` matches an edge, spawn a one-shot bright particle on that edge and toggle a `.hit` class on the target card.

- [ ] **Step 1: Write the failing test**

```tsx
test("a new event flashes the matching target card", async () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // worker-1 -> reviewer-1 send: append an event and assert reviewer-1 flashes
  useGui.getState().appendEvents([{ id: 999, ts: Date.now(), ago: "now", kind: "send",
    verb: "COMMS", color_class: "v-dim", agent: "worker-1", detail: "→ reviewer-1" }]);
  const target = await screen.findByTestId("agent-card-reviewer-1");
  expect(target.className).toMatch(/\bhit\b/);
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — no flash on append.

- [ ] **Step 3: Write minimal implementation**

In `FlowTracks.tsx`, subscribe to the store's `feed` (e.g. `useGui((s) => s.feed[s.feed.length - 1]?.id)`); on change, look up the last feed item, find an edge whose `from===item.agent` (msg) or whose `to===item.agent`, spawn a one-shot particle (`repeatCount=1, dur~1.15s`, remove on end) and set a short-lived flash on the target card. Flash: keep a small `useState<string|null>` "flashing agent id" in `Hud.tsx` (or a zustand ephemeral field) that `AgentGridCard` reads to add `.hit` for ~900ms via a timeout. Map event kind → particle color (green for `task_done`, red for `task_fail`, else source color) — reuse the mockup's mapping.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/FlowTracks.tsx gui/ui/src/components/AgentGridCard.tsx gui/ui/src/views/Hud.tsx gui/ui/src/components/hud.test.tsx
git commit -m "feat(gui): event bursts + target-card flash on live events"
```

---

### Task 9: Right rail — herd overview (alerts + pulse + chronicle)

**Files:**
- Create: `gui/ui/src/components/HudPanel.tsx`, `gui/ui/src/components/SystemAlerts.tsx`, `gui/ui/src/components/HerdPulse.tsx`
- Modify: `gui/ui/src/views/Hud.tsx` (mount `HudPanel`), `gui/ui/src/theme.css` (panel classes)
- Test: `gui/ui/src/components/hud.test.tsx`

**Interfaces:**
- Consumes: `Arena.alerts`, `Arena.objective` (tempo/reaction/counts), `Arena.roster` (agents-live), `feed` (chronicle). Reuse existing `OpsTempo`/`Chronicle` where possible.
- Produces: `<HudPanel/>` defaulting to overview; `<SystemAlerts onSelect=.../>`; `<HerdPulse/>`.

- [ ] **Step 1: Write the failing test**

```tsx
test("overview shows alerts, pulse and chronicle; alert click selects agent", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(screen.getByText(/SYSTEM ALERTS/i)).toBeInTheDocument();
  expect(screen.getByText(/HERD PULSE/i)).toBeInTheDocument();
  // clicking the DOWN alert selects researcher-1
  fireEvent.click(screen.getByText(/researcher-1 DOWN/i));
  expect(useGui.getState().selected).toBe("researcher-1");
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — panel not rendered.

- [ ] **Step 3: Write minimal implementation**

`SystemAlerts.tsx` — render `arena.alerts` as `.arow` rows (severity dot, head, body) per the mockup; `onSelect(agent)` on click. `HerdPulse.tsx` — throughput (from `objective.tempo`/`tempo_peak`), avg delivery (`objective.reaction_ms`), tasks (`objective.done/total`), agents-live (roster where state != DOWN). `HudPanel.tsx` — when `selected` is null show overview (`SystemAlerts` + `HerdPulse` + reuse `<Chronicle/>`); otherwise (Task 10) the inspector. Clicking an alert calls `selectHero(agent)` + `setSelectedHero`. Port `.psec/.alerts/.arow/.pulse/.pcell` CSS from the mockup into `theme.css`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/HudPanel.tsx gui/ui/src/components/SystemAlerts.tsx gui/ui/src/components/HerdPulse.tsx gui/ui/src/views/Hud.tsx gui/ui/src/theme.css gui/ui/src/components/hud.test.tsx
git commit -m "feat(gui): HUD overview rail — system alerts + herd pulse + chronicle"
```

---

### Task 10: Agent inspector + selection emphasis + esc

**Files:**
- Create: `gui/ui/src/components/AgentInspector.tsx`
- Modify: `gui/ui/src/components/HudPanel.tsx` (switch to inspector when selected), `gui/ui/src/views/Hud.tsx` (esc → clear; dim non-adjacent cards), `gui/ui/src/components/FlowTracks.tsx` (emphasize incident tracks), `gui/ui/src/theme.css`
- Test: `gui/ui/src/components/hud.test.tsx`

**Interfaces:**
- Consumes: selected `AgentCard` (+ its `task`, `comms`), the matching `LoadoutDto` (tier/gear/summons/doctrine), `feed` filtered by agent (recent activity), `graph.edges` (adjacency).
- Produces: `<AgentInspector card=... loadout=... activity=.../>`; `Esc` clears selection back to overview; incident edges emphasized, non-adjacent cards dimmed (`.hassel`).

- [ ] **Step 1: Write the failing test**

```tsx
test("selecting a card shows the inspector; esc returns to overview", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  fireEvent.click(screen.getByTestId("agent-card-orchestrator"));
  // inspector fields
  expect(screen.getByText(/CURRENT TASK/i)).toBeInTheDocument();
  expect(screen.getByText(/Integrating reviewer-1's verdict/i)).toBeInTheDocument();
  expect(screen.getByText(/APEX/)).toBeInTheDocument();
  // esc → overview
  fireEvent.keyDown(window, { key: "Escape" });
  expect(useGui.getState().selected == null || screen.queryByText(/CURRENT TASK/i) === null).toBe(true);
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — inspector not rendered.

- [ ] **Step 3: Write minimal implementation**

`AgentInspector.tsx` — port the mockup's `renderInspector`: header (avatar via `personaImage`, name, class·squad, state pill, close), CURRENT TASK (`card.task` title/id/status + lease bar from `lease_pct`), LOADOUT (tier badge, runtime·model, gear/summons chips, doctrine, branch — from the matching `arena.loadouts` entry + `card.branch`), RECENT COMMS (`card.comms`), STATS (level·xp, missions, pass — pass rate = derive from loadout or show missions), RECENT ACTIVITY (client-filter `feed` where `agent === card.id`, cap ~5). `HudPanel` shows this when `selected != null`. In `Hud.tsx`: `Escape` (when not typing) clears selection; add `.hassel` to the stage and mark adjacent cards (`graph.edges` incident to `selected`) so non-adjacent dim (port the `.stage.hassel .card:not(.sel):not(.adj)` rule). In `FlowTracks`, raise opacity/width on edges incident to `selected`, mute others (port `applyHighlight`). Add a `useGui` `clearSelection` action (set `selected` to null) or reuse selection with a null path; `set_selected_hero` may skip null.

- [ ] **Step 4: Run test to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components/AgentInspector.tsx gui/ui/src/components/HudPanel.tsx gui/ui/src/views/Hud.tsx gui/ui/src/components/FlowTracks.tsx gui/ui/src/theme.css gui/ui/src/components/hud.test.tsx
git commit -m "feat(gui): agent inspector + selection emphasis + esc-to-overview"
```

---

### Task 11: Reduced-motion + empty-state; then the full-lifecycle gate + v0.6.0

**Files:**
- Modify: `gui/ui/src/components/FlowTracks.tsx` (reduced-motion), `gui/ui/src/components/CardGrid.tsx` (0-agent empty state)
- Modify: `gui/src-tauri/Cargo.toml`, `gui/ui/package.json` (→ 0.6.0), the gate script, `README`/`CHANGELOG`
- Test: `gui/ui/src/components/hud.test.tsx` + the joined gate

**Interfaces:** none new.

- [ ] **Step 1: Write the failing tests**

```tsx
test("reduced motion emits no ambient animateMotion; 0 agents shows empty state", () => {
  window.matchMedia = ((q: string) => ({ matches: /reduce/.test(q), media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(document.querySelectorAll("#tracks animateMotion").length).toBe(0);
  // empty herd
  useGui.getState().applySnapshot({ ...(useGui.getState().arena as Arena), roster: [], graph: { edges: [] } });
  expect(screen.getByTestId("hud-empty")).toBeInTheDocument();
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: FAIL — particles present under reduced motion; no empty-state node.

- [ ] **Step 3: Implement**

`FlowTracks`: guard ambient/burst particle creation behind `!matchMedia("(prefers-reduced-motion: reduce)").matches` (tracks still draw; just no motion). `CardGrid`: when `roster.length === 0`, render `<div data-testid="hud-empty" className="hud-empty">No agents in this workspace</div>`.

- [ ] **Step 4: Run to verify it passes**

Run: `cd gui/ui && npx vitest run components/hud.test.tsx`
Expected: PASS.

- [ ] **Step 5: Bump version + docs**

Set `gui/src-tauri/Cargo.toml` and `gui/ui/package.json` version to `0.6.0`. Add a `## [0.6.0]` CHANGELOG entry (HUD view: card grid, flow tracks, alerts, inspector). Update the GUI README with a HUD section + a screenshot reference to `gui/design/hud-flow.html`.

- [ ] **Step 6: Run the full joined gate**

Run (from `gui/`):
```bash
cargo test -p drover-gui \
  && cargo clippy -p drover-gui --all-targets -- -D warnings \
  && cargo fmt --check \
  && (cd ui && npx vitest run && npx tsc --noEmit && npx vite build) \
  && cargo build -p drover --no-default-features --features cli,tui   # lean build still links
```
Expected: all green.

- [ ] **Step 7: Live in-browser smoke (spec T-14)**

Launch the app against a workspace with a live/seeded herd (or the golden fixture via the dev server), open tab 3, and confirm by eye: squad grid paints with real persona art; message particles stream between cards; the alerts list is populated and danger-first; clicking a card opens the inspector with real task/loadout/comms; `Esc` returns to overview; reduced-motion freezes particles. (jsdom cannot see layout/motion — this smoke is required, as in P3a.)

- [ ] **Step 8: Commit**

```bash
git add -A
git commit -m "feat(gui): reduced-motion + empty-state; gate green; bump v0.6.0"
```

---

## Self-Review

**1. Spec coverage (each requirement → task):**
- HUD-F01 → T5. HUD-F02/F03 → T6 (+ card enrichment T3). HUD-F04 → T1. HUD-F05 → T7. HUD-F06 → T8.
  HUD-F07 → T9. HUD-F08 → T2 (+ click T9). HUD-F09 → T10 (+ T3 data). HUD-F10 → T10.
- HUD-N01/N02/N04 → held throughout; verified by the gate (T11 step 6) — no new command/watcher; DB read-only.
- HUD-N03 → SVG particles + IPC data-URLs (T7/T6). HUD-N05 → T1/T2/T3/T4 (fixture pins). HUD-N06/N07 → T11.
- Decisions: D1→T5, D2→T6, D3/D6/D7→T7, D4→T9/T10, D5→T1, D8→T1-3, D9→(no new pipeline; gate),
  D10→T6 (reuse `persona_image`), D11→T1-4, D12→T6/T7 (mockup-verbatim CSS), D13→T11.
- **Gaps:** none. Every §4 requirement and §3 decision maps to a task.

**2. Placeholder scan:** No "TBD/TODO/handle edge cases". Where a task says "port verbatim from `gui/design/hud-flow.html`", that file is committed as the source of truth (DRY) — the CSS/markup values are D12-locked, not placeholders; the logic-bearing code (DTO derivation, `routePath`, routing, particle wiring) is written out in full.

**3. Type consistency:** `EdgeDto{from,to,kind,count,last_kind,color}` ↔ TS `Edge` (T1/T4). `AlertDto{severity,agent,kind,head,body}` ↔ `Alert` (T2/T4). `AgentTaskDto{id,title,status,lease_pct}` ↔ `AgentTask`; `CommDto{dir,peer,text,ago}` ↔ `Comm` (T3/T4). `AgentCard.task/comms`, `Arena.graph/alerts` added in the same task that mirrors them. `routePath`/`Route` used identically in T7 test + `FlowTracks`. `selectHero`/`setSelectedHero`/`setView`/`applyInitial` reused from the shipped store (no renames).

**Deviation from research:** the P3 context map + fireworks research assumed React Flow + PixiJS for a free-form node graph. The approved design is a *fixed squad-card grid*, so v1 uses a custom CSS grid + SVG track/particle overlay (spec D6/D7). React Flow/Pixi remain a documented future option if zoomable free-form topology or particle saturation ever demands them.
