//! Fully-derived ArenaDto (spec D6): every state, color, level, tier, lane, and
//! ago-string is computed HERE from the lib's single honest sources so the
//! webview is a dumb renderer. No local-timezone strings — fixtures stay
//! machine-independent; the frontend renders wall clocks from `ts`/`clock_ms`.
//!
//! `build_arena_dto`, `feed_item`, and the DTO types are the read-only contract
//! the watcher (Task 6) and every Vitest suite (Tasks 8–11) consume. They are
//! not yet wired into `main`, so the bin target sees them as unused — the
//! module-level allow keeps clippy honest until Task 6 emits them over IPC.
#![allow(dead_code)]

use drover::loadout::{self, LoadoutDto};
use drover::roles::canonical_role;
use drover::snapshot::{self, Snapshot, STALE_MS};
use drover::store::{EventRecord, TaskCounts, TaskRecord};
use drover::util::fmt_ago;
use serde::Serialize;
use std::path::Path;

pub const BACKFILL_CAP: i64 = 200;

/// Per-node dependency state, computed once in build_arena_dto and looked up by
/// `lane` for each TaskNodeDto (P4e).
struct NodeMeta {
    ready: bool,
    blocked_by: Vec<String>,
    gate_held: bool,
    awaiting_answer: bool,
    stranded: bool,
}

/// Roster rail squads (spec GUI-F07 role→squad map).
fn squad_of(role: &str) -> &'static str {
    match canonical_role(role) {
        "orchestrator" => "COMMAND",
        "worker" | "coder" => "OPERATIVES",
        _ => "RECON", // researcher, reviewer, future security
    }
}

/// Chronicle kind → (verb, color_class) — GUI-F03, mirrors arena-blend.html LOG.
fn verb_of(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "task_done" => ("MISSION COMPLETE", "v-green"),
        "task_claim" => ("CLAIMED", "v-cyan"),
        "task_fail" => ("FAILED", "v-red"),
        "loop_break" => ("LOOP GUARD", "v-amber"),
        "lease_expired" => ("LEASE EXPIRED", "v-amber"),
        "send" => ("COMMS", "v-dim"),
        "nudge" => ("NUDGE", "v-amber"),
        "agent_join" => ("DEPLOYED", "v-green"),
        "task_review" => ("REVIEW", "v-magenta"),
        "question_asked" => ("QUESTION", "v-amber"),
        "question_answered" => ("ANSWERED", "v-green"),
        _ => snapshot::event_label(kind), // dispatch kinds + heartbeat/PULSE default
    }
}

/// Public accessor for the single chronicle verb map. The announcer speaks the
/// SAME verbs the chronicle renders — one map, never a second (spec VOX-N03).
pub fn verb_of_public(kind: &str) -> (&'static str, &'static str) {
    verb_of(kind)
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentCardDto {
    pub id: String,
    pub name: String,
    pub class: String,
    pub emblem: String,
    pub color: String,
    pub group: String,
    pub state: String,
    pub seen_ts: i64,
    pub seen_ago: String,
    pub unread: i64,
    pub missions: i64,
    pub mission_unit: String,
    pub level: i64,
    pub xp_pct: i64,
    pub branch: Option<String>,
    pub velocity_per_day: f64,
    pub contribution_pct: i64,
    pub tenure_ms: i64,
    pub task: Option<AgentTaskDto>,
    pub comms: Vec<CommDto>,
}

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

/// The canonical role the supervisor registers under (`herd.rs:SUPERVISOR_ID`
/// is the id; this is the class). Mirrored in the frontend as
/// `lib/overseer.ts:OVERSEER_CLASS`, which also carries the client-side
/// sanitiser; `overseer.test.tsx` reads the class off that module rather than
/// restating it. Partitioning here is still the load-bearing half — a
/// per-view filter has to be repeated by every consumer — but it is no longer
/// the only half, because the DTO alone stopped emitting the supervisor into
/// `roster` and it kept appearing on the Arena rail anyway.
const OVERSEER_CLASS: &str = "drover";

const TASK_LEASE_MS: i64 = 15 * 60_000; // mirror the supervisor lease window

fn agent_task(snap: &Snapshot, id: &str) -> Option<AgentTaskDto> {
    // the most-recently-updated non-terminal task assigned to this agent
    snap.tasks
        .iter()
        .filter(|t| {
            t.assigned_to.as_deref() == Some(id)
                && matches!(t.status.as_str(), "claimed" | "review")
        })
        .max_by_key(|t| t.updated_at)
        .map(|t| AgentTaskDto {
            id: t.id.clone(),
            title: t.title.clone(),
            status: t.status.clone(),
            lease_pct: t
                .lease_expires_at
                .map(|exp| (((exp - snap.now) as f64) / (TASK_LEASE_MS as f64)).clamp(0.0, 1.0)),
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
                peer: if out {
                    m.to_agent.clone()
                } else {
                    m.from_agent.clone()
                },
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

#[derive(Debug, Clone, Serialize)]
pub struct FeedItemDto {
    pub id: i64,
    pub ts: i64,
    pub ago: String,
    pub kind: String,
    pub verb: String,
    pub color_class: String,
    pub agent: Option<String>,
    pub detail: Option<String>,
    /// The task this event concerns, if any (`EventRecord.task_id`). Lets a
    /// consumer resolve the task's CURRENT assignee independently of
    /// `agent` — needed because `agent` is the actor who logged the event
    /// (e.g. `task_fail`'s caller is the reviewer, not the worker whose task
    /// failed) and is not always the subject a listener would expect.
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskNodeDto {
    pub id: String,
    pub title: String,
    pub assignee: Option<String>,
    pub target_role: Option<String>,
    /// Lifecycle status (queued|claimed|review|done|cancelled) — drives the DAG
    /// node's primary color together with `ready` (P4e).
    pub status: String,
    /// Every prerequisite is done. Computed in Rust, never in the webview.
    pub ready: bool,
    /// The specific unsatisfied prereq ids (DEP-F07: name them, not a flag).
    pub blocked_by: Vec<String>,
    /// This task has an un-cleared dispatch gate (join on gate.task.id).
    pub gate_held: bool,
    /// An open operator question concerns this task (join on question.item_id).
    pub awaiting_answer: bool,
    /// Event-derived: poison-parked or stranded (dispatch_parked/strand).
    pub stranded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskLaneDto {
    pub key: String,
    pub label: String,
    pub color: String,
    pub tasks: Vec<TaskNodeDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObjectiveDto {
    pub text: Option<String>,
    pub mode: String,
    pub live: bool,
    pub clock_ms: i64,
    pub done: i64,
    pub total: i64,
    pub counts: TaskCounts,
    pub tempo: Vec<u64>,
    pub tempo_peak: u64,
    pub reaction_ms: Option<f64>,
}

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
            EdgeDto {
                from,
                to,
                kind: "msg".into(),
                count,
                last_kind,
                color,
            }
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

#[derive(Debug, Clone, Serialize)]
pub struct AlertDto {
    pub severity: String, // "danger" | "warn"
    pub agent: String,
    pub kind: String, // "down" | "bottleneck" | "lease" | "loop" | "idle"
    pub head: String,
    pub body: String,
}

/// A still-open dispatch gate for the operator's tray (DSURF-F01). `state` is
/// `"required"` or `"held"`; an `approved` gate never appears.
#[derive(Debug, Clone, Serialize)]
pub struct GateDto {
    pub task_id: String,
    pub title: String,
    pub state: String,
}

/// A task-dependency edge for the ObjectiveBoard DAG (P4e). `from` is the
/// prerequisite (arrow tail), `to` the dependent (arrow head) — the arrow points
/// "must finish before". `satisfied` = the prereq is done (edge renders faded).
#[derive(Debug, Clone, Serialize)]
pub struct DepEdgeDto {
    pub from: String,
    pub to: String,
    pub satisfied: bool,
}

/// A pending operator question for the clarification tray (P4d). `id` is the
/// MESSAGE id — the reply is keyed on it, never on `from_agent`.
#[derive(Debug, Clone, Serialize)]
pub struct QuestionDto {
    pub id: i64,
    pub from_agent: String,
    pub text: String,
    pub ago: String,
    pub item_id: Option<String>,
    pub default_answer: Option<String>,
}

const LEASE_WARN_MS: i64 = 3 * 60_000; // surface a lease within 3 min of expiry
const REVIEW_BOTTLENECK: usize = 2; // >=2 review-lane tasks on one reviewer

/// Silence before an agent is called **DOWN** in the alert rail.
///
/// Deliberately NOT `snapshot::presence(..) == "dead"` (300 s). `last_seen`
/// only advances when an agent touches the drover CLI, so an agent that is
/// *working* — running a suite, editing several files, thinking — is
/// indistinguishable from one that has died. E2E-01-10 measured the cost of
/// treating those as the same thing: 61 nudge events in a 682-row chronicle,
/// 9% of the entire log, against ZERO agents that were actually dead.
///
/// 300 s is where the SUPERVISOR starts *nudging*, not where it gives up:
/// respawn additionally needs `max_nudges_before_restart` (2) nudges at
/// `nudge_cooldown_s` (300 s) apart, so drover itself does not treat an agent
/// as gone until ~900 s (`config.rs:PolicyConfig::default`). Raising a red
/// "DOWN · relaunch to resume" at 300 s asserted, three times over, something
/// the engine did not believe — and an alert that cries wolf on healthy agents
/// is worse than no alert, because it trains the operator to ignore the one
/// that matters.
const DOWN_ALERT_MS: i64 = 900_000;

/// How recently the supervisor must have nudged an agent for the `idle` warn
/// to stand.
///
/// The rule read "a stale agent that was recently nudged" and implemented
/// "…that has EVER been nudged inside the retained event window", which is not
/// the same sentence. Once any nudge landed, the warn re-armed every time the
/// agent went 15 s without a CLI call — i.e. permanently, for a working agent.
/// One nudge cooldown is the honest window: past it, the supervisor has itself
/// declined to nudge again, so there is nothing current to report.
const IDLE_NUDGE_WINDOW_MS: i64 = 300_000;

/// Health alerts derived from real state, ordered danger-first (spec HUD-F08).
pub fn alerts_of(snap: &Snapshot) -> Vec<AlertDto> {
    let now = snap.now;
    let mut out: Vec<AlertDto> = Vec::new();

    // DOWN agents (danger) — at DOWN_ALERT_MS, the point drover itself stops
    // nudging and starts respawning, not the 300s where it merely starts to
    // wonder. See DOWN_ALERT_MS.
    for a in &snap.agents {
        let seen = a.last_seen.unwrap_or(a.joined_at);
        if now - seen >= DOWN_ALERT_MS {
            let ago = fmt_ago(seen, now);
            out.push(AlertDto {
                severity: "danger".into(),
                agent: a.id.clone(),
                kind: "down".into(),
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
                    severity: "warn".into(),
                    agent: agent.into(),
                    kind: "bottleneck".into(),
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
                    severity: "warn".into(),
                    agent: to.clone(),
                    kind: "lease".into(),
                    head: "Lease expiring".into(),
                    body: format!(
                        "{to} · {} · {}m left",
                        t.id,
                        ((left + 59_999) / 60_000).max(1)
                    ),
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
                            severity: "warn".into(),
                            agent: a.clone(),
                            kind: "loop".into(),
                            head: "Loop guard tripped".into(),
                            body: format!("{a} · repeat detected, nudged"),
                        });
                    }
                }
            }
        }
    }
    // idle/nudged (warn): an agent the supervisor is nudging RIGHT NOW.
    //
    // Both halves are time-bounded on purpose. The nudge must be recent
    // (IDLE_NUDGE_WINDOW_MS) or the warn outlives the condition it reports;
    // and the agent must be past the same silence the supervisor acts on, not
    // the 15s `presence` "stale" tier, which a working agent crosses between
    // any two CLI calls. Suppressed once DOWN_ALERT_MS has passed so an agent
    // never carries the amber "idle" and the red "DOWN" at the same time,
    // saying two different things about one silence.
    for a in &snap.agents {
        let seen = a.last_seen.unwrap_or(a.joined_at);
        let silent = now - seen;
        let quiet_enough = (snapshot::STALE_MS..DOWN_ALERT_MS).contains(&silent);
        let nudged = snap.events.iter().any(|e| {
            e.kind == "nudge"
                && e.agent.as_deref() == Some(a.id.as_str())
                && now - e.ts <= IDLE_NUDGE_WINDOW_MS
        });
        if quiet_enough && nudged {
            let ago = fmt_ago(seen, now);
            out.push(AlertDto {
                severity: "warn".into(),
                agent: a.id.clone(),
                kind: "idle".into(),
                head: "Agent idle".into(),
                body: format!("{} · {ago} silent · nudged", a.id),
            });
        }
    }
    // parked (danger): a task poison-parked at max dispatch attempts (DSURF-F03).
    // Event-sourced — dispatch_attempts/max_dispatch_attempts live off the
    // read-only Snapshot; the dispatch_parked event is the reachable signal.
    {
        use std::collections::BTreeSet;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in &snap.events {
            if e.kind == "dispatch_parked" {
                if let Some(id) = &e.task_id {
                    if seen.insert(id.as_str()) {
                        out.push(AlertDto {
                            severity: "danger".into(),
                            // Empty: a pooled task has no agent — the click-to-inspect
                            // seam (SystemAlerts→onSelect) treats `agent` as a hero id,
                            // so a task id here would misnavigate the inspector.
                            agent: String::new(),
                            kind: "parked".into(),
                            head: "Task parked".into(),
                            body: format!("{id} · hit max dispatch attempts"),
                        });
                    }
                }
            }
        }
    }
    // stranded (warn): a ready pooled task with no idle role-match (DSURF-F03).
    // Event-sourced so it matches `drover dispatch status` (the engine computed
    // readiness when it emitted); detail is "{role}#{attempts}".
    {
        use std::collections::BTreeSet;
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for e in &snap.events {
            if e.kind == "dispatch_strand" {
                if let Some(id) = &e.task_id {
                    if seen.insert(id.as_str()) {
                        let role = e
                            .detail
                            .as_deref()
                            .and_then(|d| d.split('#').next())
                            .filter(|r| !r.is_empty())
                            .unwrap_or("a worker");
                        out.push(AlertDto {
                            severity: "warn".into(),
                            // Empty: a pooled task has no agent (see the parked case).
                            agent: String::new(),
                            kind: "strand".into(),
                            head: "Task stranded".into(),
                            body: format!("{id} · no idle {role}"),
                        });
                    }
                }
            }
        }
    }
    out.sort_by_key(|x| if x.severity == "danger" { 0 } else { 1 });
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineRosterDto {
    pub known: Vec<String>,
    pub installed: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArenaDto {
    pub workspace: String,
    pub now: i64,
    pub idle: bool,
    pub activity_ago: Option<String>,
    pub objective: ObjectiveDto,
    /// The crew the operator composed. The supervisor is NOT in here — see
    /// [`overseer`](Self::overseer).
    pub roster: Vec<AgentCardDto>,
    /// The supervisor, projected separately because it is arena chrome rather
    /// than a unit you field (Albert, 2026-07-29).
    ///
    /// `drover up` registers it as an agent row so it can act — publish the
    /// goal, nudge, break loops, prod momentum, reclaim leases — and until now
    /// every consumer of `roster` inherited that as "a crew member". The live
    /// run measured what that costs: `drover agents` tags every crew member with
    /// its runtime and the supervisor with nothing, because it runs no model and
    /// spends no tokens; it never claims a task, so its bay read "idle —
    /// awaiting task" forever; and bay order is `ORDER BY joined_at`
    /// (`store.rs:list_agents`), so the one unit nobody composed kept winning
    /// BAY 01.
    ///
    /// The split is HERE and not in the views on purpose. A client-side filter
    /// has to be repeated by every consumer — the Deck grid, the HUD
    /// flow-graph, the roster rail, the engine roster — and the first one that
    /// forgets puts the supervisor back among the crew. Projecting it out once
    /// means a view can only get it by asking for it.
    ///
    /// `Option` because a workspace whose herd has never been up has no
    /// supervisor row yet, and `ensure_supervisor_registered` only runs when
    /// something needs it.
    pub overseer: Option<AgentCardDto>,
    pub loadouts: Vec<LoadoutDto>,
    pub board: Vec<TaskLaneDto>,
    pub engines: EngineRosterDto,
    pub roster_max_level: i64,
    pub roster_max_missions: i64,
    pub graph: GraphDto,
    pub alerts: Vec<AlertDto>,
    pub gates: Vec<GateDto>,
    pub questions: Vec<QuestionDto>,
    pub dep_edges: Vec<DepEdgeDto>,
    pub dispatch_mode: String,
    pub dispatch_mode_source: String,
}

pub fn feed_item(ev: &EventRecord) -> FeedItemDto {
    let (verb, color_class) = verb_of(&ev.kind);
    FeedItemDto {
        id: ev.id,
        ts: ev.ts,
        ago: String::new(), // filled by build_arena_dto where `now` is known
        kind: ev.kind.clone(),
        verb: verb.to_string(),
        color_class: color_class.to_string(),
        agent: ev.agent.clone(),
        detail: ev.detail.clone(),
        task_id: ev.task_id.clone(),
    }
}

fn lane(
    key: &str,
    label: &str,
    tasks: &[TaskRecord],
    now_status: &str,
    node_meta: &std::collections::HashMap<String, NodeMeta>,
) -> TaskLaneDto {
    let nodes = tasks
        .iter()
        .filter(|t| t.status == now_status)
        .map(|t| {
            let m = node_meta.get(&t.id);
            TaskNodeDto {
                id: t.id.clone(),
                title: t.title.clone(),
                assignee: t.assigned_to.clone(),
                target_role: t.target_role.clone(),
                status: t.status.clone(),
                ready: m.map(|m| m.ready).unwrap_or(true),
                blocked_by: m.map(|m| m.blocked_by.clone()).unwrap_or_default(),
                gate_held: m.map(|m| m.gate_held).unwrap_or(false),
                awaiting_answer: m.map(|m| m.awaiting_answer).unwrap_or(false),
                stranded: m.map(|m| m.stranded).unwrap_or(false),
            }
        })
        .collect();
    TaskLaneDto {
        key: key.into(),
        label: label.into(),
        color: snapshot::status_hex(now_status).to_string(),
        tasks: nodes,
    }
}

pub fn build_arena_dto(snap: &Snapshot, workspace: &Path) -> ArenaDto {
    let now = snap.now;
    let total_missions: i64 = snap.done_by_agent.values().copied().sum::<i64>().max(1);

    // roster — keyed by agent. Every agent row is built the same way; the
    // supervisor is partitioned out afterwards rather than skipped here, so the
    // overseer card carries the same live state (DOWN, seen_ago, unread) the
    // crew cards do. A DOWN supervisor is the one supervisor state an operator
    // must act on: nothing nudges, nothing reclaims, and the herd can stall in
    // silence — which is the property v0.19.0 exists to prevent.
    let all_cards: Vec<AgentCardDto> = snap
        .agents
        .iter()
        .map(|a| {
            let missions = snap.done_by_agent.get(&a.id).copied().unwrap_or(0);
            let seen_ts = a.last_seen.unwrap_or(a.joined_at);
            let state = match snapshot::presence(a.last_seen, a.joined_at, now) {
                "fresh" => "DEPLOYED",
                "stale" => "HOLDING",
                _ => "DOWN",
            };
            let role = canonical_role(&a.role);
            let tenure_ms = (now - a.joined_at).max(0);
            let tenure_days = (tenure_ms as f64 / 86_400_000.0).max(1e-6);
            AgentCardDto {
                id: a.id.clone(),
                name: drover::personas::resolve_name(&snap.personas, &a.role),
                class: role.to_string(),
                emblem: loadout::default_emblem(role).to_string(),
                color: snapshot::agent_hex(&a.id, &a.role).to_string(),
                group: squad_of(&a.role).to_string(),
                state: state.to_string(),
                seen_ts,
                seen_ago: fmt_ago(seen_ts, now),
                unread: snap.unread.get(&a.id).copied().unwrap_or(0),
                missions,
                mission_unit: if role == "orchestrator" {
                    "integrations".into()
                } else {
                    "missions".into()
                },
                level: snapshot::level_of(missions),
                xp_pct: snapshot::xp_pct(missions),
                branch: a.branch.clone(),
                velocity_per_day: missions as f64 / tenure_days,
                contribution_pct: (100 * missions / total_missions),
                tenure_ms,
                task: agent_task(snap, &a.id),
                comms: agent_comms(snap, &a.id),
            }
        })
        .collect();
    let (overseer_cards, roster): (Vec<AgentCardDto>, Vec<AgentCardDto>) = all_cards
        .into_iter()
        .partition(|c| c.class == OVERSEER_CLASS);
    let overseer = overseer_cards.into_iter().next();

    // loadouts — keyed by class (builtins ∪ live roles), class missions = Σ agent missions
    let mut classes: Vec<String> = loadout::BUILTIN_CLASSES
        .iter()
        .map(|s| s.to_string())
        .collect();
    for a in &snap.agents {
        let r = canonical_role(&a.role).to_string();
        if !classes.contains(&r) {
            classes.push(r);
        }
    }
    let loadouts: Vec<LoadoutDto> = classes
        .iter()
        .map(|class| {
            let class_missions: i64 = snap
                .agents
                .iter()
                .filter(|a| canonical_role(&a.role) == class)
                .map(|a| snap.done_by_agent.get(&a.id).copied().unwrap_or(0))
                .sum();
            let lo =
                loadout::load(workspace, class).unwrap_or_else(|_| loadout::Loadout::new(class));
            LoadoutDto::from(&lo, class_missions)
        })
        .collect();

    // P4e: per-node readiness/blocker state, computed HERE in Rust (data honesty)
    // from the flat task list + dependency edges + already-loaded gate/question/
    // event signals — no new store calls. Mirrors Store::unsatisfied_deps'
    // semantics: a blocker is a prereq that EXISTS and is not done (a dangling
    // prereq id, absent from snap.tasks, is dropped, like the store's INNER JOIN).
    use std::collections::{HashMap, HashSet};
    let status_by_id: HashMap<&str, &str> = snap
        .tasks
        .iter()
        .map(|t| (t.id.as_str(), t.status.as_str()))
        .collect();
    let mut deps_by_id: HashMap<&str, Vec<&str>> = HashMap::new();
    for (dependent, prereq) in &snap.dep_edges {
        deps_by_id
            .entry(dependent.as_str())
            .or_default()
            .push(prereq.as_str());
    }
    let gated: HashSet<&str> = snap.gates.iter().map(|g| g.task.id.as_str()).collect();
    let awaiting: HashSet<&str> = snap
        .questions
        .iter()
        .filter_map(|q| q.item_id.as_deref())
        .collect();
    let mut stranded_ids: HashSet<&str> = HashSet::new();
    for e in &snap.events {
        if e.kind == "dispatch_strand" || e.kind == "dispatch_parked" {
            if let Some(id) = e.task_id.as_deref() {
                stranded_ids.insert(id);
            }
        }
    }
    let node_meta: HashMap<String, NodeMeta> = snap
        .tasks
        .iter()
        .map(|t| {
            let blocked_by: Vec<String> = deps_by_id
                .get(t.id.as_str())
                .into_iter()
                .flatten()
                .filter(|p| {
                    status_by_id
                        .get(**p)
                        .is_some_and(|s| *s != drover::store::TASK_DONE)
                })
                .map(|p| p.to_string())
                .collect();
            (
                t.id.clone(),
                NodeMeta {
                    ready: blocked_by.is_empty(),
                    blocked_by,
                    gate_held: gated.contains(t.id.as_str()),
                    awaiting_answer: awaiting.contains(t.id.as_str()),
                    stranded: stranded_ids.contains(t.id.as_str()),
                },
            )
        })
        .collect();

    let board = vec![
        lane("queued", "Queued", &snap.tasks, "queued", &node_meta),
        lane("claimed", "Claimed", &snap.tasks, "claimed", &node_meta),
        lane("review", "In Review", &snap.tasks, "review", &node_meta),
        lane("done", "Complete", &snap.tasks, "done", &node_meta),
        lane(
            "cancelled",
            "Cancelled",
            &snap.tasks,
            "cancelled",
            &node_meta,
        ),
    ];

    let dep_edges: Vec<DepEdgeDto> = snap
        .dep_edges
        .iter()
        .map(|(dependent, prereq)| DepEdgeDto {
            from: prereq.clone(),
            to: dependent.clone(),
            satisfied: status_by_id
                .get(prereq.as_str())
                .is_some_and(|s| *s == drover::store::TASK_DONE),
        })
        .collect();

    let last_event_ts = snap.events.last().map(|e| e.ts);
    let roster_max_level = roster.iter().map(|a| a.level).max().unwrap_or(1).max(1);
    let roster_max_missions = roster.iter().map(|a| a.missions).max().unwrap_or(1).max(1);
    let graph = graph_of(snap);
    let alerts = alerts_of(snap);
    let gates = snap
        .gates
        .iter()
        .map(|g| GateDto {
            task_id: g.task.id.clone(),
            title: g.task.title.clone(),
            state: g.state.clone(),
        })
        .collect();
    let questions = snap
        .questions
        .iter()
        .map(|q| QuestionDto {
            id: q.id,
            from_agent: q.from_agent.clone(),
            text: q.content.clone(),
            ago: fmt_ago(q.created_at, snap.now),
            item_id: q.item_id.clone(),
            default_answer: q.default_answer.clone(),
        })
        .collect();

    ArenaDto {
        workspace: workspace.display().to_string(),
        now,
        idle: last_event_ts.map(|ts| now - ts >= STALE_MS).unwrap_or(true),
        activity_ago: last_event_ts.map(|ts| fmt_ago(ts, now)),
        objective: ObjectiveDto {
            text: snap.goal.clone(),
            mode: snap.goal_mode.clone(),
            live: last_event_ts.map(|ts| now - ts < STALE_MS).unwrap_or(false),
            clock_ms: if snap.goal_set_at > 0 {
                (now - snap.goal_set_at).max(0)
            } else {
                0
            },
            done: snap.counts.done,
            total: snap.counts.total,
            counts: snap.counts,
            tempo: snap.throughput.clone(),
            tempo_peak: snap.throughput.iter().copied().max().unwrap_or(0),
            reaction_ms: snap.avg_delivery_ms,
        },
        roster,
        overseer,
        loadouts,
        board,
        engines: EngineRosterDto {
            known: loadout::KNOWN_RUNTIMES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            installed: loadout::installed_runtimes(),
        },
        roster_max_level,
        roster_max_missions,
        graph,
        alerts,
        gates,
        questions,
        dep_edges,
        dispatch_mode: snap.dispatch_mode.clone(),
        dispatch_mode_source: snap.dispatch_mode_source.clone(),
    }
}

/// One announcer decision, pushed to the webview on the `announce` channel.
/// The webview renders this — it composes nothing (spec D3 / VOX-N03).
#[derive(Debug, Clone, Serialize)]
pub struct AnnounceDto {
    /// Correlation id copied from `announcer::Verdict::id` (Important review
    /// finding) — lets the webview tell a stale `announce_done` (emitted
    /// from a slower, earlier utterance, on a separate blocking-pool
    /// thread, with no cross-thread ordering guarantee against a NEWER
    /// `announce`) apart from the one it is currently showing.
    pub id: u64,
    /// "speaking" | "suppressed"
    pub state: String,
    pub utterance: String,
    pub verb: String,
    pub agent: String,
    pub severity: String,
    pub suppressed_reason: Option<String>,
    pub ts: i64,
}

/// Test-only DTO builders shared across modules (announcer tests build minimal
/// arenas rather than standing up a real workspace).
#[cfg(test)]
pub mod test_support {
    use super::*;

    pub fn empty_arena() -> ArenaDto {
        ArenaDto {
            overseer: None,
            workspace: String::new(),
            now: 0,
            idle: false,
            activity_ago: None,
            objective: ObjectiveDto {
                text: None,
                mode: String::new(),
                live: false,
                clock_ms: 0,
                done: 0,
                total: 0,
                counts: Default::default(),
                tempo: Vec::new(),
                tempo_peak: 0,
                reaction_ms: None,
            },
            roster: Vec::new(),
            loadouts: Vec::new(),
            board: Vec::new(),
            engines: EngineRosterDto {
                known: Vec::new(),
                installed: Vec::new(),
            },
            roster_max_level: 0,
            roster_max_missions: 0,
            graph: GraphDto { edges: Vec::new() },
            alerts: Vec::new(),
            gates: vec![],
            questions: vec![],
            dep_edges: vec![],
            dispatch_mode: "auto".into(),
            dispatch_mode_source: "default".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drover::personas;
    use drover::snapshot::Snapshot;
    use drover::store::MessageRecord;
    use drover::store::{AgentRecord, EventRecord, TaskCounts, TaskRecord};
    use std::collections::HashMap;

    /// Seeds a throwaway workspace with real loadout YAML for the five builtin
    /// classes (mirroring gui/design/BRIEF.md's LOADOUTS). `build_arena_dto` reads
    /// these rich builds back, so nothing is hardcoded in the DTO layer. `runtime`
    /// stays None (the DTO shows the class default); model/gear/perks/subagents/
    /// doctrine drive the rarity/rune/gear/summon assertions.
    fn seed_workspace() -> tempfile::TempDir {
        use drover::loadout::Loadout;
        let dir = tempfile::tempdir().unwrap();
        let seeds = [
            Loadout {
                model: Some("opus".into()),
                doctrine: Some(
                    "Sole integrator — writing agents never share a tree; the Overlord alone merges.".into(),
                ),
                perks: vec![
                    "Runs the herd to completion — no gates".into(),
                    "Sole merge authority".into(),
                    "Spawns & nudges the herd".into(),
                ],
                gear: vec!["socraticode".into(), "lean-ctx".into()],
                subagents: vec!["code-architect".into()],
                ..Loadout::new("orchestrator")
            },
            Loadout {
                model: Some("sonnet".into()),
                doctrine: Some("Generalist executor — claim any task, deliver in an isolated worktree.".into()),
                perks: vec!["Worktree + branch isolation".into(), "No shared working tree".into()],
                gear: vec!["exa".into()],
                subagents: vec![],
                ..Loadout::new("worker")
            },
            Loadout {
                model: Some("opus".into()),
                doctrine: Some("Code-only specialist — TDD, no scope creep.".into()),
                perks: vec!["Strict red→green→commit".into(), "Code changes only".into()],
                gear: vec!["context7".into(), "socraticode".into()],
                subagents: vec![],
                ..Loadout::new("coder")
            },
            Loadout {
                model: Some("opus".into()),
                doctrine: Some("Two-lens adversarial review — refute before you approve.".into()),
                perks: vec!["Blocks on -D warnings".into(), "Independent verification".into()],
                gear: vec!["lean-ctx".into()],
                subagents: vec!["code-reviewer".into()],
                ..Loadout::new("reviewer")
            },
            Loadout {
                model: Some("sonnet".into()),
                doctrine: Some("Verify, don't fabricate — cross-validate every claim.".into()),
                perks: vec!["Cross-validates sources".into(), "Cites or it didn't happen".into()],
                gear: vec!["exa".into(), "parallel-search".into()],
                subagents: vec!["web-researcher".into()],
                ..Loadout::new("researcher")
            },
        ];
        for lo in &seeds {
            drover::loadout::save(dir.path(), lo).unwrap();
        }
        dir
    }

    /// A handcrafted, fully deterministic snapshot (fixed `now`, no wall clock),
    /// extended to the seven-agent mockup roster so the honest level curve, the
    /// five task lanes, and the 60-bucket TEMPO series are all exercised.
    fn fixture_snapshot() -> Snapshot {
        let now = 1_752_820_000_000_i64;
        let agent = |id: &str, role: &str, seen_delta: i64| AgentRecord {
            id: id.into(),
            role: role.into(),
            joined_at: now - 3_600_000,
            last_seen: Some(now - seen_delta),
            status: "active".into(),
            archived_at: None,
            client_type: Some("claude".into()),
            pane_id: Some("%7".into()),
            branch: Some(format!("drover/{id}")),
            worktree: Some(format!("/tmp/wt/{id}")),
        };
        let task = |id: &str, title: &str, status: &str, to: &str, age: i64| TaskRecord {
            id: id.into(),
            title: title.into(),
            body: String::new(),
            created_by: "orchestrator".into(),
            assigned_to: Some(to.into()),
            status: status.into(),
            priority: 1,
            lease_expires_at: None,
            attempts: if status == "queued" { 1 } else { 0 },
            result_summary: None,
            review_note: None,
            created_at: now - age,
            updated_at: now - age / 2,
            completed_at: if status == "done" {
                Some(now - age / 4)
            } else {
                None
            },
            target_role: None,
        };
        let event = |id: i64, kind: &str, agent: Option<&str>, delta: i64| EventRecord {
            id,
            ts: now - delta,
            kind: kind.into(),
            agent: agent.map(str::to_string),
            task_id: None,
            detail: Some(format!("{kind} detail")),
        };
        // The mockup's OPS TEMPO meter: 60 buckets, peak 11 (arena-blend.html).
        let throughput: Vec<u64> = vec![
            0, 0, 1, 0, 0, 2, 1, 0, 3, 1, 0, 0, 2, 4, 1, 0, 2, 1, 3, 2, 0, 1, 5, 3, 2, 4, 1, 0, 2,
            6, 3, 1, 4, 2, 5, 3, 2, 7, 4, 2, 1, 3, 6, 4, 8, 5, 3, 2, 6, 9, 5, 4, 7, 3, 6, 4, 8, 5,
            7, 11,
        ];
        Snapshot {
            now,
            goal: Some("ship the arena hero-select".into()),
            goal_mode: "create".into(),
            goal_set_at: now - 1_800_000,
            goal_done_at: None,
            goal_summary: None,
            agents: vec![
                agent("orchestrator", "orchestrator", 4_000),
                agent("worker-1", "worker", 45_000),
                agent("coder-1", "coder", 8_000),
                agent("reviewer-1", "reviewer", 30_000),
                agent("coder-2", "coder", 45_000),
                // 20 min silent: past DOWN_ALERT_MS, so this is an agent drover
                // has actually given up on rather than one it is still nudging.
                // It was 600_000 — "dead" by `presence`, but inside the window
                // where the supervisor is only nudging, which is exactly the
                // state that must NOT raise a red DOWN alert any more.
                agent("researcher-1", "researcher", 1_200_000),
                agent("worker-2", "worker", 90_000),
            ],
            unread: HashMap::from([("worker-1".to_string(), 2_i64)]),
            tasks: vec![
                task(
                    "t-q00001",
                    "wire the watcher",
                    "queued",
                    "worker-1",
                    900_000,
                ),
                task(
                    "t-q00002",
                    "draft the objective bar",
                    "queued",
                    "worker-2",
                    850_000,
                ),
                task(
                    "t-q00003",
                    "seed the engine roster",
                    "queued",
                    "coder-1",
                    800_000,
                ),
                task(
                    "t-c00001",
                    "build persona cards",
                    "claimed",
                    "worker-1",
                    600_000,
                ),
                task(
                    "t-c00002",
                    "port arena tokens",
                    "claimed",
                    "coder-2",
                    560_000,
                ),
                task(
                    "t-c00003",
                    "assemble the roster rail",
                    "claimed",
                    "coder-1",
                    520_000,
                ),
                task(
                    "t-r00001",
                    "review kanban lanes",
                    "review",
                    "reviewer-1",
                    300_000,
                ),
                task(
                    "t-r00002",
                    "audit the honesty pins",
                    "review",
                    "reviewer-1",
                    280_000,
                ),
                task(
                    "t-r00003",
                    "Integrating reviewer-1's verdict",
                    "review",
                    "orchestrator",
                    120_000,
                ),
                task(
                    "t-d00001",
                    "scaffold the crate",
                    "done",
                    "coder-1",
                    1_200_000,
                ),
                task(
                    "t-d00002",
                    "lift snapshot into the lib",
                    "done",
                    "coder-2",
                    1_150_000,
                ),
                task("t-d00003", "read-only store", "done", "coder-1", 1_100_000),
                task(
                    "t-d00004",
                    "derive the level curve",
                    "done",
                    "coder-2",
                    1_050_000,
                ),
                task(
                    "t-d00005",
                    "wire the palette hex",
                    "done",
                    "worker-1",
                    1_000_000,
                ),
                task("t-d00006", "map the squads", "done", "worker-2", 950_000),
                task(
                    "t-x00001",
                    "cancelled experiment",
                    "cancelled",
                    "worker-1",
                    2_000_000,
                ),
                task(
                    "t-x00002",
                    "cancel the faked LV12",
                    "cancelled",
                    "worker-2",
                    1_900_000,
                ),
            ],
            counts: TaskCounts {
                total: 17,
                queued: 3,
                claimed: 3,
                review: 3,
                done: 6,
                cancelled: 2,
            },
            throughput,
            messages: vec![
                MessageRecord {
                    id: 1,
                    from_agent: "worker-1".into(),
                    to_agent: "reviewer-1".into(),
                    content: "please review".into(),
                    created_at: now - 40_000,
                    read_at: None,
                    kind: "send".into(),
                    task_id: Some("t-c00001".into()),
                    reply_to: None,
                    answered_at: None,
                },
                MessageRecord {
                    id: 2,
                    from_agent: "worker-1".into(),
                    to_agent: "reviewer-1".into(),
                    content: "bump".into(),
                    created_at: now - 20_000,
                    read_at: None,
                    kind: "send".into(),
                    task_id: None,
                    reply_to: Some(1),
                    answered_at: None,
                },
                MessageRecord {
                    id: 3,
                    from_agent: "reviewer-1".into(),
                    to_agent: "orchestrator".into(),
                    content: "verdict READY".into(),
                    created_at: now - 8_000,
                    read_at: None,
                    kind: "send".into(),
                    task_id: None,
                    reply_to: None,
                    answered_at: None,
                },
            ],
            events: vec![
                event(101, "task_claim", Some("worker-1"), 30_000),
                event(102, "task_fail", Some("coder-1"), 20_000),
                event(103, "loop_break", Some("worker-1"), 10_000),
                event(104, "task_done", Some("coder-1"), 5_000),
                event(105, "nudge", Some("worker-2"), 3_000),
            ],
            done_by_agent: HashMap::from([
                ("orchestrator".to_string(), 6_i64),
                ("worker-1".to_string(), 5_i64),
                ("coder-1".to_string(), 4_i64),
                ("reviewer-1".to_string(), 3_i64),
                ("coder-2".to_string(), 2_i64),
                ("researcher-1".to_string(), 2_i64),
                ("worker-2".to_string(), 1_i64),
            ]),
            avg_delivery_ms: Some(84.0),
            personas: personas::defaults(),
            gates: vec![],
            questions: vec![],
            dep_edges: vec![],
            dispatch_mode: "auto".into(),
            dispatch_mode_source: "default".into(),
        }
    }

    #[test]
    fn graph_edges_derive_from_messages_and_tasks() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let edges = &dto.graph.edges;
        // task-assignment: orchestrator created every task; assigned_to becomes a distinct assign edge
        let assign: Vec<_> = edges.iter().filter(|e| e.kind == "assign").collect();
        assert!(assign
            .iter()
            .any(|e| e.from == "orchestrator" && e.to == "worker-1"));
        // no self-edges, no null assignees
        assert!(edges.iter().all(|e| e.from != e.to));
        // message edges carry a real count + source color (agent_hex of `from`)
        // fixture_snapshot() seeds two worker-1 -> reviewer-1 messages (added below)
        let msg = edges
            .iter()
            .find(|e| e.kind == "msg" && e.from == "worker-1" && e.to == "reviewer-1")
            .expect("missing worker-1 -> reviewer-1 message edge");
        assert_eq!(msg.count, 2);
        assert_eq!(msg.last_kind, "send");
        assert_eq!(msg.color, drover::snapshot::agent_hex("worker-1", "worker"));
    }

    #[test]
    fn alerts_derive_danger_first_from_state() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let a = &dto.alerts;
        assert!(!a.is_empty());
        // danger (a DOWN agent) sorts before any warn
        assert_eq!(a[0].severity, "danger");
        assert_eq!(a[0].agent, "researcher-1"); // presence == dead in the fixture
        assert!(a
            .iter()
            .all(|x| x.severity == "danger" || x.severity == "warn"));
        // a review bottleneck warn exists (reviewer-1 holds 2 review-lane tasks)
        assert!(a
            .iter()
            .any(|x| x.kind == "bottleneck" && x.agent == "reviewer-1"));
        // a loop-guard warn exists (fixture logs loop_break for worker-1)
        assert!(a.iter().any(|x| x.kind == "loop" && x.agent == "worker-1"));
    }

    /// E2E-01-10, in the surface that shouts about it.
    ///
    /// `last_seen` advances only when an agent touches the drover CLI, so a
    /// *working* agent looks exactly like a dead one. The old rules raised a
    /// red DOWN at 300s and an amber "Agent idle" at 15s-with-any-nudge, which
    /// on a healthy herd meant both fired more or less continuously. Reported
    /// from actual use as the alerts being "way too repetitive", and that is
    /// the damage: an alert that cries wolf on working agents trains the
    /// operator to ignore the one that matters.
    #[test]
    fn a_working_agent_past_the_nudge_threshold_is_nudged_amber_not_dead_red() {
        let mut snap = fixture_snapshot();
        let now = snap.now;
        // Silent for 10 minutes and nudged 3s ago: past `presence` "dead"
        // (300s) and inside the supervisor's own nudge ladder, which does not
        // reach respawn until ~900s. drover has NOT given up on this agent.
        snap.agents[1].last_seen = Some(now - 600_000);
        let id = snap.agents[1].id.clone();
        snap.events.push(EventRecord {
            id: 999,
            ts: now - 3_000,
            kind: "nudge".into(),
            agent: Some(id.clone()),
            task_id: None,
            detail: None,
        });

        let alerts = alerts_of(&snap);
        assert!(
            !alerts.iter().any(|x| x.kind == "down" && x.agent == id),
            "600s is where the supervisor NUDGES, not where it gives up — a red \
             'relaunch to resume' there asserts something the engine does not \
             believe: {alerts:?}"
        );
        // It IS the state the amber warn is for: silent past the supervisor's
        // threshold and being nudged right now.
        assert!(
            alerts.iter().any(|x| x.kind == "idle" && x.agent == id),
            "got: {alerts:?}"
        );
    }

    #[test]
    fn the_idle_warn_expires_with_the_nudge_that_justified_it() {
        let mut snap = fixture_snapshot();
        let now = snap.now;
        snap.agents[1].last_seen = Some(now - 600_000);
        let id = snap.agents[1].id.clone();
        // A nudge older than one cooldown: the supervisor has itself declined
        // to nudge again, so there is nothing current to report. Before this,
        // any nudge still in the retained event window re-armed the warn every
        // time the agent went 15s without a CLI call — i.e. permanently.
        snap.events.push(EventRecord {
            id: 999,
            ts: now - (IDLE_NUDGE_WINDOW_MS + 1),
            kind: "nudge".into(),
            agent: Some(id.clone()),
            task_id: None,
            detail: None,
        });
        assert!(
            !alerts_of(&snap)
                .iter()
                .any(|x| x.kind == "idle" && x.agent == id),
            "a stale nudge must not keep an alert standing forever"
        );
    }

    #[test]
    fn an_agent_drover_has_given_up_on_is_down_and_not_also_idle() {
        let mut snap = fixture_snapshot();
        let now = snap.now;
        snap.agents[1].last_seen = Some(now - (DOWN_ALERT_MS + 60_000));
        let id = snap.agents[1].id.clone();
        snap.events.push(EventRecord {
            id: 999,
            ts: now - 3_000,
            kind: "nudge".into(),
            agent: Some(id.clone()),
            task_id: None,
            detail: None,
        });
        let alerts = alerts_of(&snap);
        assert!(alerts.iter().any(|x| x.kind == "down" && x.agent == id));
        assert!(
            !alerts.iter().any(|x| x.kind == "idle" && x.agent == id),
            "one silence must not be reported twice, in two colours, saying two \
             different things: {alerts:?}"
        );
    }

    /// A snapshot with the supervisor row `drover up` actually registers.
    ///
    /// ⚠ `fixture_snapshot` has no `drover`-class agent, and neither did any
    /// frontend fixture — which is why the first, client-side version of this
    /// split landed with all 164 GUI tests green: the change was invisible to
    /// every test that existed. A suite that cannot see a change cannot defend
    /// it, so this builds the state the projection is about instead of hoping
    /// the shared fixture contains it.
    fn snapshot_with_supervisor() -> Snapshot {
        let mut snap = fixture_snapshot();
        let mut supervisor = snap.agents[0].clone();
        supervisor.id = "drover".into();
        supervisor.role = "drover".into();
        // No runtime, and that is the whole argument: `drover agents` tags every
        // crew member with one and the supervisor with nothing, because it runs
        // no model and spends no tokens.
        supervisor.client_type = None;
        supervisor.branch = None;
        supervisor.worktree = None;
        // `ORDER BY joined_at` is what kept handing the one unit nobody composed
        // BAY 01, so the fixture reproduces that: it joined FIRST.
        supervisor.joined_at = snap.agents.iter().map(|a| a.joined_at).min().unwrap() - 1;
        snap.agents.insert(0, supervisor);
        snap
    }

    #[test]
    fn the_supervisor_is_projected_as_the_overseer_and_never_into_the_roster() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&snapshot_with_supervisor(), ws.path());

        let overseer = dto.overseer.as_ref().expect("supervisor is registered");
        assert_eq!(overseer.id, "drover");
        assert_eq!(overseer.class, OVERSEER_CLASS);

        // The property every downstream view depends on. The Deck grid, the HUD
        // flow-graph, the roster rail and the engine roster all iterate `roster`
        // and none of them filters — that is the point of doing it here.
        assert!(
            !dto.roster.iter().any(|c| c.class == OVERSEER_CLASS),
            "supervisor leaked into the roster: {:?}",
            dto.roster.iter().map(|c| &c.id).collect::<Vec<_>>()
        );
        // And nothing else was dropped on the way through: the composed crew is
        // intact, so an empty roster cannot pass the assertion above.
        assert_eq!(dto.roster.len(), fixture_snapshot().agents.len());

        // It carries the same live state a crew card does, because a DOWN
        // supervisor is the one supervisor state an operator must act on:
        // nothing nudges, nothing reclaims, and the herd can stall in silence.
        assert!(!overseer.state.is_empty());
        assert!(!overseer.seen_ago.is_empty());
    }

    #[test]
    fn a_herd_that_has_never_been_up_has_no_overseer() {
        let ws = seed_workspace();
        // `ensure_supervisor_registered` only runs when something needs it, so
        // the field is an Option rather than a card with invented state.
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        assert!(dto.overseer.is_none());
        assert_eq!(dto.roster.len(), fixture_snapshot().agents.len());
    }

    #[test]
    fn card_task_and_comms_enrich_from_snapshot() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let by: std::collections::HashMap<_, _> =
            dto.roster.iter().map(|c| (c.id.as_str(), c)).collect();
        // worker-1 has an active claimed task (from fixture t-c00001)
        let t = by["worker-1"]
            .task
            .as_ref()
            .expect("worker-1 has an active task");
        assert_eq!(t.id, "t-c00001");
        assert_eq!(t.status, "claimed");
        // worker-1 sent 2 messages to reviewer-1 → outbound comms present, honest peer
        let out = by["worker-1"]
            .comms
            .iter()
            .find(|c| c.dir == "out")
            .expect("outbound comm");
        assert_eq!(out.peer, "reviewer-1");
        // an idle agent has no active task
        assert!(
            by["worker-2"].task.is_none()
                || by["worker-2"].task.as_ref().unwrap().status != "claimed"
        );
        // orchestrator integrates reviewer-1's verdict (Finding 1 fixture task, honest review-lane)
        assert_eq!(
            by["orchestrator"].task.as_ref().unwrap().title,
            "Integrating reviewer-1's verdict"
        );
        assert_eq!(by["orchestrator"].task.as_ref().unwrap().status, "review");
    }

    #[test]
    fn roster_derives_state_squad_and_honest_levels() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let by: HashMap<_, _> = dto.roster.iter().map(|a| (a.id.as_str(), a)).collect();
        // presence → state
        assert_eq!(by["orchestrator"].state, "DEPLOYED");
        assert_eq!(by["coder-2"].state, "HOLDING");
        assert_eq!(by["researcher-1"].state, "DOWN");
        // squad map (spec GUI-F07, computed from role — not the mockup's hand-placement)
        assert_eq!(by["orchestrator"].group, "COMMAND");
        assert_eq!(by["coder-1"].group, "OPERATIVES");
        assert_eq!(by["reviewer-1"].group, "RECON");
        // HONEST levels: 6 missions → L3 (NOT the mock's L12); 4 → L3; 1 → L2
        assert_eq!(by["orchestrator"].missions, 6);
        assert_eq!(by["orchestrator"].level, 3);
        assert_eq!(by["orchestrator"].xp_pct, 40);
        assert_eq!(by["orchestrator"].mission_unit, "integrations");
        assert_eq!(by["worker-2"].level, 2);
        // palette parity — this hex comes from Task 1's lifted `agent_hex` /
        // `worker_shade_index` (Task 1 precedes Task 4, so it is already available).
        assert_eq!(by["worker-1"].color, "#38BDF8");
    }

    #[test]
    fn loadouts_are_per_class_with_rarity_and_class_missions() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let lo: HashMap<_, _> = dto.loadouts.iter().map(|l| (l.class.as_str(), l)).collect();
        // one loadout per builtin class, keyed by CLASS not agent (D13)
        for c in drover::loadout::BUILTIN_CLASSES {
            assert!(lo.contains_key(c), "missing {c}");
        }
        // class missions = Σ over agents of that role: coder-1(4)+coder-2(2)=6 → L3
        assert_eq!(lo["coder"].missions, 6);
        assert_eq!(lo["coder"].level, 3);
        // rich build read back from the seeded YAML (mirrors BRIEF.md's LOADOUTS):
        assert_eq!(lo["orchestrator"].model_tier, "APEX"); // opus → APEX
        assert_eq!(lo["worker"].model_tier, "ELITE"); // sonnet → ELITE
        assert_eq!(lo["orchestrator"].gear, vec!["socraticode", "lean-ctx"]);
        assert_eq!(lo["reviewer"].subagents, vec!["code-reviewer"]);
        assert_eq!(dto.engines.known, drover::loadout::KNOWN_RUNTIMES);
    }

    #[test]
    fn objective_reads_progress_tempo_and_board_keeps_cancelled_separate() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        assert_eq!(dto.objective.done, 6);
        assert_eq!(dto.objective.total, 17);
        assert_eq!(dto.objective.tempo.len(), 60);
        assert_eq!(dto.objective.tempo_peak, 11);
        let lanes: HashMap<_, _> = dto.board.iter().map(|l| (l.key.as_str(), l)).collect();
        assert!(lanes.contains_key("cancelled")); // its own terminal lane
        assert!(!lanes["done"]
            .tasks
            .iter()
            .any(|t| t.title.contains("cancel")));
    }

    #[test]
    fn gates_project_open_dispatch_gates() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        let t = snap.tasks[0].clone();
        snap.gates = vec![drover::store::GatePending {
            state: "held".into(),
            task: t.clone(),
        }];
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.gates.len(), 1);
        assert_eq!(dto.gates[0].task_id, t.id);
        assert_eq!(dto.gates[0].title, t.title);
        assert_eq!(dto.gates[0].state, "held");
    }

    #[test]
    fn questions_project_open_operator_questions() {
        use drover::store::QuestionRecord;
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        snap.questions = vec![QuestionRecord {
            id: 4127,
            from_agent: "orchestrator".into(),
            content: "rotate or slide?".into(),
            created_at: snap.now - 5000,
            item_id: Some("auth-refresh".into()),
            default_answer: Some("rotate-on-use".into()),
            // P8's inbox marker. The Deck does not render it (§5 keeps the DTO
            // out of this slice); the field is here so the projection compiles.
            asker_active: true,
        }];
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.questions.len(), 1);
        assert_eq!(dto.questions[0].id, 4127);
        assert_eq!(dto.questions[0].text, "rotate or slide?");
        assert_eq!(dto.questions[0].item_id.as_deref(), Some("auth-refresh"));
        assert_eq!(
            dto.questions[0].default_answer.as_deref(),
            Some("rotate-on-use")
        );
    }

    /// The third lifecycle kind is NOT an arm here on purpose: `verb_of`'s `_`
    /// delegates to `snapshot::event_label`, which owns it, and a second arm
    /// would be the second map VOX-N03 forbids. This is the pin that the
    /// delegation actually reaches it — if the two ever stop agreeing, the GUI
    /// would render a closed question as the dim `PULSE` while the CLI names it.
    #[test]
    fn question_events_have_chronicle_verbs() {
        assert_eq!(verb_of("question_asked").0, "QUESTION");
        assert_eq!(verb_of("question_answered").0, "ANSWERED");
        assert_eq!(verb_of("question_closed").0, "QUESTION CLOSED");
        // E2E-01-8's outcome. It shipped with no arm and rendered as the dim
        // `PULSE` in the GUI feed — the same defect this test was written for
        // one release earlier, which is why the loop below enumerates all four
        // rather than naming the newest one and stopping again.
        assert_eq!(verb_of("question_defaulted").0, "DEFAULTED");
        for kind in [
            "question_asked",
            "question_answered",
            "question_closed",
            "question_defaulted",
        ] {
            assert_ne!(verb_of(kind), ("PULSE", "v-dim"), "{kind}");
        }
    }

    #[test]
    fn dispatch_mode_projects_from_snapshot() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        snap.dispatch_mode = "gated".into();
        snap.dispatch_mode_source = "run override".into();
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.dispatch_mode, "gated");
        assert_eq!(dto.dispatch_mode_source, "run override");
    }

    #[test]
    fn task_nodes_carry_target_role_for_pooled_tasks() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        if let Some(t) = snap.tasks.iter_mut().find(|t| t.status == "queued") {
            t.target_role = Some("coder".into());
        }
        let dto = build_arena_dto(&snap, ws.path());
        let queued = dto.board.iter().find(|l| l.key == "queued").unwrap();
        assert!(queued
            .tasks
            .iter()
            .any(|n| n.target_role.as_deref() == Some("coder")));
        // a pinned/legacy task stays None (no badge) — the read-only-tolerance guard.
        let done = dto.board.iter().find(|l| l.key == "done").unwrap();
        assert!(done.tasks.iter().all(|n| n.target_role.is_none()));
    }

    #[test]
    fn strand_and_parked_alerts_derive_from_events() {
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        snap.events.push(EventRecord {
            id: 900,
            ts: snap.now - 1000,
            kind: "dispatch_parked".into(),
            agent: None,
            task_id: Some("t-poison".into()),
            detail: Some("parked".into()),
        });
        snap.events.push(EventRecord {
            id: 901,
            ts: snap.now - 500,
            kind: "dispatch_strand".into(),
            agent: None,
            task_id: Some("t-wait".into()),
            detail: Some("deployer#0".into()),
        });
        let dto = build_arena_dto(&snap, ws.path());
        let parked = dto
            .alerts
            .iter()
            .find(|a| a.kind == "parked")
            .expect("parked alert");
        assert_eq!(parked.severity, "danger");
        assert!(parked.body.contains("t-poison"));
        // agentless: a pooled task has no hero to inspect, so the click seam
        // must not misnavigate (whole-branch review fix).
        assert_eq!(parked.agent, "", "parked alert carries no agent id");
        let strand = dto
            .alerts
            .iter()
            .find(|a| a.kind == "strand")
            .expect("strand alert");
        assert_eq!(strand.severity, "warn");
        assert!(
            strand.body.contains("deployer"),
            "names the role parsed from the event detail"
        );
        assert_eq!(strand.agent, "", "strand alert carries no agent id");
        // danger sorts before warn
        let pi = dto.alerts.iter().position(|a| a.kind == "parked").unwrap();
        let si = dto.alerts.iter().position(|a| a.kind == "strand").unwrap();
        assert!(pi < si);
    }

    #[test]
    fn feed_items_map_kind_to_verb_and_color() {
        let snap = fixture_snapshot();
        let items: Vec<FeedItemDto> = snap.events.iter().map(feed_item).collect();
        let by_kind: HashMap<_, _> = items.iter().map(|i| (i.kind.as_str(), i)).collect();
        assert_eq!(by_kind["task_done"].verb, "MISSION COMPLETE");
        assert_eq!(by_kind["task_done"].color_class, "v-green");
        assert_eq!(by_kind["task_fail"].verb, "FAILED");
        assert_eq!(by_kind["loop_break"].verb, "LOOP GUARD");
        assert_eq!(by_kind["task_claim"].verb, "CLAIMED");
    }

    #[test]
    fn dispatch_kinds_render_in_the_chronicle_not_as_pulse() {
        // `verb_of`'s `_` arm now delegates to `snapshot::event_label`, so the 7
        // dispatch kinds render with a real verb instead of the dim PULSE default.
        assert_ne!(verb_of_public("task_dispatch"), ("PULSE", "v-dim"));
        assert_eq!(verb_of_public("gate_pending"), ("GATE PENDING", "v-amber"));
        // Kinds `verb_of` already owns are untouched.
        assert_eq!(verb_of_public("task_done"), ("MISSION COMPLETE", "v-green"));
        // A genuinely unknown kind still falls through to PULSE.
        assert_eq!(verb_of_public("heartbeat"), ("PULSE", "v-dim"));
    }

    /// Data-honesty pin (spec D12): nothing gamified is hardcoded — every level
    /// derives from the documented curve applied to the real missions count.
    #[test]
    fn every_level_derives_from_missions_not_a_literal() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        for a in &dto.roster {
            assert_eq!(
                a.level,
                drover::snapshot::level_of(a.missions),
                "{} level not derived",
                a.id
            );
            assert_eq!(
                a.xp_pct,
                drover::snapshot::xp_pct(a.missions),
                "{} xp not derived",
                a.id
            );
        }
        // roster maxima are real, not the mockup's 12/6
        assert_eq!(dto.roster_max_missions, 6);
        assert_eq!(dto.roster_max_level, drover::snapshot::level_of(6));
    }

    #[test]
    fn task_nodes_carry_readiness_and_blocker_state() {
        use drover::store::{QuestionRecord, TaskRecord};
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        // a (queued, done), b (queued) depends on c (queued, NOT done) -> b blocked.
        let mk = |id: &str, status: &str| TaskRecord {
            id: id.into(),
            title: id.into(),
            body: "".into(),
            created_by: "o".into(),
            assigned_to: None,
            status: status.into(),
            priority: 1,
            lease_expires_at: None,
            attempts: 0,
            result_summary: None,
            review_note: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
            target_role: None,
        };
        snap.tasks = vec![mk("a", "done"), mk("b", "queued"), mk("c", "queued")];
        snap.dep_edges = vec![("b".into(), "c".into())]; // b depends on c
        snap.gates = vec![]; // (a GatePending needs a whole TaskRecord; test gate via id below)
        snap.questions = vec![QuestionRecord {
            id: 1,
            from_agent: "orchestrator".into(),
            content: "?".into(),
            created_at: 0,
            item_id: Some("a".into()),
            default_answer: None,
            asker_active: true,
        }];
        snap.events = vec![]; // stranded covered by Task-2 events; keep this test focused

        let dto = build_arena_dto(&snap, ws.path());
        let node = |id: &str| {
            dto.board
                .iter()
                .flat_map(|l| &l.tasks)
                .find(|n| n.id == id)
                .unwrap()
        };
        assert!(node("a").ready && node("a").blocked_by.is_empty());
        assert!(
            node("a").awaiting_answer,
            "question.item_id == a -> awaiting"
        );
        assert!(!node("b").ready);
        assert_eq!(node("b").blocked_by, vec!["c".to_string()]);
        assert_eq!(node("b").status, "queued");
    }

    #[test]
    fn dep_edges_project_prereq_to_dependent_with_satisfied() {
        use drover::store::TaskRecord;
        let ws = seed_workspace();
        let mut snap = fixture_snapshot();
        let mk = |id: &str, status: &str| TaskRecord {
            id: id.into(),
            title: id.into(),
            body: "".into(),
            created_by: "o".into(),
            assigned_to: None,
            status: status.into(),
            priority: 1,
            lease_expires_at: None,
            attempts: 0,
            result_summary: None,
            review_note: None,
            created_at: 0,
            updated_at: 0,
            completed_at: None,
            target_role: None,
        };
        snap.tasks = vec![mk("a", "done"), mk("b", "queued")];
        snap.dep_edges = vec![("b".into(), "a".into())]; // b depends on a (a is done)
        let dto = build_arena_dto(&snap, ws.path());
        assert_eq!(dto.dep_edges.len(), 1);
        assert_eq!(dto.dep_edges[0].from, "a"); // prereq = arrow tail
        assert_eq!(dto.dep_edges[0].to, "b"); // dependent = arrow head
        assert!(dto.dep_edges[0].satisfied, "prereq a is done -> satisfied");
    }

    /// Overwrite every field whose value comes from the machine rather than from
    /// the snapshot, so the golden fixture means the same thing everywhere:
    /// `workspace` is a tempdir path, and `engines.installed` is a live PATH scan
    /// for the ten known AI CLIs. Shared by the assertion and the regenerator so
    /// the two can never pin different things.
    fn pin_env_fields(dto: &mut ArenaDto) {
        dto.workspace = "/workspace".into();
        dto.engines.installed = dto.engines.known.clone();
    }

    /// Asserts the committed golden fixture the Vitest suites render from is current
    /// — it does NOT rewrite the file. Deterministic: `fixture_snapshot()` pins `now`
    /// and `seed_workspace()` writes the loadouts the DTO reads, so there is no wall
    /// clock and no local-timezone string. Regenerate via the ignored test below.
    ///
    /// ⚠ There are THREE machine-dependent fields, not one, and [`pin_env_fields`]
    /// pins all of them. The third was found the first time this ever ran off a
    /// developer machine: `engines.installed` is a live PATH scan, so the committed
    /// fixture asserted that all ten AI CLIs were installed — true where it was
    /// generated, false on CI and in any fresh clone. The comment above used to
    /// claim determinism while that scan ran; a fixture is only machine-independent
    /// if every environment-derived field is pinned.
    #[test]
    fn golden_fixture_is_current() {
        let ws = seed_workspace();
        let mut dto = build_arena_dto(&fixture_snapshot(), ws.path());
        pin_env_fields(&mut dto);
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/fixtures/arena.json");
        let want = std::fs::read_to_string(&path)
            .expect("arena.json missing — regenerate with `cargo test regenerate_golden_fixture -- --ignored`");
        let got =
            serde_json::to_string_pretty(&serde_json::to_value(&dto).unwrap()).unwrap() + "\n";
        assert_eq!(
            want, got,
            "arena.json out of date — regenerate with `cargo test regenerate_golden_fixture -- --ignored`",
        );
    }

    /// Writes the committed golden fixture. `#[ignore]`d so a normal `cargo test` run
    /// never mutates the tree; run explicitly after an intentional DTO/fixture change:
    /// `cargo test regenerate_golden_fixture -- --ignored`.
    #[test]
    #[ignore = "writes the golden fixture; run explicitly to regenerate"]
    fn regenerate_golden_fixture() {
        let ws = seed_workspace();
        let mut dto = build_arena_dto(&fixture_snapshot(), ws.path());
        pin_env_fields(&mut dto);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/fixtures");
        std::fs::create_dir_all(&dir).unwrap();
        let next =
            serde_json::to_string_pretty(&serde_json::to_value(&dto).unwrap()).unwrap() + "\n";
        std::fs::write(dir.join("arena.json"), next).unwrap();
    }
}

/// The GUI's alert thresholds are DERIVED from drover's own policy, and the
/// derivation is asserted rather than described.
///
/// `DOWN_ALERT_MS`'s doc comment says 900 s is where the supervisor gives up:
/// `stale_after_s` plus `max_nudges_before_restart` nudges at
/// `nudge_cooldown_s` apart. Nothing enforced that — the sibling constant
/// `STALE_MS` has a test pinning it to `PolicyConfig::default`, this one did
/// not, and a future tune of the engine's defaults would have left the GUI
/// quietly asserting a number the engine no longer believes. Review caught the
/// asymmetry; this closes it.
#[cfg(test)]
mod alert_threshold_tests {
    use super::*;

    #[test]
    fn down_alert_is_the_engines_own_give_up_point_not_a_hardcoded_guess() {
        let p = drover::config::PolicyConfig::default();
        let respawn_floor_ms =
            (p.stale_after_s + p.max_nudges_before_restart * p.nudge_cooldown_s) * 1000;
        assert_eq!(
            DOWN_ALERT_MS, respawn_floor_ms,
            "DOWN must fire where drover stops nudging and starts respawning \
             ({respawn_floor_ms}ms), not at a number the GUI invented"
        );
    }

    /// The amber warn tracks the supervisor's nudge cadence for the same reason.
    #[test]
    fn the_idle_window_is_one_nudge_cooldown() {
        let p = drover::config::PolicyConfig::default();
        assert_eq!(
            IDLE_NUDGE_WINDOW_MS,
            p.nudge_cooldown_s * 1000,
            "past one cooldown the supervisor has itself declined to nudge \
             again, so there is nothing current to report"
        );
    }

    /// And the two tiers must not overlap or leave a hole.
    #[test]
    fn the_amber_window_ends_exactly_where_the_red_one_begins() {
        const { assert!(snapshot::STALE_MS < DOWN_ALERT_MS) };
        assert_eq!(
            snapshot::STALE_MS,
            drover::config::PolicyConfig::default().stale_after_s * 1000
        );
    }
}
