// TS mirrors of the Rust ArenaDto contract (gui/src-tauri/src/dto.rs +
// src/loadout.rs::LoadoutDto). Field names and types match the serialized
// JSON field-for-field so the golden fixture (fixtures/arena.json) and every
// live `snapshot`/`events` IPC payload deserialize straight into these shapes.
// The webview is a dumb renderer — nothing is derived here.

/** Mirrors `drover::store::TaskCounts`. */
export interface TaskCounts {
  total: number;
  queued: number;
  claimed: number;
  review: number;
  done: number;
  cancelled: number;
}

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
/** Mirrors `GateDto` — an un-cleared dispatch gate (required|held). */
export interface Gate {
  task_id: string;
  title: string;
  state: string;
}
/** Mirrors `QuestionDto` — a pending operator question (P4d). `id` is the
 * MESSAGE id the reply is keyed on. */
export interface Question {
  id: number;
  from_agent: string;
  text: string;
  ago: string;
  item_id: string | null;
  default_answer: string | null;
}
/** Mirrors `AgentTaskDto`. */
export interface AgentTask { id: string; title: string; status: string; lease_pct: number | null; }
/** Mirrors `CommDto`. */
export interface Comm { dir: "out" | "in"; peer: string; text: string; ago: string; }

/** Mirrors `AgentCardDto`. */
export interface AgentCard {
  id: string;
  name: string;
  class: string;
  emblem: string;
  color: string;
  group: string;
  state: string;
  seen_ts: number;
  seen_ago: string;
  unread: number;
  missions: number;
  mission_unit: string;
  level: number;
  xp_pct: number;
  branch: string | null;
  velocity_per_day: number;
  contribution_pct: number;
  tenure_ms: number;
  task: AgentTask | null;
  comms: Comm[];
}

/** Mirrors `FeedItemDto`. */
export interface FeedItem {
  id: number;
  ts: number;
  ago: string;
  kind: string;
  verb: string;
  color_class: string;
  agent: string | null;
  detail: string | null;
  task_id: string | null;
}

/** Mirrors `TaskNodeDto`. */
export interface TaskNode {
  id: string;
  title: string;
  assignee: string | null;
  target_role: string | null;
  status: string;
  ready: boolean;
  blocked_by: string[];
  gate_held: boolean;
  awaiting_answer: boolean;
  stranded: boolean;
}

/** Mirrors `DepEdgeDto` — a task-dependency edge (P4e). `from` = prerequisite
 * (arrow tail), `to` = dependent (arrow head); `satisfied` = prereq is done. */
export interface DepEdge {
  from: string;
  to: string;
  satisfied: boolean;
}

/** Mirrors `TaskLaneDto`. */
export interface TaskLane {
  key: string;
  label: string;
  color: string;
  tasks: TaskNode[];
}

/** Mirrors `ObjectiveDto`. */
export interface ObjectiveDto {
  text: string | null;
  mode: string;
  live: boolean;
  clock_ms: number;
  done: number;
  total: number;
  counts: TaskCounts;
  tempo: number[];
  tempo_peak: number;
  reaction_ms: number | null;
}

/** Mirrors `EngineRosterDto`. */
export interface EngineRoster {
  known: string[];
  installed: string[];
}

/** Mirrors `LoadoutDto` (src/loadout.rs). */
export interface LoadoutDto {
  class: string;
  emblem: string;
  runtime: string | null;
  model: string | null;
  model_tier: string;
  tier_pips: number;
  tier_sub: string;
  doctrine: string | null;
  perks: string[];
  gear: string[];
  subagents: string[];
  missions: number;
  level: number;
  xp_pct: number;
}

/** Mirrors `ArenaDto` — the full derived arena contract. */
export interface Arena {
  workspace: string;
  now: number;
  idle: boolean;
  activity_ago: string | null;
  objective: ObjectiveDto;
  /** The crew the operator composed — the supervisor is NOT in here. */
  roster: AgentCard[];
  /** The supervisor, projected as arena chrome rather than a crew bay (E2E-01-6). */
  overseer: AgentCard | null;
  loadouts: LoadoutDto[];
  board: TaskLane[];
  engines: EngineRoster;
  roster_max_level: number;
  roster_max_missions: number;
  graph: Graph;
  alerts: Alert[];
  gates: Gate[];
  questions: Question[];
  dep_edges: DepEdge[];
  dispatch_mode: string;
  dispatch_mode_source: string;
}

/** The `open_workspace` command's `InitialPayload` (gui/src-tauri/src/main.rs). */
export interface InitialPayload {
  workspace: string;
  arena: Arena;
  feed: FeedItem[];
  /** GUI-local persisted hero selection (spec GUI-N03), re-anchored to the roster. */
  selected: string | null;
}

/** The `list_recents` command's `RecentsDto`. */
export interface RecentsDto {
  recents: string[];
  last_valid: string | null;
}

/** Command-deck local view mode (spec DECK-F01). */
export type DeckMode = "command" | "compose";

/** One issued order recorded in the session Order Ledger (spec DECK-F09). */
export interface Order { ts: number; label: string; command: string; ok: boolean; }

/** Mirrors the Rust `ActionOutcome` returned by `herd_action`. */
export interface ActionOutcome { ok: boolean; code: number; stdout: string; stderr: string; }

/** One composed bay → Rust `AgentSpec` (compose/DEPLOY, Tasks 11/12). */
export interface AgentSpecJs { id: string; role: string; runtime: string | null; }

/** Loadout editor payload → Rust `LoadoutSpec` (Task 13). */
export interface LoadoutSpecJs {
  class: string; runtime: string | null; model: string | null; doctrine: string | null;
  perks: string[]; gear: string[]; subagents: string[];
}

/** Mirrors the Rust `OptionSources` from `loadout_options` (Task 5; consumed by Tasks 10/11/13).
 *  `caps` is the per-runtime cli_caps map — the ONE source the compose slot + loadout
 *  editor gate on (N09), never a re-encoded table. */
export interface OptionSources {
  roles: string[]; runtimes: string[]; models: string[]; mcp: string[]; subagents: string[];
  caps: Record<string, { model: boolean; mcp: boolean; subagents: boolean }>;
}

/** A single COMPOSE-mode draft bay. `runtime: null` = inherit the team default
 *  (claude); a non-null string is a per-pane runtime override (TeamAgent.runtime). */
export interface SlotDraft {
  role: string;
  runtime: string | null;
}

/** Everything the operator has composed but not yet DEPLOYed (SP-01).
 *
 *  This is unsent work — the only state in the GUI that a person typed and the
 *  backend has never seen — so it is the one thing the client must not lose to
 *  its own navigation. It is held in the store rather than in the Compose
 *  component because that component is unmounted by a COMMAND/COMPOSE flip and
 *  by every view change, either of which used to discard a whole squad in
 *  silence. `slots` is always 8 long (the largest grid); only the first
 *  `gridSize` are shown, so shrinking the grid hides bays without erasing them. */
export interface ComposeDraft {
  slots: (SlotDraft | null)[];
  squadName: string;
  objective: string;
  planMode: "plan" | "create";
}

/** Mirrors `AnnounceDto` — one announcer decision (spec VOX-F01/F08).
 *  `id` is a monotonic correlation id (Phase D reconciliation): `announce` is
 *  emitted from the watcher thread and the matching `announce_done` from a
 *  blocking-pool thread with no cross-thread ordering guarantee, so the
 *  webview needs it to tell a stale `announce_done` apart from the
 *  announcement it is currently showing. */
export interface Announce {
  id: number;
  state: "speaking" | "suppressed";
  utterance: string;
  verb: string;
  agent: string;
  severity: string;
  suppressed_reason: string | null;
  ts: number;
}

/** Mirrors the Rust `AnnouncerStatus` from `announcer_status`. */
export interface AnnouncerStatus {
  available: boolean;
  reason: string | null;
  muted: boolean;
}

/** The four rendered strip states (spec VOX-F01). */
export type VoxState = "ready" | "speaking" | "muted" | "offline";
