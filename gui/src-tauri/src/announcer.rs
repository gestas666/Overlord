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

use crate::dto::{AlertDto, ArenaDto};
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
fn alert_verb(kind: &str) -> &'static str {
    match kind {
        "down" => "Agent down",
        "bottleneck" => "Bottleneck",
        "lease" => "Lease expired",
        "loop" => "Loop guard",
        "idle" => "Herd idle",
        _ => "Alert",
    }
}

fn onset_key(a: &AlertDto) -> String {
    format!("{}:{}", a.agent, a.kind)
}

pub struct Announcer {
    /// Alert onset keys currently held (VOX-F03).
    onset: HashSet<String>,
    /// agent id → display name, refreshed from each snapshot's roster.
    names: HashMap<String, String>,
    /// agent id → active task title, refreshed from each snapshot's roster.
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
        // Release cleared conditions so a recurrence speaks again.
        self.onset.retain(|k| present.contains(k));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{AlertDto, ArenaDto};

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

    #[test]
    fn a_new_alert_is_eligible_once_and_re_fires_only_after_it_clears() {
        // VOX-F02/F03. AlertDto has no id and is recomputed every snapshot, so
        // without an onset key this would speak at watcher frequency (~40Hz).
        let mut a = Announcer::new();

        let first = a.observe_snapshot(&arena(vec![alert("coder-1", "lease", "warn")]));
        assert_eq!(first.len(), 1, "first appearance is eligible");
        assert_eq!(first[0].agent_id, "coder-1");
        assert_eq!(first[0].verb, "Lease expired");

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
    fn severity_and_head_are_carried_but_never_invented() {
        let mut a = Announcer::new();
        let out = a.observe_snapshot(&arena(vec![alert("worker-2", "down", "danger")]));
        assert_eq!(out[0].severity, "danger");
        assert_eq!(out[0].verb, "Agent down");
    }
}
