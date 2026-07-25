// Deck action registry (spec DECK-F03/F04/F05, N03). Each gamified label maps to
// exactly ONE real drover verb key (matching the Rust `ALLOWED` runner keys) plus
// its confirm/text semantics. VERB_WORDS mirrors the backend allow-list's argv
// prefixes so the UI can SURFACE the exact command (data honesty) — the server
// still enforces the allow-list. consequence() builds the data-honest confirm copy.
import type { AgentCard, Arena } from "../types";

export interface ActionDef { key: string; label: string; irreversible: boolean; needsText: boolean; }

export const ACTIONS = {
  RALLY:         { key: "nudge",        label: "RALLY",         irreversible: false, needsText: false },
  RE_ARM:        { key: "rearm",        label: "RE-ARM",        irreversible: false, needsText: false }, // navigation → editor
  REQUEUE:       { key: "task_requeue", label: "REQUEUE",       irreversible: false, needsText: false },
  ABORT:         { key: "task_cancel",  label: "ABORT",         irreversible: true,  needsText: false },
  RECALL:        { key: "leave",        label: "RECALL",        irreversible: true,  needsText: false },
  REDIRECT:      { key: "goal_set",     label: "REDIRECT",      irreversible: false, needsText: true  },
  PROMPT:        { key: "prompt",       label: "PROMPT",        irreversible: false, needsText: true  },
  PLAN:          { key: "plan",         label: "PLAN",          irreversible: false, needsText: true  },
  CREATE:        { key: "create",       label: "CREATE",        irreversible: false, needsText: true  },
  COMPLETE:      { key: "goal_done",    label: "COMPLETE",      irreversible: true,  needsText: true  },
  FRESH_RESTART: { key: "up_fresh",     label: "FRESH RESTART", irreversible: true,  needsText: false },
  RE_ARM_NOW:    { key: "respawn",      label: "RE-ARM NOW",    irreversible: true,  needsText: false },
  GATE_APPROVE:  { key: "gate_approve",  label: "APPROVE",  irreversible: false, needsText: false },
  GATE_HOLD:     { key: "gate_hold",     label: "HOLD",     irreversible: false, needsText: false },
  REPLY:         { key: "reply",         label: "REPLY",    irreversible: false, needsText: false },
  DISPATCH_MODE: { key: "dispatch_mode", label: "DISPATCH", irreversible: false, needsText: false },
} satisfies Record<string, ActionDef>;

/** A short, honest default RALLY message (DECK-F03). */
export const DEFAULT_NUDGE = "check in — status?";

/** Long-running verbs supervised with a pending state (DECK-N04). */
export const LONG = new Set(["up", "up_fresh", "respawn"]);

/** verb key → drover subcommand words (mirrors the Rust ALLOWED argv prefixes). */
export const VERB_WORDS: Record<string, string[]> = {
  goal_set: ["goal", "set"], goal_done: ["goal", "done"], plan: ["plan"], create: ["create"],
  prompt: ["prompt"], nudge: ["nudge"], respawn: ["respawn"], task_requeue: ["task", "requeue"],
  task_cancel: ["task", "cancel"], leave: ["leave"], up: ["up"], up_fresh: ["up", "--fresh"],
  gate_approve: ["gate", "approve"], gate_hold: ["gate", "hold"], reply: ["reply"], dispatch_mode: ["dispatch", "mode"],
  // P4f dep-edit verbs: mirrored for the 1:1 ALLOWED invariant. Fired directly via
  // herdAction() from the ObjectiveBoard, so they intentionally have no ACTIONS entry.
  task_block: ["task", "block"], task_unblock: ["task", "unblock"],
};

/** The exact `drover …` string to surface + log (free text quoted). */
export function commandLabel(action: ActionDef, args: string[]): string {
  const words = VERB_WORDS[action.key] ?? [action.key];
  const rendered = args.map((a) => (/\s/.test(a) ? `"${a}"` : a));
  return ["drover", ...words, ...rendered].join(" ").trimEnd();
}

/** Data-honest consequence copy for an irreversible order (DECK-N03).
 *  Buckets: live = DEPLOYED+HOLDING, down = DOWN, in-flight = queued+claimed+review.
 *  `deployedTeam` is the squad name THIS deck launched (Task 12); FRESH RESTART
 *  names it when known and otherwise says "the running herd" — it NEVER fabricates
 *  a team name from the workspace path (N03, DECK-N03). */
export function consequence(action: ActionDef, arena: Arena, target?: AgentCard, deployedTeam?: string | null): string {
  const r = arena.roster;
  const live = r.filter((a) => a.state === "DEPLOYED" || a.state === "HOLDING").length;
  const down = r.filter((a) => a.state === "DOWN").length;
  const c = arena.objective.counts;
  const inflight = c.queued + c.claimed + c.review;
  switch (action.key) {
    case "task_cancel":
      return target?.task
        ? `Permanently cancels "${target.task.title}" (${target.task.id}).\nUncommitted work in ${target.branch ?? "its worktree"} is discarded.\nThis cannot be undone.`
        : "Cancels the active task permanently. This cannot be undone.";
    case "leave":
      return `Removes ${target?.id ?? "the unit"} from the herd — its pane is killed and its lease released.\nIts worktree is detached; it cannot rejoin without a redeploy.\nThis cannot be undone.`;
    case "goal_done":
      return `Marks the objective done and stops the herd.\n${inflight} tasks are still in flight (${c.queued} queued · ${c.claimed} claimed · ${c.review} review) — they will be abandoned.\nThis cannot be undone.`;
    case "up_fresh":
      return `Closes ${live} live pane${live === 1 ? "" : "s"}; ${down} down already stopped; respawns all ${r.length} units of ${deployedTeam ?? "the running herd"}.\nEvery in-flight mission is lost — this cannot be undone.`;
    case "respawn":
      return target
        ? `Respawns ${target.id} with the current ${target.class} loadout.\nThe running pane is killed; a fresh one arms with the new build.\nIn-flight work on this pane is lost.`
        : "Respawns the class with the current loadout. In-flight work is lost.";
    default:
      return "This action cannot be undone.";
  }
}
