//! One consistent read of the herd per refresh — the shared read-model.
//! Lifted out of the TUI in P3a so the GUI (a second DB reader) renders the
//! same snapshot; both re-query only when `PRAGMA data_version` moves.
//! Presence thresholds, palette hex values, and event severity live here so
//! every surface (TUI, GUI, OTLP export) derives them from one place.

use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::personas::Persona;
use crate::store::{AgentRecord, EventRecord, MessageRecord, Store, TaskCounts, TaskRecord};
use crate::util::now_ms;

/// Silence below this is a live agent (pulsing dot).
pub const FRESH_MS: i64 = 15_000;
/// Silence below this is stale (hollow dot); beyond it, dead.
///
/// Kept in lockstep with [`crate::config::PolicyConfig::default`]'s
/// `stale_after_s` (300s): E2E-01-10 showed that 120s paints working agents
/// as DOWN / AGENT DOWN while the supervisor correctly stays quiet. One clock
/// for "silence that is still normal" — presence and nudges agree.
pub const STALE_MS: i64 = 300_000;

#[derive(Serialize)]
pub struct Snapshot {
    pub now: i64,
    pub goal: Option<String>,
    pub goal_mode: String,
    pub goal_set_at: i64,
    pub goal_done_at: Option<i64>,
    pub goal_summary: Option<String>,
    pub agents: Vec<AgentRecord>,
    pub unread: HashMap<String, i64>,
    pub tasks: Vec<TaskRecord>,
    pub counts: TaskCounts,
    pub throughput: Vec<u64>,
    pub messages: Vec<MessageRecord>,
    pub events: Vec<EventRecord>,
    pub done_by_agent: HashMap<String, i64>,
    pub avg_delivery_ms: Option<f64>,
    pub personas: BTreeMap<String, Persona>,
    /// Un-cleared dispatch gates (required|held) for the GUI tray (P4c, DSURF-F01).
    pub gates: Vec<crate::store::GatePending>,
    /// Open operator questions for the clarification tray (P4d).
    pub questions: Vec<crate::store::QuestionRecord>,
    /// Task-dependency edges as (dependent_id, prereq_id) for the ObjectiveBoard
    /// DAG (P4e). Degrade-to-empty on a store error or a legacy table-less db.
    pub dep_edges: Vec<(String, String)>,
    /// Resolved dispatch mode + the tier that answered (P4c, DSURF-F02).
    pub dispatch_mode: String,
    pub dispatch_mode_source: String,
}

impl Snapshot {
    pub fn load(store: &Store, workspace: &Path) -> Result<Self> {
        let goal_done_at = store
            .get_meta("goal_done_at")?
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v > 0);
        let (dispatch_mode, dispatch_mode_source) = {
            let (m, src) = crate::herd::resolve_dispatch_mode(store, workspace);
            (m, src.label().to_string())
        };
        Ok(Self {
            now: now_ms(),
            goal: store.goal()?,
            goal_mode: store.goal_mode()?,
            goal_set_at: store
                .get_meta("goal_set_at")?
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            goal_done_at,
            goal_summary: store.get_meta("goal_summary")?,
            agents: store.list_agents(false)?,
            unread: store.unread_counts()?.into_iter().collect(),
            tasks: store.list_tasks(None, None)?,
            counts: store.task_counts()?,
            throughput: store.throughput(2_000, 60)?,
            messages: store.recent_messages(200)?,
            events: store.recent_events(40)?,
            done_by_agent: store.completed_by_agent()?.into_iter().collect(),
            avg_delivery_ms: store.avg_delivery_ms()?,
            personas: crate::personas::load(workspace),
            // DSURF-N05: degrade to empty on a store error, never fail the whole
            // snapshot build — parity with dispatch_mode's `.ok()` resilience.
            gates: store.open_gates().unwrap_or_default(),
            // Degrade to empty on a store error, never fail the snapshot (DSURF-N05).
            questions: store.open_questions().unwrap_or_default(),
            // P4e: empty on a store error OR a legacy db with no task_deps table.
            dep_edges: store.all_task_deps().unwrap_or_default(),
            dispatch_mode,
            dispatch_mode_source,
        })
    }

    pub fn role_of(&self, agent_id: &str) -> String {
        self.agents
            .iter()
            .find(|a| a.id == agent_id)
            .map(|a| a.role.clone())
            .unwrap_or_else(|| "?".to_string())
    }

    pub fn persona_of(&self, role: &str) -> String {
        crate::personas::resolve_name(&self.personas, role)
    }
}

/// Presence bucket for an agent: the TUI roster's 15s/300s silence thresholds.
pub fn presence(last_seen: Option<i64>, joined_at: i64, now: i64) -> &'static str {
    let seen = last_seen.unwrap_or(joined_at);
    let silent = now - seen;
    if silent < FRESH_MS {
        "fresh"
    } else if silent < STALE_MS {
        "stale"
    } else {
        "dead"
    }
}

/// FNV-1a shade index for non-fixed roles — the single source the TUI's
/// `theme::agent_color` and the GUI's hex palette both use.
pub fn worker_shade_index(id: &str) -> usize {
    let mut hash: u32 = 2166136261;
    for b in id.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    (hash as usize) % WORKER_SHADE_HEX.len()
}

const WORKER_SHADE_HEX: &[&str] = &["#22D3EE", "#60A5FA", "#2DD4BF", "#7DD3FC", "#38BDF8"];

/// Stable role/agent color as a CSS hex — mirrors `tui::theme::agent_color`.
pub fn agent_hex(id: &str, role: &str) -> &'static str {
    match crate::roles::canonical_role(role) {
        "orchestrator" => "#F59E0B",
        "reviewer" => "#E879F9",
        "drover" => "#4ADE80",
        _ => WORKER_SHADE_HEX[worker_shade_index(id)],
    }
}

/// Task-status color as a CSS hex — mirrors `tui::theme::status_color`.
pub fn status_hex(status: &str) -> &'static str {
    match status {
        "queued" => "#94A3B8",
        "claimed" => "#22D3EE",
        "review" => "#E879F9",
        "done" => "#4ADE80",
        _ => "#475569",
    }
}

/// (severityNumber, severityText) per spec OBS-F03 — shared by the OTLP
/// exporter and the GUI feed tinting. P4b-2 adds the dispatch/gate kinds.
pub fn event_severity(kind: &str) -> (i64, &'static str) {
    match kind {
        // The spend ceiling firing is an ERROR, not a warning, and not because
        // anything malfunctioned: it means the herd was stopped mid-mission with
        // work unfinished, by a rule rather than by a person. It is the loudest
        // thing that can appear in a chronicle nobody was watching, which is
        // precisely the chronicle it appears in.
        "task_fail" | "dispatch_parked" | "herd_deadline_stop" => (17, "ERROR"),
        "loop_break" | "lease_expired" | "dispatch_reclaim" | "gate_pending" | "gate_held"
        | "dispatch_strand" | "question_asked" => (13, "WARN"),
        _ => (9, "INFO"),
    }
}

/// Chronicle kind → (verb, CSS color-class) — the single source the GUI
/// chronicle (`dto::verb_of`) derives the P4b-2 dispatch labels from, so a
/// `task_dispatch`/`gate_*`/`dispatch_*` event renders with a real verb rather
/// than the dim `PULSE` fallback. Additive (the P3b/P4a chronicle pattern);
/// unknown kinds keep the PULSE default that `verb_of` used to hardcode.
pub fn event_label(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "task_dispatch" => ("DISPATCHED", "v-cyan"),
        "dispatch_reclaim" => ("RECLAIMED", "v-amber"),
        // P7: the same row move, but caused by a departure the operator asked
        // for — cyan (routine) rather than amber (anomaly). Severity follows the
        // default INFO arm above for the same reason.
        "task_reclaim" => ("RELEASED", "v-cyan"),
        "gate_pending" => ("GATE PENDING", "v-amber"),
        "gate_approved" => ("GATE OPEN", "v-green"),
        "gate_held" => ("GATE HELD", "v-amber"),
        "dispatch_strand" => ("STRANDED", "v-amber"),
        "dispatch_parked" => ("PARKED", "v-red"),
        "question_asked" => ("QUESTION", "v-amber"),
        "question_answered" => ("ANSWERED", "v-green"),
        // P8: the third state of the question lifecycle, and the only one whose
        // outcome is that NOTHING was delivered — amber like the ask, never the
        // green `ANSWERED` reads as. Without an arm it dimmed to `PULSE` while
        // both its siblings had verbs, so the one question outcome an operator
        // most needs to see was the quietest thing on the chronicle.
        "question_closed" => ("QUESTION CLOSED", "v-amber"),
        // E2E-01-8: the fourth, and the only one where a TIMER decided rather
        // than a person — the whole reason `Store::default_question` logs its
        // own kind instead of reusing `question_answered`. Amber, never green:
        // an operator scanning the chronicle has to be able to pick out every
        // decision that was made in their absence, because those are exactly
        // the ones worth revisiting. It shipped without an arm and dimmed to
        // `PULSE`, which is the `question_closed` defect above, one release on.
        "question_defaulted" => ("DEFAULTED", "v-amber"),
        // The operator arming, re-arming or clearing the ceiling. Cyan: it is a
        // deliberate act, not an anomaly — unlike `herd_deadline_stop` below,
        // which is the clock firing. Labelled in the SAME commit that
        // introduces the kind, because `question_closed`, then
        // `question_defaulted`, each shipped without one and rendered as the
        // dim anonymous PULSE.
        "herd_deadline_set" => ("CEILING", "v-cyan"),
        // The hard spend ceiling. Red, and given an arm in the same commit that
        // introduced the kind — `question_closed` and then `question_defaulted`
        // each shipped without one and dimmed to `PULSE`, so the one event
        // explaining why a whole herd stopped would have been the quietest row
        // on the board, three releases running.
        "herd_deadline_stop" => ("HARD STOP", "v-red"),
        "task_unblocked" => ("UNBLOCKED", "v-green"),
        "task_blocked" => ("BLOCKED", "v-amber"),
        "task_dep_removed" => ("EDGE −", "v-cyan"),
        _ => ("PULSE", "v-dim"),
    }
}

/// XP granted per completed mission (a real integer count, spec §7).
pub const XP_PER_MISSION: i64 = 100;

/// Cumulative XP required to *reach* level `L` (quadratic curve).
fn xp_at(level: i64) -> i64 {
    let l = (level - 1).max(0);
    XP_PER_MISSION * l * l
}

/// Level from missions: `1 + floor(sqrt(missions))` (spec §7, honest — no
/// hand-authored levels; the mockup's L12 is illustrative only).
pub fn level_of(missions: i64) -> i64 {
    let m = missions.max(0) as f64;
    1 + m.sqrt().floor() as i64
}

/// Percent progress into the current level (integer / truncating math so the
/// spec's worked examples hold: 3 missions → 66, not 67).
pub fn xp_pct(missions: i64) -> i64 {
    let m = missions.max(0);
    let level = level_of(m);
    let total = XP_PER_MISSION * m;
    let floor = xp_at(level);
    let span = xp_at(level + 1) - floor;
    if span <= 0 {
        return 0;
    }
    (100 * (total - floor) / span).clamp(0, 100)
}

/// Rarity tier from the loadout model (spec §7 / D12): (tier, pips, sub).
pub fn model_tier(model: Option<&str>) -> (&'static str, u8, &'static str) {
    match model {
        Some("opus") => ("APEX", 3, "Legendary"),
        Some("sonnet") => ("ELITE", 2, "Epic"),
        Some("haiku") => ("SCOUT", 1, "Rare"),
        _ => ("STANDARD", 0, "Standard"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_thresholds_match_the_tui() {
        let now = 1_000_000;
        assert_eq!(presence(Some(now - 14_999), 0, now), "fresh");
        assert_eq!(presence(Some(now - 15_000), 0, now), "stale");
        assert_eq!(presence(Some(now - 299_999), 0, now), "stale");
        assert_eq!(presence(Some(now - 300_000), 0, now), "dead");
        // Locked to the supervisor's staleness window so presence and nudges
        // share one "silence that is still normal" number (E2E-01-10).
        assert_eq!(
            STALE_MS,
            crate::config::PolicyConfig::default().stale_after_s * 1000
        );
        // No last_seen → joined_at is the reference, exactly like the TUI roster.
        assert_eq!(presence(None, now - 5_000, now), "fresh");
    }

    #[test]
    fn hex_palette_matches_theme_rgb() {
        assert_eq!(agent_hex("any", "orchestrator"), "#F59E0B");
        assert_eq!(agent_hex("any", "manager"), "#F59E0B"); // alias → canonical
        assert_eq!(agent_hex("any", "reviewer"), "#E879F9");
        assert_eq!(agent_hex("any", "drover"), "#4ADE80");
        let shades = ["#22D3EE", "#60A5FA", "#2DD4BF", "#7DD3FC", "#38BDF8"];
        assert_eq!(
            agent_hex("worker-1", "worker"),
            shades[worker_shade_index("worker-1")]
        );
        assert_eq!(status_hex("queued"), "#94A3B8");
        assert_eq!(status_hex("claimed"), "#22D3EE");
        assert_eq!(status_hex("review"), "#E879F9");
        assert_eq!(status_hex("done"), "#4ADE80");
        assert_eq!(status_hex("cancelled"), "#475569");
    }

    #[test]
    fn severity_is_the_p2_map() {
        assert_eq!(event_severity("task_fail"), (17, "ERROR"));
        assert_eq!(event_severity("loop_break"), (13, "WARN"));
        assert_eq!(event_severity("lease_expired"), (13, "WARN"));
        assert_eq!(event_severity("send"), (9, "INFO"));
    }

    /// P7 gives a departing agent's pool-return its own kind rather than reusing
    /// `dispatch_reclaim`. A `drover leave` — and after P7 a `drover down` over
    /// a whole herd — is a deliberate operator action, so it must not export at
    /// the WARN tier: a four-agent stop would otherwise emit four warnings for
    /// the most normal thing an operator can do. `dispatch_reclaim` stays WARN
    /// because a lease expiry really is an anomaly.
    #[test]
    fn a_departure_reclaim_is_info_not_a_warning() {
        assert_eq!(event_severity("task_reclaim"), (9, "INFO"));
        assert_eq!(event_severity("dispatch_reclaim"), (13, "WARN"));
        // …but it is still a real chronicle line, not the dim PULSE fallback.
        assert_ne!(event_label("task_reclaim"), ("PULSE", "v-dim"));
    }

    #[test]
    fn dispatch_events_get_a_label_and_severity_not_the_default() {
        // The 7 P4b-2 kinds must NOT fall through to the dim PULSE default — this
        // is the guard for the `_ => ("PULSE","v-dim")` chronicle fallthrough.
        for kind in [
            "task_dispatch",
            "dispatch_reclaim",
            "gate_pending",
            "gate_approved",
            "gate_held",
            "dispatch_strand",
            "dispatch_parked",
        ] {
            assert_ne!(event_label(kind), ("PULSE", "v-dim"), "{kind} fell through");
        }
        // Explicit pins for the two the plan calls out.
        assert_eq!(event_label("task_dispatch"), ("DISPATCHED", "v-cyan"));
        assert_eq!(event_label("gate_pending"), ("GATE PENDING", "v-amber"));
        // A genuinely unknown kind still dims to PULSE.
        assert_eq!(event_label("heartbeat"), ("PULSE", "v-dim"));

        // Severity mapping (the OTLP export tier) is likewise additive + non-default.
        assert_eq!(event_severity("dispatch_parked"), (17, "ERROR"));
        assert_eq!(event_severity("gate_pending"), (13, "WARN"));
        assert_eq!(event_severity("task_dispatch"), (9, "INFO"));
    }

    #[test]
    fn snapshot_serializes_with_goal_mode() {
        let dir = std::env::temp_dir().join(format!("drover-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        store
            .register_agent_unique("worker-1", Some("worker"), None, None)
            .unwrap();
        let snap = Snapshot::load(&store, &dir).unwrap();
        let json = serde_json::to_value(&snap).unwrap();
        assert_eq!(json["goal_mode"], "create");
        assert_eq!(json["agents"][0]["id"], "worker-1");
    }

    #[test]
    fn snapshot_carries_open_gates_and_dispatch_mode() {
        let dir = std::env::temp_dir().join(format!("drover-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        let t = store
            .create_task("orchestrator", "w1", "deploy", "b", 1)
            .unwrap();
        store.set_gate(&t, "required").unwrap();
        store
            .set_meta(crate::herd::META_DISPATCH_MODE, "gated")
            .unwrap();

        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.gates.len(), 1);
        assert_eq!(snap.gates[0].state, "required");
        assert_eq!(snap.gates[0].task.id, t);
        assert_eq!(snap.dispatch_mode, "gated");
        assert_eq!(snap.dispatch_mode_source, "run override");
    }

    #[test]
    fn level_and_xp_follow_the_quadratic_curve() {
        // Pinned worked examples from the spec (integer / truncating math).
        for (m, lvl, xp) in [(0, 1, 0), (1, 2, 0), (3, 2, 66), (4, 3, 0), (6, 3, 40)] {
            assert_eq!(level_of(m), lvl, "level({m})");
            assert_eq!(xp_pct(m), xp, "xp_pct({m})");
        }
        // Monotonic, bounded, and nothing hardcoded to the mock's illustrative L12.
        assert!((0..=100).contains(&xp_pct(999)));
        assert_eq!(level_of(6), 3); // NOT 12 — the mockup value is illustrative only
    }

    #[test]
    fn model_tier_maps_rarity() {
        assert_eq!(model_tier(Some("opus")), ("APEX", 3, "Legendary"));
        assert_eq!(model_tier(Some("sonnet")), ("ELITE", 2, "Epic"));
        assert_eq!(model_tier(Some("haiku")), ("SCOUT", 1, "Rare"));
        assert_eq!(model_tier(None), ("STANDARD", 0, "Standard"));
        assert_eq!(model_tier(Some("gpt-9")), ("STANDARD", 0, "Standard"));
    }

    #[test]
    fn snapshot_carries_open_questions() {
        let dir = std::env::temp_dir().join(format!("drover-snapq-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("herd.db")).unwrap();
        store
            .register_agent_unique(crate::herd::SUPERVISOR_ID, Some("drover"), None, None)
            .unwrap();
        store
            .register_agent_unique("orch", Some("orchestrator"), None, None)
            .unwrap();
        store
            .insert_question("orch", Some("it-1"), "q?", Some("d"))
            .unwrap();
        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.questions.len(), 1);
        assert_eq!(snap.questions[0].default_answer.as_deref(), Some("d"));
    }

    #[test]
    fn snapshot_carries_dep_edges() {
        let dir = std::env::temp_dir().join(format!("drover-snapdep-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".drover")).unwrap();
        let store = crate::store::Store::open(&dir.join(".drover").join("herd.db")).unwrap();
        store
            .register_agent_unique("orchestrator", Some("orchestrator"), None, None)
            .unwrap();
        store
            .register_agent_unique("w1", Some("worker"), None, None)
            .unwrap();
        let a = store
            .create_task("orchestrator", "w1", "a", "b", 1)
            .unwrap();
        let b = store
            .create_task_with_deps("orchestrator", "w1", "b", "b", 1, std::slice::from_ref(&a))
            .unwrap();

        let snap = Snapshot::load(&store, &dir).unwrap();
        assert_eq!(snap.dep_edges, vec![(b, a)]); // (dependent, prereq)
    }

    #[test]
    fn task_unblocked_gets_a_chronicle_label_not_pulse() {
        assert_eq!(event_label("task_unblocked"), ("UNBLOCKED", "v-green"));
    }

    /// The lifecycle's third and fourth verbs. `question_asked` and
    /// `question_answered` had labels; `question_closed` fell through to the dim
    /// `PULSE` default, so the chronicle rendered a retirement that delivered
    /// nothing as noise. `question_defaulted` then shipped with the same gap one
    /// release later — a green suite cannot see a missing match arm, so the
    /// enumeration is asserted here explicitly rather than inferred.
    /// `gui/src-tauri/src/dto.rs:verb_of` inherits this through its `_` arm.
    #[test]
    fn every_question_outcome_gets_a_chronicle_label_not_pulse() {
        assert_eq!(
            event_label("question_closed"),
            ("QUESTION CLOSED", "v-amber")
        );
        assert_eq!(event_label("question_defaulted"), ("DEFAULTED", "v-amber"));
        // Never green: in neither case did a person answer, and the color is
        // what the VOX severity map and the chronicle tint both read.
        for kind in ["question_closed", "question_defaulted"] {
            assert_ne!(event_label(kind).1, "v-green", "{kind}");
            assert_ne!(event_label(kind), ("PULSE", "v-dim"), "{kind}");
        }
    }

    /// The hard spend ceiling. This is the row that explains why a whole herd
    /// stopped, written into a chronicle whose defining property is that nobody
    /// was watching it happen — so it must be the loudest thing there, not the
    /// dimmest. Pinned on both maps because they are separate matches and the
    /// last two event kinds added here each got one and not the other.
    /// Arming a ceiling is an operator decision and must be findable in the
    /// chronicle — the run that motivated the verb had its ceiling extended by
    /// hand, and nothing recorded that it had happened.
    #[test]
    fn arming_the_ceiling_is_a_named_row_not_a_pulse() {
        assert_eq!(event_label("herd_deadline_set"), ("CEILING", "v-cyan"));
        assert_ne!(event_label("herd_deadline_set"), ("PULSE", "v-dim"));
        // INFO: a person chose this. Only the clock FIRING is an error.
        assert_eq!(event_severity("herd_deadline_set"), (9, "INFO"));
        assert_eq!(event_severity("herd_deadline_stop"), (17, "ERROR"));
    }

    #[test]
    fn the_hard_spend_stop_is_the_loudest_row_not_the_quietest() {
        assert_eq!(event_label("herd_deadline_stop"), ("HARD STOP", "v-red"));
        assert_ne!(event_label("herd_deadline_stop"), ("PULSE", "v-dim"));
        assert_eq!(event_severity("herd_deadline_stop"), (17, "ERROR"));
    }

    #[test]
    fn task_block_edits_get_distinct_chronicle_labels() {
        assert_eq!(event_label("task_blocked"), ("BLOCKED", "v-amber"));
        assert_eq!(event_label("task_dep_removed"), ("EDGE −", "v-cyan"));
        // Never the PULSE fallback (would read as noise, not an operator edit).
        assert_ne!(event_label("task_blocked").1, "v-dim");
        assert_ne!(event_label("task_dep_removed").1, "v-dim");
    }
}
