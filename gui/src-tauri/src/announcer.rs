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
use std::time::{Duration, Instant};

/// Minimum gap between spoken utterances (VOX-F04).
pub const VOX_COOLDOWN_MS: u64 = 2500;
/// Hard ceiling on utterances per rolling minute (VOX-N09) — every `say` is a
/// paid ElevenLabs call, so a flapping alert must not run up a bill overnight.
pub const VOX_MAX_PER_MIN: usize = 12;
/// Task titles are truncated to this many words for speech (VOX-F05).
pub const VOX_TITLE_WORDS: usize = 8;

/// Whether the external `agent-voice` backend can actually speak (VOX-N05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// Binary missing or failed to run — the string is the operator-facing reason.
    Unavailable(String),
    /// `agent-voice status` reports `enabled=false`. drover respects it and
    /// never flips it back — the central voice state is not ours to mutate.
    Disabled,
}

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

/// Trim a task title to `VOX_TITLE_WORDS` words on a word boundary. No
/// ellipsis: the operator hears a clause, not a punctuation artefact.
fn truncate_title(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    if words.len() <= VOX_TITLE_WORDS {
        words.join(" ")
    } else {
        words[..VOX_TITLE_WORDS].join(" ")
    }
}

/// Build the spoken line (spec D7 / VOX-F05):
///   `<Agent name>. <Verb>. <Task title>.`
/// The task clause is omitted entirely when there is no task. Task **ids** are
/// never spoken — they are base36 randoms (`src/util.rs::short_task_id`).
pub fn compose(c: &Candidate) -> String {
    let mut s = format!("{}. {}.", c.agent_name, c.verb);
    if let Some(title) = &c.task_title {
        let clause = truncate_title(title);
        if !clause.is_empty() {
            // A title may already end in '.', '!' or '?' — don't double up.
            let tail = clause.trim_end_matches(['.', '!', '?']);
            s.push(' ');
            s.push_str(tail);
            s.push('.');
        }
    }
    s
}

/// One decided event: what would be said, and whether it actually was.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub utterance: String,
    pub candidate: Candidate,
    pub suppressed: Option<Suppress>,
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
    /// without a DTO change. Tracked for a future composer task.
    ///
    /// `observe_events` (feed path, below) deliberately does NOT read this
    /// cache at all: `task_fail` requeues its task (`src/store.rs`) before
    /// logging the event, and the caller of `drover task fail` — logged as
    /// `agent` — is the reviewer, not the candidate; `lease_expired` logs
    /// only after `requeue_task` has already moved the expired task off this
    /// agent. In both cases the task the event is about is provably absent
    /// from this cache by the time the event is observed, so a hit here
    /// would name a different, unrelated task (VOX-N03). Fixing this for
    /// real requires threading `EventRecord.task_id` through `FeedItemDto`,
    /// which it does not currently carry.
    tasks: HashMap<String, String>,
    /// Cooldown + rolling-minute bookkeeping (Task 7/8).
    pub(crate) last_spoke: Option<Instant>,
    pub(crate) minute: VecDeque<Instant>,
    /// Objective-complete edge latch (Task 5).
    pub(crate) objective_complete: bool,
    pub muted: bool,
    pub availability: Availability,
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
            availability: Availability::Ready,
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
        //
        // `total` is `ArenaDto.objective.total`, which mirrors
        // `Store::task_counts().total` and sums EVERY status group,
        // including `cancelled`. A board with any cancelled task can
        // therefore never reach `done >= total` and stays silent even after
        // every non-cancelled task is done. This matches what the HUD's own
        // objective bar renders (same source field), so it is the
        // deliberate reading, not an oversight — pinned by
        // `objective_total_includes_cancelled_tasks_so_a_cancelled_task_blocks_mission_complete`.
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
                let (verb, color_class) = crate::dto::verb_of_public(&e.kind);
                Some(Candidate {
                    agent_name: self.name_of(agent),
                    agent_id: agent.to_string(),
                    verb: sentence_case(verb),
                    // Never the roster cache's task title here — see the
                    // LIMITATION comment on `tasks` above. For every
                    // SPOKEN_KINDS event the task it is about is provably
                    // not the roster's cached claimed/review task at
                    // observation time, so attaching one would speak a
                    // title unrelated to the event (VOX-N03).
                    task_title: None,
                    // Derived from the SAME per-kind map as `verb`
                    // (`verb_of`'s own color_class signal), not a second
                    // map keyed on `kind` (VOX-N03).
                    severity: if color_class == "v-red" {
                        "danger".into()
                    } else {
                        "warn".into()
                    },
                })
            })
            .collect()
    }

    /// Apply the speech gates to a batch of candidates (VOX-F04).
    ///
    /// At most ONE utterance leaves per call, and never inside the cooldown.
    /// The rest are marked `Coalesced` — logged, not dropped — and the spoken
    /// line carries a `(+N more)` tail so the count is audible, not silently
    /// swallowed. `now` is injected so the rules are testable without sleeping.
    pub fn gate(&mut self, cands: Vec<Candidate>, now: Instant) -> Vec<Verdict> {
        if cands.is_empty() {
            return Vec::new();
        }

        // Hard suppressors first. None of these touch the cooldown or the
        // rolling-minute window: a muted or offline stretch must not leave the
        // announcer cooling once it comes back.
        let hard = if self.muted {
            Some(Suppress::Muted)
        } else {
            match &self.availability {
                Availability::Unavailable(_) => Some(Suppress::Unavailable),
                Availability::Disabled => Some(Suppress::Disabled),
                Availability::Ready => None,
            }
        };
        if let Some(reason) = hard {
            return cands
                .into_iter()
                .map(|c| Verdict {
                    utterance: compose(&c),
                    candidate: c,
                    suppressed: Some(reason),
                })
                .collect();
        }

        // Rolling-minute ceiling (VOX-N09).
        while let Some(front) = self.minute.front() {
            if now.duration_since(*front) >= Duration::from_secs(60) {
                self.minute.pop_front();
            } else {
                break;
            }
        }
        if self.minute.len() >= VOX_MAX_PER_MIN {
            return cands
                .into_iter()
                .map(|c| Verdict {
                    utterance: compose(&c),
                    candidate: c,
                    suppressed: Some(Suppress::RateCeiling),
                })
                .collect();
        }

        let cooling = self
            .last_spoke
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(VOX_COOLDOWN_MS));

        let mut out: Vec<Verdict> = Vec::with_capacity(cands.len());
        let speak_idx = if cooling { None } else { Some(0usize) };
        let extra = cands.len().saturating_sub(1);

        for (i, c) in cands.into_iter().enumerate() {
            let spoken = speak_idx == Some(i);
            let mut utterance = compose(&c);
            if spoken && extra > 0 {
                utterance.push_str(&format!("  (+{extra} more)"));
            }
            out.push(Verdict {
                utterance,
                candidate: c,
                suppressed: if spoken {
                    None
                } else {
                    Some(Suppress::Coalesced)
                },
            });
        }

        if speak_idx.is_some() {
            self.last_spoke = Some(now);
            self.minute.push_back(now);
        }
        out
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
            // Severity must derive from verb_of's own color_class (the SAME
            // per-kind map `verb` was just derived from), not an
            // independent kind-keyed map that could drift out of sync.
            let want_severity = if crate::dto::verb_of_public(kind).1 == "v-red" {
                "danger"
            } else {
                "warn"
            };
            assert_eq!(
                out[0].severity, want_severity,
                "{kind} severity must derive from verb_of's color_class"
            );
        }
    }

    #[test]
    fn observe_events_never_attaches_a_roster_task_title_to_the_event() {
        // VOX-N03 regression: the roster cache (`tasks`, populated by
        // `absorb_roster` from `AgentCardDto.task`) only ever holds a
        // claimed/review task for the agent — never the task a SPOKEN_KINDS
        // feed event is actually about (`task_fail` requeues its task, and
        // logs the reviewer as `agent`, before the event is logged;
        // `lease_expired` logs only after the expired task is already
        // requeued off this agent). Attaching the cached title here would
        // speak a task unrelated to the event. See the LIMITATION comment
        // on `tasks`.
        let mut a = Announcer::new();
        let mut snapshot = crate::dto::test_support::empty_arena();
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];
        a.observe_snapshot(&snapshot);
        assert_eq!(
            a.tasks.get("coder-1").map(String::as_str),
            Some("Refactor the parser"),
            "precondition: the roster cache must actually hold an unrelated task"
        );

        for kind in ["task_fail", "lease_expired", "loop_break"] {
            let out = a.observe_events(&[feed(kind, Some("coder-1"))]);
            assert_eq!(out.len(), 1, "{kind} should be eligible");
            assert_eq!(
                out[0].task_title, None,
                "{kind} must not attach the roster's unrelated task title"
            );
        }
    }

    #[test]
    fn objective_total_includes_cancelled_tasks_so_a_cancelled_task_blocks_mission_complete() {
        // `total` is `ArenaDto.objective.total`, which mirrors
        // `Store::task_counts().total` and sums EVERY status group,
        // including `cancelled`. A board with 8 done + 1 cancelled is
        // done=8/total=9, so mission-complete must NOT fire even though
        // every non-cancelled task is finished. Pins the decision so a
        // future change to what `total` counts is deliberate, not silent.
        let mut a = Announcer::new();
        let mut board = crate::dto::test_support::empty_arena();
        board.objective.done = 8;
        board.objective.total = 9; // 8 done + 1 cancelled
        assert!(a.observe_snapshot(&board).is_empty());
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

    fn cand(name: &str, verb: &str, title: Option<&str>) -> Candidate {
        Candidate {
            agent_id: "x".into(),
            agent_name: name.into(),
            verb: verb.into(),
            task_title: title.map(str::to_string),
            severity: "warn".into(),
        }
    }

    #[test]
    fn compose_matches_d7_callsign_verb_task() {
        assert_eq!(
            compose(&cand("Coder", "Lease expired", Some("Refactor the parser"))),
            "Coder. Lease expired. Refactor the parser."
        );
    }

    #[test]
    fn the_task_clause_is_omitted_entirely_when_absent() {
        // Not "Coder. Loop guard. ." — the clause disappears.
        assert_eq!(
            compose(&cand("Coder", "Loop guard", None)),
            "Coder. Loop guard."
        );
    }

    #[test]
    fn long_titles_truncate_on_a_word_boundary_with_no_spoken_ellipsis() {
        let long =
            "Rewrite the entire authentication subsystem including token rotation and refresh";
        let said = compose(&cand("Worker", "Task failed", Some(long)));
        assert!(
            !said.contains('…') && !said.contains("..."),
            "no ellipsis is spoken: {said}"
        );
        let clause = said
            .trim_end_matches('.')
            .rsplit(". ")
            .next()
            .unwrap()
            .to_string();
        assert_eq!(clause.split_whitespace().count(), VOX_TITLE_WORDS);
        assert!(
            long.starts_with(&clause),
            "truncation must be a prefix: {clause}"
        );
    }

    #[test]
    fn a_title_that_already_ends_in_punctuation_does_not_double_up() {
        assert_eq!(
            compose(&cand("Coder", "Task failed", Some("Fix the parser."))),
            "Coder. Task failed. Fix the parser."
        );
    }

    #[test]
    fn task_ids_are_never_spoken() {
        // src/util.rs::short_task_id produces base36 randoms like t-a7x9k2 —
        // unintelligible aloud. Only the title is ever composed.
        let said = compose(&cand("Coder", "Lease expired", Some("Refactor the parser")));
        assert!(!said.contains("t-"), "an id leaked into speech: {said}");
    }

    #[test]
    fn a_burst_speaks_once_and_logs_every_event() {
        // VOX-F04: coalescing must never silently drop — the Voice Log is the
        // audit trail, so all four events appear, three marked coalesced.
        let mut a = Announcer::new();
        let now = Instant::now();
        let cands = vec![
            cand("Coder", "Lease expired", None),
            cand("Worker", "Agent down", None),
            cand("Overlord", "Loop guard", None),
            cand("Researcher", "Task failed", None),
        ];
        let out = a.gate(cands, now);

        assert_eq!(out.len(), 4, "every event is logged");
        assert_eq!(
            out.iter().filter(|v| v.suppressed.is_none()).count(),
            1,
            "exactly one is spoken"
        );
        assert_eq!(
            out.iter()
                .filter(|v| v.suppressed == Some(Suppress::Coalesced))
                .count(),
            3
        );
        let spoken = out.iter().find(|v| v.suppressed.is_none()).unwrap();
        assert!(
            spoken.utterance.contains("(+3 more)"),
            "the tail names the collapsed count: {}",
            spoken.utterance
        );
        assert!(spoken.utterance.starts_with("Coder."), "oldest wins");
    }

    #[test]
    fn a_second_utterance_inside_the_cooldown_is_coalesced() {
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let first = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert!(first[0].suppressed.is_none());

        let inside = t0 + Duration::from_millis(VOX_COOLDOWN_MS - 500);
        let second = a.gate(vec![cand("Worker", "Agent down", None)], inside);
        assert_eq!(second[0].suppressed, Some(Suppress::Coalesced));
    }

    #[test]
    fn after_the_cooldown_elapses_speech_resumes() {
        let mut a = Announcer::new();
        let t0 = Instant::now();
        a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 1);
        let out = a.gate(vec![cand("Worker", "Agent down", None)], after);
        assert!(out[0].suppressed.is_none(), "cooldown elapsed → speaks");
    }

    #[test]
    fn a_single_event_gets_no_more_tail() {
        let mut a = Announcer::new();
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert!(!out[0].utterance.contains("more"), "{}", out[0].utterance);
    }

    #[test]
    fn muting_suppresses_with_a_reason_and_speaks_nothing() {
        // VOX-F07: muted events are still logged — silence must be auditable.
        let mut a = Announcer::new();
        a.muted = true;
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].suppressed, Some(Suppress::Muted));
        assert_eq!(out[0].suppressed.unwrap().reason(), "muted");
    }

    #[test]
    fn muting_does_not_burn_the_cooldown() {
        // A muted stretch must not leave the announcer cooling when unmuted.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        a.muted = false;
        let out = a.gate(vec![cand("Worker", "Agent down", None)], t0);
        assert!(out[0].suppressed.is_none(), "unmuting speaks immediately");
    }

    #[test]
    fn an_unavailable_backend_suppresses_with_its_reason() {
        let mut a = Announcer::new();
        a.availability = Availability::Unavailable("not found".into());
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], Instant::now());
        assert_eq!(out[0].suppressed, Some(Suppress::Unavailable));

        a.availability = Availability::Disabled;
        let out = a.gate(vec![cand("Coder", "Loop guard", None)], Instant::now());
        assert_eq!(out[0].suppressed, Some(Suppress::Disabled));
    }

    #[test]
    fn the_rolling_minute_ceiling_stops_a_runaway_bill() {
        // VOX-N09: every say is a paid ElevenLabs call. A flapping alert on an
        // unattended overnight herd must not spend without bound.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let mut spoken = 0;
        for i in 0..(VOX_MAX_PER_MIN + 6) {
            // step past the cooldown each time so only the ceiling can bite
            let t = t0 + Duration::from_millis((VOX_COOLDOWN_MS + 10) * (i as u64 + 1));
            let out = a.gate(vec![cand("Coder", "Lease expired", None)], t);
            match out[0].suppressed {
                None => spoken += 1,
                Some(s) => assert_eq!(s, Suppress::RateCeiling),
            }
        }
        assert_eq!(spoken, VOX_MAX_PER_MIN);

        // The window rolls: a minute later speech resumes.
        let later = t0
            + Duration::from_secs(60)
            + Duration::from_millis((VOX_COOLDOWN_MS + 10) * (VOX_MAX_PER_MIN as u64 + 7));
        let out = a.gate(vec![cand("Coder", "Lease expired", None)], later);
        assert!(out[0].suppressed.is_none(), "the rolling window released");
    }
}
