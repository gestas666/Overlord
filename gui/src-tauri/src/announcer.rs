//! VOX — the spoken announcer's decision layer (spec P3d §6).
//!
//! Pure and clock-injected: this module decides *what* would be said and *why*
//! something was not said. It performs no I/O — process spawning lives in
//! `main.rs` (Task 9) — so every rule below is unit-testable without a herd.
//!
//! Data honesty (VOX-N03): every field of a `Candidate` is copied from a DTO.
//! Nothing here invents urgency, counts, or severity language.
//!
//! Not yet wired into `main`, so the bin target sees every item here as
//! unused — the module-level allow keeps clippy honest until Task 9 spawns
//! `agent-voice` from it.
#![allow(dead_code)]

use crate::dto::{AlertDto, ArenaDto, FeedItemDto};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

/// Minimum gap between spoken utterances (VOX-F04).
pub const VOX_COOLDOWN_MS: u64 = 2500;
/// Hard ceiling on utterances per rolling minute (VOX-N09) — every `say` is a
/// paid ElevenLabs call, so a flapping alert must not run up a bill overnight.
pub const VOX_MAX_PER_MIN: usize = 12;
/// Task titles are truncated to this many words for speech (VOX-F05).
pub const VOX_TITLE_WORDS: usize = 8;

/// One thing that *could* be said, with every field DTO-derived.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub agent_id: String,
    pub agent_name: String,
    pub verb: String,
    pub task_title: Option<String>,
    pub severity: String,
}

/// Why an eligible event was not spoken. Each variant is a real branch — there
/// is no generic "skipped" (VOX-F08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suppress {
    Muted,
    OnsetDedupe,
    Coalesced,
    RateCeiling,
    Unavailable,
    Disabled,
}

impl Suppress {
    pub fn reason(self) -> &'static str {
        match self {
            Suppress::Muted => "muted",
            Suppress::OnsetDedupe => "already announced (onset dedupe)",
            Suppress::Coalesced => "cooldown coalesced",
            Suppress::RateCeiling => "rate ceiling reached",
            Suppress::Unavailable => "agent-voice unavailable",
            Suppress::Disabled => "agent-voice disabled",
        }
    }
}

/// Alert kind → spoken verb. Alerts are a *different* vocabulary from feed
/// kinds (`dto.rs::verb_of`), so they get their own explicit map rather than a
/// reuse that would silently mislabel.
///
/// Each value must stay consistent with what `dto.rs::alerts_of` actually
/// means for that kind (VOX-N03) — no invented urgency:
/// - `lease` fires while `left > 0` (dto.rs `LEASE_WARN_MS` guard), i.e. the
///   lease has *not* expired yet; its own `head` is "Lease expiring". The
///   real expiry is the separate `lease_expired` feed kind in
///   `dto.rs::verb_of`. Saying "expired" here would assert a false event and
///   collide with that real one once it fires.
/// - `idle` is raised per stale+nudged *agent* (`head`: "Agent idle"), not a
///   herd-wide condition — `ArenaDto.idle` is the herd's own, separate flag.
fn alert_verb(kind: &str) -> &'static str {
    match kind {
        "down" => "Agent down",
        "bottleneck" => "Bottleneck",
        "lease" => "Lease expiring",
        "loop" => "Loop guard",
        "idle" => "Agent idle",
        _ => "Alert",
    }
}

fn onset_key(a: &AlertDto) -> String {
    format!("{}:{}", a.agent, a.kind)
}

/// Feed kinds that earn speech (VOX-F02b / D2). Everything else — task_claim,
/// send, nudge, agent_join, task_review, heartbeat — is visible in the HUD and
/// deliberately silent.
pub const SPOKEN_KINDS: &[&str] = &["task_fail", "lease_expired", "loop_break"];

/// `verb_of` yells in caps for the chronicle ("LEASE EXPIRED"); speech wants
/// sentence case. One map, two presentations (VOX-N03).
fn sentence_case(verb: &str) -> String {
    let lower = verb.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub struct Announcer {
    /// Alert onset keys currently held (VOX-F03).
    onset: HashSet<String>,
    /// agent id → display name, refreshed from each snapshot's roster.
    names: HashMap<String, String>,
    /// agent id → active task title, refreshed from each snapshot's roster.
    /// LIMITATION: this is `AgentCardDto.task.title` — the agent's
    /// most-recently-updated claimed/review task — not necessarily the task
    /// a given alert is about. `lease`/`bottleneck` alerts are raised
    /// per-task and can name a different task on the same agent (the
    /// bottleneck alert exists precisely because an agent holds >=2 tasks).
    /// `AlertDto` carries no task id, so a precise match isn't possible
    /// without a DTO change. Tracked for Task 5's composer.
    tasks: HashMap<String, String>,
    /// Cooldown + rolling-minute bookkeeping (Task 7/8).
    pub(crate) last_spoke: Option<Instant>,
    pub(crate) minute: VecDeque<Instant>,
    /// Objective-complete edge latch (Task 5).
    pub(crate) objective_complete: bool,
    pub muted: bool,
}

impl Default for Announcer {
    fn default() -> Self {
        Self::new()
    }
}

impl Announcer {
    pub fn new() -> Self {
        Self {
            onset: HashSet::new(),
            names: HashMap::new(),
            tasks: HashMap::new(),
            last_spoke: None,
            minute: VecDeque::new(),
            objective_complete: false,
            muted: false,
        }
    }

    /// Forget all cross-snapshot state. Called on workspace change so no
    /// utterance survives it (VOX-F03).
    pub fn reset(&mut self) {
        self.onset.clear();
        self.names.clear();
        self.tasks.clear();
        self.minute.clear();
        self.last_spoke = None;
        self.objective_complete = false;
    }

    /// Display name for an agent id, falling back to the raw id (never blank).
    pub(crate) fn name_of(&self, id: &str) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    /// Refresh the roster caches the composer reads.
    fn absorb_roster(&mut self, arena: &ArenaDto) {
        self.names.clear();
        self.tasks.clear();
        for card in &arena.roster {
            self.names.insert(card.id.clone(), card.name.clone());
            if let Some(t) = &card.task {
                self.tasks.insert(card.id.clone(), t.title.clone());
            }
        }
    }

    /// Alert-onset detection (VOX-F02a/F03). A key is eligible the snapshot it
    /// appears and is released the snapshot it is gone.
    pub fn observe_snapshot(&mut self, arena: &ArenaDto) -> Vec<Candidate> {
        self.absorb_roster(arena);

        let present: HashSet<String> = arena.alerts.iter().map(onset_key).collect();
        let mut out = Vec::new();
        for a in &arena.alerts {
            let key = onset_key(a);
            if self.onset.insert(key) {
                out.push(Candidate {
                    agent_name: self.name_of(&a.agent),
                    agent_id: a.agent.clone(),
                    verb: alert_verb(&a.kind).to_string(),
                    task_title: self.tasks.get(&a.agent).cloned(),
                    severity: a.severity.clone(),
                });
            }
        }
        // Objective-complete edge (VOX-F02c). Latched: a board that stays
        // finished must not repeat. `total > 0` guards the empty board, which
        // is 0-of-0 and emphatically not a completed mission.
        let complete = arena.objective.total > 0 && arena.objective.done >= arena.objective.total;
        if complete && !self.objective_complete {
            let orch = arena
                .roster
                .iter()
                .find(|c| c.class == "orchestrator")
                .map(|c| (c.id.clone(), c.name.clone()));
            let (agent_id, agent_name) =
                orch.unwrap_or_else(|| (String::new(), "Herd".to_string()));
            out.push(Candidate {
                agent_id,
                agent_name,
                // Derived from the same chronicle map speech uses everywhere
                // else (VOX-N03), rather than an independently authored
                // literal that could silently drift from `verb_of`.
                verb: sentence_case(crate::dto::verb_of_public("task_done").0),
                task_title: None,
                severity: "ok".to_string(),
            });
        }
        self.objective_complete = complete;

        // Release cleared conditions so a recurrence speaks again.
        self.onset.retain(|k| present.contains(k));

        out
    }

    /// Allow-listed chronicle events (VOX-F02b). An event with no actor is
    /// skipped: D7's utterance shape requires a callsign.
    pub fn observe_events(&mut self, batch: &[FeedItemDto]) -> Vec<Candidate> {
        batch
            .iter()
            .filter(|e| SPOKEN_KINDS.contains(&e.kind.as_str()))
            .filter_map(|e| {
                let agent = e.agent.as_deref()?;
                Some(Candidate {
                    agent_name: self.name_of(agent),
                    agent_id: agent.to_string(),
                    verb: sentence_case(crate::dto::verb_of_public(&e.kind).0),
                    task_title: self.tasks.get(agent).cloned(),
                    severity: if e.kind == "task_fail" {
                        "danger".into()
                    } else {
                        "warn".into()
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{AlertDto, ArenaDto, FeedItemDto};

    /// Minimal ArenaDto carrying only what the announcer reads.
    fn arena(alerts: Vec<AlertDto>) -> ArenaDto {
        let mut a = crate::dto::test_support::empty_arena();
        a.alerts = alerts;
        a
    }

    fn alert(agent: &str, kind: &str, severity: &str) -> AlertDto {
        AlertDto {
            severity: severity.into(),
            agent: agent.into(),
            kind: kind.into(),
            head: format!("{agent} {kind}"),
            body: String::new(),
        }
    }

    /// Minimal `AgentCardDto`, optionally carrying an active task, for tests
    /// that need a non-empty roster (unlike `test_support::empty_arena()`,
    /// whose `roster: Vec::new()` leaves `agent_name`/`task_title` untested).
    fn card(id: &str, name: &str, task_title: Option<&str>) -> crate::dto::AgentCardDto {
        crate::dto::AgentCardDto {
            id: id.into(),
            name: name.into(),
            class: "worker".into(),
            emblem: String::new(),
            color: String::new(),
            group: String::new(),
            state: "DEPLOYED".into(),
            seen_ts: 0,
            seen_ago: String::new(),
            unread: 0,
            missions: 0,
            mission_unit: String::new(),
            level: 1,
            xp_pct: 0,
            branch: None,
            velocity_per_day: 0.0,
            contribution_pct: 0,
            tenure_ms: 0,
            task: task_title.map(|t| crate::dto::AgentTaskDto {
                id: "t-000001".into(),
                title: t.into(),
                status: "claimed".into(),
                lease_pct: None,
            }),
            comms: Vec::new(),
        }
    }

    #[test]
    fn a_new_alert_is_eligible_once_and_re_fires_only_after_it_clears() {
        // VOX-F02/F03. AlertDto has no id and is recomputed every snapshot, so
        // without an onset key this would speak at watcher frequency (~40Hz).
        let mut a = Announcer::new();

        let first = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert_eq!(first.len(), 1, "first appearance is eligible");
        assert_eq!(first[0].agent_id, "coder-1");
        // dto.rs `alerts_of` only raises `lease` while `left > 0` — the lease
        // has NOT expired (its own `head` is "Lease expiring"). "expired"
        // would assert an event that hasn't happened (VOX-N03).
        assert_eq!(first[0].verb, "Lease expiring");

        // Same alert still present on the next 40 snapshots → silence.
        for _ in 0..40 {
            let again = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
            assert!(again.is_empty(), "a persisting alert must not re-fire");
        }

        // Condition clears → key dropped.
        assert!(a.observe_snapshot(&arena(vec![])).is_empty());

        // Recurs → eligible again.
        let recur = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert_eq!(
            recur.len(),
            1,
            "a cleared-then-recurring alert speaks again"
        );
    }

    #[test]
    fn onset_keys_are_per_agent_and_per_kind() {
        let mut a = Announcer::new();
        let batch = vec![
            alert("coder-1", "lease", "warn"),
            alert("coder-1", "loop", "warn"),
            alert("worker-2", "lease", "warn"),
        ];
        assert_eq!(a.observe_snapshot(&arena(batch.clone())).len(), 3);
        assert!(a.observe_snapshot(&arena(batch)).is_empty());
    }

    #[test]
    fn onset_release_is_per_key_not_all_or_nothing() {
        // Every other onset test clears its whole batch at once, so a bug
        // that releases the ENTIRE onset set whenever any single key drops
        // (instead of only the keys actually absent from the new snapshot)
        // would still pass them all. This snapshot is genuinely mixed: one
        // alert clears, the other persists, so only the cleared one may
        // re-fire.
        let mut a = Announcer::new();
        let both = vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "down", "danger"),
        ];
        assert_eq!(a.observe_snapshot(&arena(both)).len(), 2, "both onset");

        // worker-2's alert clears; coder-1's persists in the same snapshot.
        let mixed = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert!(
            mixed.is_empty(),
            "the still-present alert must not re-fire just because a sibling cleared"
        );

        // Both recur: coder-1 never cleared so it must stay silent; worker-2
        // did clear so it is eligible again.
        let recur = a.observe_snapshot(&arena(vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "down", "danger"),
        ]));
        assert_eq!(
            recur.len(),
            1,
            "only the key that actually cleared may re-fire"
        );
        assert_eq!(recur[0].agent_id, "worker-2");
    }

    #[test]
    fn severity_and_verb_are_carried_but_never_invented() {
        // `Candidate` has no `head` field — only `severity` and `verb` are
        // carried from the `AlertDto`, so this asserts exactly those two.
        let mut a = Announcer::new();
        let out = a.observe_snapshot(&arena(vec![alert("worker-2", "down", "danger")]));
        assert_eq!(out[0].severity, "danger");
        assert_eq!(out[0].verb, "Agent down");
    }

    #[test]
    fn alert_verb_does_not_overstate_lease_or_idle_alerts() {
        // VOX-N03 regression: `lease` fires while time REMAINS (dto.rs
        // `alerts_of`, head "Lease expiring") and `idle` is raised per stale
        // agent (head "Agent idle"), never herd-wide. The spoken verb must
        // not claim a lease already expired, nor blame the whole herd for
        // one silent agent.
        let mut a = Announcer::new();
        let out = a.observe_snapshot(&arena(vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "idle", "warn"),
        ]));
        let by_agent: HashMap<&str, &str> = out
            .iter()
            .map(|c| (c.agent_id.as_str(), c.verb.as_str()))
            .collect();
        assert_eq!(by_agent["coder-1"], "Lease expiring");
        assert_ne!(by_agent["coder-1"], "Lease expired");
        assert_eq!(by_agent["worker-2"], "Agent idle");
        assert_ne!(by_agent["worker-2"], "Herd idle");
    }

    #[test]
    fn alert_verb_covers_every_kind_alerts_of_can_emit() {
        // dto.rs::alerts_of owns the kind vocabulary; nothing type-couples it
        // to this map. If a sixth kind were added there without a matching
        // arm here, the `_` fallback would silently degrade it to the bare
        // word "Alert" — this asserts the current five kinds all still have
        // a dedicated verb, so that regression would be caught here first.
        for kind in ["down", "bottleneck", "lease", "loop", "idle"] {
            assert_ne!(
                alert_verb(kind),
                "Alert",
                "kind {kind:?} fell through to the wildcard — alert_verb is out of sync with dto.rs::alerts_of"
            );
        }
    }

    #[test]
    fn alert_verb_fallback_is_the_deliberate_bare_word() {
        // Pins the wildcard arm's output so a future edit to it is a
        // conscious choice, not an untested drive-by.
        assert_eq!(alert_verb("some-future-kind"), "Alert");
    }

    #[test]
    fn roster_derived_fields_are_read_from_the_actual_roster() {
        // VOX-N03 regression: agent_name/task_title must come from the
        // roster's `name`/`task.title`, not swapped or discarded. Every prior
        // test used an empty roster, so `agent_name` was always the id
        // fallback and `task_title` was always `None` — a names/tasks
        // insertion swap in `absorb_roster` would have stayed green.
        let mut a = Announcer::new();
        let mut snapshot = arena(vec![alert("coder-1", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];

        let out = a.observe_snapshot(&snapshot);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_name, "Coder");
        assert_eq!(out[0].task_title, Some("Refactor the parser".to_string()));
    }

    #[test]
    fn agent_name_falls_back_to_id_when_agent_is_absent_from_the_roster() {
        let mut a = Announcer::new();
        let mut snapshot = arena(vec![alert("worker-9", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];

        let out = a.observe_snapshot(&snapshot);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_name, "worker-9");
        assert_eq!(out[0].task_title, None);
    }

    #[test]
    fn suppress_reason_is_a_distinct_branch_per_variant() {
        assert_eq!(Suppress::Muted.reason(), "muted");
        assert_eq!(
            Suppress::OnsetDedupe.reason(),
            "already announced (onset dedupe)"
        );
        assert_eq!(Suppress::Coalesced.reason(), "cooldown coalesced");
        assert_eq!(Suppress::RateCeiling.reason(), "rate ceiling reached");
        assert_eq!(Suppress::Unavailable.reason(), "agent-voice unavailable");
        assert_eq!(Suppress::Disabled.reason(), "agent-voice disabled");

        // The test's name promises distinctness (VOX-F08: "no generic
        // 'skipped'") — assert that property directly, not just the six
        // literals above, so a future copy-paste collision between two
        // variants (e.g. Coalesced's string reused for RateCeiling) fails on
        // the stated property rather than by accident of a literal mismatch.
        let reasons: std::collections::HashSet<&'static str> = [
            Suppress::Muted,
            Suppress::OnsetDedupe,
            Suppress::Coalesced,
            Suppress::RateCeiling,
            Suppress::Unavailable,
            Suppress::Disabled,
        ]
        .into_iter()
        .map(Suppress::reason)
        .collect();
        assert_eq!(
            reasons.len(),
            6,
            "every variant must have a distinct reason"
        );
    }

    #[test]
    fn reset_clears_onset_roster_and_rate_state_so_recurrence_speaks_again() {
        let mut a = Announcer::new();
        let mut snapshot = arena(vec![alert("coder-1", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];
        a.observe_snapshot(&snapshot);
        assert!(!a.onset.is_empty());
        assert!(!a.names.is_empty());
        assert!(!a.tasks.is_empty());

        a.reset();
        assert!(a.onset.is_empty());
        assert!(a.names.is_empty());
        assert!(a.tasks.is_empty());
        assert!(a.minute.is_empty());
        assert!(a.last_spoke.is_none());
        assert!(!a.objective_complete);

        // State was genuinely forgotten, not just the onset key: the same
        // alert is eligible again immediately, per VOX-F03.
        let out = a.observe_snapshot(&snapshot);
        assert_eq!(out.len(), 1);
    }

    fn feed(kind: &str, agent: Option<&str>) -> FeedItemDto {
        FeedItemDto {
            id: 1,
            ts: 0,
            ago: String::new(),
            kind: kind.into(),
            verb: crate::dto::verb_of_public(kind).0.into(),
            color_class: String::new(),
            agent: agent.map(str::to_string),
            detail: None,
        }
    }

    #[test]
    fn only_allow_listed_feed_kinds_are_eligible() {
        // VOX-F02b / D2: routine traffic is visible in the HUD, never spoken.
        let mut a = Announcer::new();
        for kind in ["task_fail", "lease_expired", "loop_break"] {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert_eq!(out.len(), 1, "{kind} should be eligible");
        }
        for kind in [
            "task_claim",
            "send",
            "nudge",
            "agent_join",
            "task_review",
            "heartbeat",
            "goal_set",
        ] {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert!(out.is_empty(), "{kind} must stay silent");
        }
    }

    #[test]
    fn a_feed_event_without_an_agent_is_not_spoken() {
        // Without an actor there is no callsign, and D7's shape requires one.
        let mut a = Announcer::new();
        assert!(a.observe_events(&[feed("task_fail", None)]).is_empty());
    }

    #[test]
    fn sentence_case_capitalizes_only_the_first_letter() {
        // Direct pin on the helper: `verb_of` yells in caps for the chronicle,
        // speech wants sentence case, and there was no test tying the two.
        assert_eq!(sentence_case("LEASE EXPIRED"), "Lease expired");
        assert_eq!(sentence_case("FAILED"), "Failed");
        assert_eq!(sentence_case("LOOP GUARD"), "Loop guard");
        assert_eq!(sentence_case(""), "");
    }

    #[test]
    fn observe_events_verb_comes_from_verb_of_not_a_second_map() {
        // T-06/VOX-N03: the spoken verb must be derived from dto::verb_of via
        // sentence_case — not an independently authored string — and severity
        // must distinguish task_fail (danger) from the two warn-level kinds.
        // Without this, mutating sentence_case to the identity function,
        // returning an empty verb, or inverting the danger/warn arms would
        // all leave every other announcer test green.
        let mut a = Announcer::new();
        let cases = [
            ("task_fail", "Failed", "danger"),
            ("lease_expired", "Lease expired", "warn"),
            ("loop_break", "Loop guard", "warn"),
        ];
        for (kind, expected_verb, expected_severity) in cases {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert_eq!(out.len(), 1, "{kind} should be eligible");
            assert_eq!(
                out[0].verb,
                sentence_case(crate::dto::verb_of_public(kind).0),
                "{kind} verb must equal sentence_case(verb_of(kind)), not a second map"
            );
            assert_eq!(out[0].verb, expected_verb, "{kind} verb literal drifted");
            assert_eq!(
                out[0].severity, expected_severity,
                "{kind} severity mismatched"
            );
        }
    }

    #[test]
    fn objective_complete_fires_once_on_the_edge_only() {
        // VOX-F02c. Latched so a stable completed board does not repeat.
        let mut a = Announcer::new();
        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 5;
        done.objective.total = 5;

        let first = a.observe_snapshot(&done);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].verb, "Mission complete");

        assert!(a.observe_snapshot(&done).is_empty(), "must not repeat");

        // New work arrives → latch releases; completing again speaks again.
        let mut more = crate::dto::test_support::empty_arena();
        more.objective.done = 5;
        more.objective.total = 9;
        assert!(a.observe_snapshot(&more).is_empty());
        let mut done2 = crate::dto::test_support::empty_arena();
        done2.objective.done = 9;
        done2.objective.total = 9;
        assert_eq!(a.observe_snapshot(&done2).len(), 1);
    }

    #[test]
    fn an_empty_board_is_never_complete() {
        // done==0 && total==0 must not read as "mission complete".
        let mut a = Announcer::new();
        assert!(a
            .observe_snapshot(&crate::dto::test_support::empty_arena())
            .is_empty());
    }

    #[test]
    fn objective_complete_is_attributed_to_the_orchestrator_when_present() {
        // Every other objective-complete test uses `empty_arena()`, whose
        // roster is empty, so only the ("", "Herd") fallback ever ran. This
        // pins the `class == "orchestrator"` branch: a typo in the predicate,
        // or switching to a different roster field, must fail here.
        let mut a = Announcer::new();
        let mut orch = card("orchestrator-1", "Overlord", None);
        orch.class = "orchestrator".into();

        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 1;
        done.objective.total = 1;
        done.roster = vec![orch];

        let out = a.observe_snapshot(&done);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_id, "orchestrator-1");
        assert_eq!(out[0].agent_name, "Overlord");
    }
}
