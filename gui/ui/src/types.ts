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
}

/** Mirrors `TaskNodeDto`. */
export interface TaskNode {
  id: string;
  title: string;
  assignee: string | null;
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
  roster: AgentCard[];
  loadouts: LoadoutDto[];
  board: TaskLane[];
  engines: EngineRoster;
  roster_max_level: number;
  roster_max_missions: number;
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
