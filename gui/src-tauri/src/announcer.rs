//! VOX — the spoken announcer's decision layer (spec P3d §6).
//!
//! Pure and clock-injected: this module decides *what* would be said and *why*
//! something was not said. It performs no I/O — process spawning lives in
//! `main.rs` (Task 9) — so every rule below is unit-testable without a herd.
//!
//! Data honesty (VOX-N03): every field of a `Candidate` is copied from a DTO.
//! Nothing here invents urgency, counts, or severity language.

use crate::dto::{AlertDto, ArenaDto, FeedItemDto};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Minimum gap between spoken utterances (VOX-F04).
pub const VOX_COOLDOWN_MS: u64 = 2500;
/// Hard ceiling on utterances per rolling minute (VOX-N09) — every `say` is a
/// paid ElevenLabs call, so a flapping alert must not run up a bill overnight.
pub const VOX_MAX_PER_MIN: usize = 12;
/// Task titles are truncated to this many words for speech (VOX-F05).
pub const VOX_TITLE_WORDS: usize = 8;
/// Minimum continuous absence before a cleared alert onset actually releases
/// (VOX-F03 hysteresis). Must comfortably exceed the agent heartbeat cadence
/// (`src/watch.rs::HEARTBEAT_INTERVAL` = 30s), so a condition that blips off
/// for a tick is not re-announced as a fresh occurrence every ~30s forever.
///
/// ⚠ The original justification here described `idle`/`down` as keyed off
/// `snapshot::presence` with a `stale` boundary at `FRESH_MS` = 15s, which is
/// what made a healthy agent cross the threshold and back once per heartbeat.
/// That mechanism is GONE: `dto.rs::alerts_of` no longer calls `presence` for
/// either alert, and both are now bounded on silence the supervisor itself
/// acts on (`DOWN_ALERT_MS`, `IDLE_NUDGE_WINDOW_MS`), which flap far less.
/// The hysteresis is kept anyway — it is cheap, and it still guards the
/// remaining alert kinds (`lease`, `bottleneck`, `loop`), whose underlying
/// conditions do come and go between ticks.
pub const VOX_ONSET_HYSTERESIS_MS: u64 = 45_000;
/// Hard ceiling on the backlog (Critical review finding): `pending` used to
/// grow without bound across an arbitrarily long muted/offline/disabled
/// stretch — unbounded process memory, and once the gate lifted, the WHOLE
/// backlog replayed at up to `VOX_MAX_PER_MIN` paid ElevenLabs calls per
/// minute, narrating events that could be hours stale. Bounding it caps
/// both: the worst-case replay is now at most `VOX_PENDING_CAP /
/// VOX_MAX_PER_MIN` minutes, not unbounded. Oldest entries are evicted
/// first (see `Announcer::enqueue_pending`) so a returning operator hears
/// the freshest standing conditions, not the stalest.
pub const VOX_PENDING_CAP: usize = 50;
/// Staleness ceiling on the backlog (operator decision, layered on top of
/// `VOX_PENDING_CAP`): the cap alone still bounded a long muted/offline/
/// centrally-disabled stretch to `VOX_PENDING_CAP / VOX_MAX_PER_MIN`
/// minutes of replay — still enough to narrate events hours stale as paid
/// ElevenLabs calls the moment the gate lifted. A queued candidate older
/// than this TTL is discarded rather than spoken (`Announcer::gate`'s
/// expiry step, applied before a pop and before the `(+N more)` tail is
/// counted) — silently, exactly like a cap eviction, because it was already
/// reported once as a `Suppress`-annotated `Verdict` at the call site that
/// queued it. The backlog still does its real job — surviving a
/// `VOX_COOLDOWN_MS` coalesce or a brief outage — it just never narrates
/// the past. Nothing important is lost: a genuinely standing condition
/// re-arms on its own through onset hysteresis (`VOX_ONSET_HYSTERESIS_MS`)
/// the next time it's actually observed.
pub const VOX_PENDING_TTL_MS: u64 = 60_000;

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
    Coalesced,
    RateCeiling,
    Unavailable,
    Disabled,
    /// A previous verdict is still speaking — the `agent-voice say` child
    /// process it was handed to has not exited yet (see `Announcer::speaking`
    /// / `speech_finished`). Distinct from `Coalesced`: `Coalesced` means
    /// "inside the fixed `VOX_COOLDOWN_MS` window"; `Speaking` means "the
    /// cooldown clock has already elapsed but the actual child process has
    /// not" — ElevenLabs synthesis + `afplay` routinely outlasts the 2.5s
    /// cooldown, so the two are NOT interchangeable (Important review
    /// finding: no in-flight guard let overlapping `agent-voice say`
    /// processes start once the cooldown timer alone ran out).
    Speaking,
}

impl Suppress {
    pub fn reason(self) -> &'static str {
        match self {
            Suppress::Muted => "muted",
            Suppress::Coalesced => "cooldown coalesced",
            Suppress::RateCeiling => "rate ceiling reached",
            Suppress::Unavailable => "agent-voice unavailable",
            Suppress::Disabled => "agent-voice disabled",
            Suppress::Speaking => "previous utterance still playing",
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
///
/// The callsign clause is likewise omitted entirely when `agent_name` is
/// empty (MUST-FIX 2, whole-branch review): the objective-complete
/// candidate resolves an empty callsign when the roster has no
/// `orchestrator`-class agent (see `observe_snapshot`'s fallback, which
/// deliberately does NOT invent a herd-wide name — VOX-N03) — composing it
/// unconditionally produced a malformed leading-dot fragment, ". Mission
/// complete.", that reached a paid `agent-voice say` call, the Voice Log,
/// and VoxStrip's `.line`. This mirrors `observe_events`'s own empty-actor
/// guard for feed events (same underlying rule: an empty string is not a
/// callsign), applied here at composition time because a mission-complete
/// candidate is legitimately herd-wide, not per-agent, so staying silent
/// would lose real information the operator should still hear.
pub fn compose(c: &Candidate) -> String {
    let mut s = if c.agent_name.is_empty() {
        format!("{}.", c.verb)
    } else {
        format!("{}. {}.", c.agent_name, c.verb)
    };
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
    /// Distinct, strictly increasing per `Announcer` (VOX correlation id —
    /// Important review finding: `announce_done` used to carry no id at
    /// all, so a stale `announce_done` from a slow utterance — emitted
    /// after the announcer lock is released, on a separate blocking-pool
    /// thread — could arrive at the webview AFTER a NEWER verdict's
    /// `announce`, with nothing to tell them apart. Never reset by
    /// `reset()`: `speaking` itself deliberately survives a workspace-swap
    /// reset, so an id still in flight from the OLD workspace must not be
    /// recycled by the NEW one.
    pub id: u64,
    pub utterance: String,
    pub candidate: Candidate,
    pub suppressed: Option<Suppress>,
}

pub struct Announcer {
    /// Alert onset keys currently held (VOX-F03).
    onset: HashSet<String>,
    /// Keys no longer present in the latest snapshot but not yet released —
    /// holds the instant each one first went missing, so a brief flap (an
    /// agent oscillating fresh/stale across a heartbeat boundary) doesn't
    /// immediately re-open the door to a duplicate announcement
    /// (`VOX_ONSET_HYSTERESIS_MS`).
    onset_absent_since: HashMap<String, Instant>,
    /// Whether `observe_snapshot` has run at least once since `new()`/
    /// `reset()`. The first observation seeds baseline state silently
    /// instead of announcing it — see `observe_snapshot`.
    primed: bool,
    /// agent id → display name, refreshed from each snapshot's roster.
    names: HashMap<String, String>,
    /// agent id → active task title, refreshed from each snapshot's roster.
    /// LIMITATION: this is `AgentCardDto.task.title` — the agent's
    /// most-recently-updated claimed/review task — not necessarily the task
    /// a given alert or feed event is about. `AlertDto` carries no task id,
    /// so `lease`/`bottleneck` alerts can name a different task on the same
    /// agent, and `down`/`loop`/`idle` alerts have no task dimension at all.
    /// Feed events have their own reasons (see `observe_events`). Neither
    /// `observe_snapshot` nor `observe_events` reads this cache for
    /// `task_title` as a result — kept only in case a future, more precise
    /// composer needs it. See `task_owner` for the mechanism that DOES
    /// correctly resolve a task's assignee.
    tasks: HashMap<String, String>,
    /// task id → current assignee, refreshed from each snapshot's board
    /// (`TaskNodeDto.assignee`). Unlike `tasks`, this is keyed by task id —
    /// `FeedItemDto.task_id` — so it can resolve the actual subject of an
    /// event whose logged `agent` is not the candidate (`task_fail`'s
    /// `agent` is the reviewer who rejected the work, not the worker whose
    /// task failed; see `observe_events`).
    task_owner: HashMap<String, String>,
    /// Candidates offered to `gate` but not yet spoken, paired with the
    /// `Instant` each was queued at — carried across calls so a
    /// muted/offline/rate-ceilinged/coalesced stretch never loses a
    /// standing condition for good (VOX-F03), and so a later utterance's
    /// `(+N more)` tail reflects everything swallowed since the last one
    /// actually spoken (VOX-F04), not just what arrived in the same call.
    /// The queue-time is stored here rather than on `Candidate` itself —
    /// `Candidate` is public and constructed directly by callers/tests, so
    /// growing its public shape for internal bookkeeping would ripple
    /// outward for no reason. `Announcer::expire_pending` reads it to drop
    /// anything older than `VOX_PENDING_TTL_MS` before it can be popped and
    /// spoken (Operator decision, on top of `VOX_PENDING_CAP`).
    pending: VecDeque<(Instant, Candidate)>,
    /// Cooldown + rolling-minute bookkeeping (Task 7/8).
    pub(crate) last_spoke: Option<Instant>,
    pub(crate) minute: VecDeque<Instant>,
    /// Objective-complete edge latch (Task 5).
    pub(crate) objective_complete: bool,
    /// Whether a previously-gated verdict's `agent-voice say` child process
    /// is still running. Set the instant `gate` hands out a `speaking`
    /// verdict; cleared only by `speech_finished()`, which the caller invokes
    /// when that process actually exits (success OR failure) — never by a
    /// timer. `VOX_COOLDOWN_MS` alone is NOT a proxy for "the process
    /// exited": ElevenLabs synthesis + `afplay` routinely take longer than
    /// the 2.5s cooldown, so without this flag `gate` could hand out a
    /// second `speaking` verdict — and `main.rs` would spawn a second
    /// overlapping `agent-voice say` — the moment the cooldown clock alone
    /// ran out, while the first was still audibly playing (Important review
    /// finding: no in-flight guard).
    speaking: bool,
    /// Counter behind `Verdict::id` (see its doc comment). Never reset by
    /// `reset()` — same reasoning as `speaking` surviving a workspace swap.
    next_verdict_id: u64,
    pub muted: bool,
    pub availability: Availability,
    /// The `agent-voice` binary path paired with `availability` whenever a
    /// PROBE lands — both are written together by `main.rs`'s `seed_voice`
    /// (called from setup, `open_workspace`, `announcer_status_for`, and
    /// `reprobe_if_stale`'s blocking-pool probe), so a "speaking" verdict
    /// can never be produced without a bin to actually speak it with.
    /// `main.rs`'s `finish_speech` is the one other writer of
    /// `availability`: on a failed `say` it downgrades availability alone
    /// and leaves this field intact, which is safe in that direction — a
    /// non-Ready announcer produces no speaking verdict, so a stale-but-
    /// present bin is never acted on. Kept here rather than as a
    /// second, independently-resolved field on `TauriSink` (review finding:
    /// `TauriSink.voice_bin` and `Announcer.availability` were two
    /// independent sources of truth for "can we speak?").
    pub voice_bin: Option<PathBuf>,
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
            onset_absent_since: HashMap::new(),
            primed: false,
            names: HashMap::new(),
            tasks: HashMap::new(),
            task_owner: HashMap::new(),
            pending: VecDeque::new(),
            last_spoke: None,
            minute: VecDeque::new(),
            objective_complete: false,
            speaking: false,
            next_verdict_id: 0,
            muted: false,
            availability: Availability::Ready,
            voice_bin: None,
        }
    }

    /// Forget all cross-snapshot state. Called on workspace change so no
    /// utterance survives it (VOX-F03). Deliberately leaves `muted`,
    /// `availability`, `voice_bin`, `speaking`, `next_verdict_id`, `minute`
    /// and `last_spoke` untouched — those are configuration/probe/process/
    /// spend-control state, not per-workspace state, and the caller
    /// (`open_workspace`) re-probes and re-seeds `availability`/`voice_bin`
    /// itself. `speaking` in particular MUST survive a workspace swap: if a
    /// child `agent-voice say` process from the OLD workspace is still
    /// actually running, swapping workspaces does not make its audio stop —
    /// a fresh `speaking` verdict for the NEW workspace would still overlap
    /// it (Important review finding: no in-flight guard). `minute` and
    /// `last_spoke` must survive it for the same class of reason (Minor
    /// review finding): they are the VOX-N09 rolling-minute spend ceiling,
    /// not per-workspace bookkeeping — clearing them on every
    /// `open_workspace` let an operator who reopened a workspace right
    /// after hitting the ceiling reset it and let an unbounded number of
    /// additional paid `say` calls through inside the same wall-clock
    /// minute.
    pub fn reset(&mut self) {
        self.onset.clear();
        self.onset_absent_since.clear();
        self.primed = false;
        self.names.clear();
        self.tasks.clear();
        self.task_owner.clear();
        self.pending.clear();
        self.objective_complete = false;
    }

    /// Display name for an agent id, falling back to the raw id (never blank).
    pub(crate) fn name_of(&self, id: &str) -> String {
        self.names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    /// Refresh the roster + board caches the composer reads.
    fn absorb_roster(&mut self, arena: &ArenaDto) {
        self.names.clear();
        self.tasks.clear();
        for card in &arena.roster {
            self.names.insert(card.id.clone(), card.name.clone());
            if let Some(t) = &card.task {
                self.tasks.insert(card.id.clone(), t.title.clone());
            }
        }
        self.task_owner.clear();
        for lane in &arena.board {
            for t in &lane.tasks {
                if let Some(assignee) = &t.assignee {
                    self.task_owner.insert(t.id.clone(), assignee.clone());
                }
            }
        }
    }

    /// Alert-onset detection (VOX-F02a/F03). A key is eligible the snapshot it
    /// appears and is released once continuously absent for
    /// `VOX_ONSET_HYSTERESIS_MS`. The very first call since construction/
    /// `reset()` primes baseline state silently rather than announcing it
    /// (VOX-F02c sub-case) — see the `primed` field.
    pub fn observe_snapshot(&mut self, arena: &ArenaDto, now: Instant) -> Vec<Candidate> {
        self.absorb_roster(arena);

        let present: HashSet<String> = arena.alerts.iter().map(onset_key).collect();

        if !self.primed {
            // Opening (or reopening) a workspace: whatever is already
            // standing — an hour-old outage, an already-finished board — is
            // baseline state, not a transition just witnessed. Adopt it
            // silently instead of re-announcing old news the moment the GUI
            // starts watching.
            self.onset = present;
            self.onset_absent_since.clear();
            self.objective_complete =
                arena.objective.total > 0 && arena.objective.done >= arena.objective.total;
            self.primed = true;
            return Vec::new();
        }

        let mut out = Vec::new();
        for a in &arena.alerts {
            let key = onset_key(a);
            // Reappeared before its hysteresis window elapsed: this is the
            // same standing condition blipping, not a new occurrence —
            // cancel the pending release instead of re-announcing.
            self.onset_absent_since.remove(&key);
            if self.onset.insert(key) {
                out.push(Candidate {
                    agent_name: self.name_of(&a.agent),
                    agent_id: a.agent.clone(),
                    verb: alert_verb(&a.kind).to_string(),
                    // Never the roster's cached task title — see the
                    // LIMITATION comment on `tasks`. `AlertDto` carries no
                    // task id, so a `lease`/`bottleneck` alert can name a
                    // DIFFERENT task on the same agent, and `down`/`loop`/
                    // `idle` have no task dimension at all (VOX-N03).
                    task_title: None,
                    severity: a.severity.clone(),
                });
            }
        }

        // Mark keys that just went missing, then actually release any that
        // have been continuously absent for the full hysteresis window.
        let held: Vec<String> = self.onset.iter().cloned().collect();
        for key in held {
            if !present.contains(&key) {
                self.onset_absent_since.entry(key).or_insert(now);
            }
        }
        let hysteresis = Duration::from_millis(VOX_ONSET_HYSTERESIS_MS);
        let expired: Vec<String> = self
            .onset_absent_since
            .iter()
            .filter(|(_, since)| now.duration_since(**since) >= hysteresis)
            .map(|(k, _)| k.clone())
            .collect();
        for key in &expired {
            self.onset.remove(key);
            self.onset_absent_since.remove(key);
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
            // No DTO field spells a herd-wide name — inventing one (e.g.
            // "Herd") would violate VOX-N03. Fall back to the same
            // empty-string-when-unknown shape `name_of` already uses for an
            // id absent from the roster.
            let (agent_id, agent_name) = orch.unwrap_or_default();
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

        out
    }

    /// Allow-listed chronicle events (VOX-F02b). An event with no actor is
    /// skipped: D7's utterance shape requires a callsign.
    pub fn observe_events(&mut self, batch: &[FeedItemDto]) -> Vec<Candidate> {
        batch
            .iter()
            .filter(|e| SPOKEN_KINDS.contains(&e.kind.as_str()))
            .filter_map(|e| {
                // `task_fail`'s `agent` is the reviewer who called `drover
                // task fail` (src/store.rs::fail_task logs the CALLER, not
                // the worker) — the task is requeued to its assignee before
                // the event is even logged. Resolve the assignee from the
                // live board via the event's task id instead; if that can't
                // be resolved, stay silent rather than misname the reviewer
                // as the one whose task failed (VOX-N03).
                let raw_agent: Option<&str> = match e.kind.as_str() {
                    "task_fail" => e
                        .task_id
                        .as_deref()
                        .and_then(|id| self.task_owner.get(id))
                        .map(String::as_str),
                    _ => e.agent.as_deref(),
                };
                // An empty-string actor (e.g. `lease_expired` logged via
                // `src/herd.rs:203`'s `unwrap_or_default()` when a task's
                // assignee was already cleared) is not a callsign either —
                // D7's shape requires one, same as a missing actor.
                let agent = raw_agent.filter(|a| !a.is_empty())?;

                // `loop_break` shares its onset key with the `loop`
                // `AlertDto` (`dto.rs::alerts_of` raises `loop` for any
                // recent `loop_break`) so the first path to see a given
                // agent's trip — whichever of `observe_snapshot` /
                // `observe_events` runs first in a tick — claims the shared
                // key; the other sees it already held and stays silent,
                // instead of both independently speaking "Loop guard" for
                // the same underlying event.
                if e.kind == "loop_break" && !self.onset.insert(format!("{agent}:loop")) {
                    return None;
                }

                let (verb, color_class) = crate::dto::verb_of_public(&e.kind);
                Some(Candidate {
                    agent_name: self.name_of(agent),
                    agent_id: agent.to_string(),
                    verb: sentence_case(verb),
                    // Never the roster cache's task title here — see the
                    // LIMITATION comment on `tasks`.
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

    /// Stamp and hand out the next `Verdict::id` (see its doc comment).
    fn next_id(&mut self) -> u64 {
        self.next_verdict_id += 1;
        self.next_verdict_id
    }

    /// The ONE place `pending` grows. Stamps each candidate with `now` (its
    /// queue-time, for `expire_pending`), extends, then evicts from the
    /// front (oldest first) until back within `VOX_PENDING_CAP` (Critical
    /// review finding — see the constant's doc comment). This is a silent
    /// drop, not a suppressed `Verdict`: every discarded candidate was
    /// already reported once, as a `Suppress`-annotated verdict, at the
    /// call site that queued it.
    fn enqueue_pending<I: IntoIterator<Item = Candidate>>(&mut self, cands: I, now: Instant) {
        self.pending.extend(cands.into_iter().map(|c| (now, c)));
        while self.pending.len() > VOX_PENDING_CAP {
            self.pending.pop_front();
        }
    }

    /// Drop backlog entries older than `VOX_PENDING_TTL_MS` (Operator
    /// decision, on top of `VOX_PENDING_CAP` — see that constant's doc
    /// comment). A silent drop, not a suppressed `Verdict`, for the same
    /// reason cap eviction is silent: every discarded candidate was already
    /// reported once, as a `Suppress`-annotated verdict, when it was
    /// queued. `gate` calls this before anything can be popped and spoken
    /// and before `pending.len()` is read for the `(+N more)` tail, so
    /// neither ever sees a stale entry. `pending` is oldest-queued-first —
    /// `enqueue_pending` only ever appends to the back — so as long as
    /// `now` is non-decreasing across calls (true for the real, monotonic
    /// clock; the same assumption `gate`'s own rolling-minute window
    /// already relies on), the stale run is always a prefix and popping
    /// from the front is sufficient; no need to scan the whole queue.
    fn expire_pending(&mut self, now: Instant) {
        let ttl = Duration::from_millis(VOX_PENDING_TTL_MS);
        while let Some((queued_at, _)) = self.pending.front() {
            if now.duration_since(*queued_at) >= ttl {
                self.pending.pop_front();
            } else {
                break;
            }
        }
    }

    /// Apply the speech gates to a batch of candidates (VOX-F04).
    ///
    /// At most ONE utterance leaves per call, and never inside the cooldown.
    /// Everything else — whether newly arrived this call or already
    /// backlogged from a prior call — joins `self.pending` rather than being
    /// dropped, so a muted/offline/rate-ceilinged/coalesced stretch never
    /// permanently silences a standing condition (VOX-F03), and the spoken
    /// line's `(+N more)` tail always reflects the true backlog, not just
    /// this call's batch (VOX-F04). Oldest wins, across calls: a backlog
    /// item always takes priority over this call's new arrivals. `now` is
    /// injected so the rules are testable without sleeping.
    pub fn gate(&mut self, cands: Vec<Candidate>, now: Instant) -> Vec<Verdict> {
        // Age out anything past VOX_PENDING_TTL_MS before it can affect
        // this call's decisions — see `expire_pending`'s doc comment.
        self.expire_pending(now);

        if cands.is_empty() && self.pending.is_empty() {
            return Vec::new();
        }

        // Hard suppressors first. None of these touch the cooldown or the
        // rolling-minute window: a muted or offline stretch must not leave
        // the announcer cooling once it comes back. New candidates join the
        // backlog instead of being discarded.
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
            let out = cands
                .iter()
                .map(|c| Verdict {
                    id: self.next_id(),
                    utterance: compose(c),
                    candidate: c.clone(),
                    suppressed: Some(reason),
                })
                .collect();
            self.enqueue_pending(cands, now);
            return out;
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
            let out = cands
                .iter()
                .map(|c| Verdict {
                    id: self.next_id(),
                    utterance: compose(c),
                    candidate: c.clone(),
                    suppressed: Some(Suppress::RateCeiling),
                })
                .collect();
            self.enqueue_pending(cands, now);
            return out;
        }

        let cooling = self
            .last_spoke
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(VOX_COOLDOWN_MS));

        if cooling {
            let out = cands
                .iter()
                .map(|c| Verdict {
                    id: self.next_id(),
                    utterance: compose(c),
                    candidate: c.clone(),
                    suppressed: Some(Suppress::Coalesced),
                })
                .collect();
            self.enqueue_pending(cands, now);
            return out;
        }

        // In-flight guard (Important review finding): the cooldown clock
        // above has elapsed, but the child process from the LAST spoken
        // verdict has not actually exited yet. Do not pop `pending` — that
        // would hand the caller a second `speaking` verdict, and `main.rs`
        // would spawn a second, overlapping `agent-voice say` on top of the
        // one still audibly playing. Stay queued until `speech_finished()`
        // confirms the process exited.
        if self.speaking {
            let out = cands
                .iter()
                .map(|c| Verdict {
                    id: self.next_id(),
                    utterance: compose(c),
                    candidate: c.clone(),
                    suppressed: Some(Suppress::Speaking),
                })
                .collect();
            self.enqueue_pending(cands, now);
            return out;
        }

        // Not suppressed, not cooling, not still speaking: exactly one
        // utterance leaves. Anything already backlogged takes priority over
        // this call's new arrivals — oldest wins, across calls, not just
        // within one batch.
        let had_backlog = !self.pending.is_empty();
        self.enqueue_pending(cands.iter().cloned(), now);
        let (_, spoken) = self
            .pending
            .pop_front()
            .expect("cands or pending was non-empty");
        let tail = self.pending.len();
        let mut spoken_utterance = compose(&spoken);
        if tail > 0 {
            spoken_utterance.push_str(&format!("  (+{tail} more)"));
        }

        self.last_spoke = Some(now);
        self.minute.push_back(now);
        self.speaking = true;

        let mut out: Vec<Verdict> = Vec::with_capacity(cands.len() + 1);
        if had_backlog {
            // The spoken item is an older backlog entry, not part of this
            // call's `cands` — report it, then queue every new arrival
            // behind it.
            out.push(Verdict {
                id: self.next_id(),
                utterance: spoken_utterance,
                candidate: spoken,
                suppressed: None,
            });
            for c in cands {
                out.push(Verdict {
                    id: self.next_id(),
                    utterance: compose(&c),
                    candidate: c,
                    suppressed: Some(Suppress::Coalesced),
                });
            }
        } else {
            // No backlog: `spoken` is `cands[0]` (FIFO of a queue that was
            // empty before this call's extend).
            for (i, c) in cands.into_iter().enumerate() {
                if i == 0 {
                    out.push(Verdict {
                        id: self.next_id(),
                        utterance: spoken_utterance.clone(),
                        candidate: c,
                        suppressed: None,
                    });
                } else {
                    out.push(Verdict {
                        id: self.next_id(),
                        utterance: compose(&c),
                        candidate: c,
                        suppressed: Some(Suppress::Coalesced),
                    });
                }
            }
        }
        out
    }

    /// The child process spawned for the last `speaking` verdict has exited
    /// — successfully or not (VOX-N02/Important review finding). The caller
    /// (`main.rs`) MUST call this exactly once per `speaking` verdict, from
    /// the `spawn_blocking` closure's tail, regardless of `speak_blocking`'s
    /// `Result`, or `gate` will never pop `pending` again. A timer is
    /// deliberately not used instead: ElevenLabs synthesis + `afplay`
    /// latency varies and routinely exceeds `VOX_COOLDOWN_MS`, which is what
    /// let two `agent-voice say` processes overlap before this guard
    /// existed.
    pub fn speech_finished(&mut self) {
        self.speaking = false;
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

    /// Prime a fresh `Announcer` against a baseline (typically empty) arena
    /// so the test's REAL observation is a genuine transition, not the
    /// silent first-observation baseline (VOX-F02c sub-case). Every
    /// pre-existing onset/objective-complete test in this module wants this:
    /// it exercises the *transition* behaviour, not the priming behaviour
    /// (which has its own dedicated tests below).
    fn primed(a: &mut Announcer) {
        a.observe_snapshot(&crate::dto::test_support::empty_arena(), Instant::now());
    }

    #[test]
    fn the_first_observation_after_construction_primes_silently() {
        // VOX-F02c: opening a workspace that already has hour-old standing
        // alerts and an already-finished board must not announce them as if
        // they just happened.
        let mut a = Announcer::new();
        let mut snapshot = arena(vec![
            alert("worker-1", "down", "danger"),
            alert("worker-2", "down", "danger"),
        ]);
        snapshot.objective.done = 5;
        snapshot.objective.total = 5;

        let first = a.observe_snapshot(&snapshot, Instant::now());
        assert!(
            first.is_empty(),
            "the first observation must not announce pre-existing state"
        );

        // The state was still adopted as baseline, not ignored: an
        // unrelated NEW alert on the next call is still eligible...
        let mut plus_new = snapshot.clone();
        plus_new.alerts.push(alert("worker-3", "down", "danger"));
        let second = a.observe_snapshot(&plus_new, Instant::now());
        assert_eq!(second.len(), 1, "a genuinely new alert still fires");
        assert_eq!(second[0].agent_id, "worker-3");

        // ...while the two primed-in alerts stay silent forever (never
        // "transitioned" into existence from this Announcer's perspective).
        let third = a.observe_snapshot(&plus_new, Instant::now());
        assert!(third.is_empty());
    }

    #[test]
    fn the_first_observation_primes_the_objective_complete_latch_too() {
        // Sub-case of VOX-F02c: an already-finished board at launch must not
        // fire "Mission complete" either.
        let mut a = Announcer::new();
        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 5;
        done.objective.total = 5;

        assert!(a.observe_snapshot(&done, Instant::now()).is_empty());
        assert!(
            a.observe_snapshot(&done, Instant::now()).is_empty(),
            "still latched — no repeat"
        );

        // A genuinely new completion (more work arrives, then finishes)
        // still fires normally.
        let mut more = crate::dto::test_support::empty_arena();
        more.objective.done = 5;
        more.objective.total = 9;
        assert!(a.observe_snapshot(&more, Instant::now()).is_empty());
        let mut done2 = crate::dto::test_support::empty_arena();
        done2.objective.done = 9;
        done2.objective.total = 9;
        assert_eq!(a.observe_snapshot(&done2, Instant::now()).len(), 1);
    }

    #[test]
    fn reset_re_arms_priming_so_a_workspace_switch_does_not_leak_the_old_ones_baseline() {
        let mut a = Announcer::new();
        primed(&mut a);
        let out = a.observe_snapshot(
            &arena(vec![alert("coder-1", "down", "danger")]),
            Instant::now(),
        );
        assert_eq!(
            out.len(),
            1,
            "sanity: primed announcer announces new alerts"
        );

        a.reset();
        // Switching to a NEW workspace that already has a standing alert
        // must prime silently again, exactly like a fresh `Announcer::new()`.
        let fresh = a.observe_snapshot(
            &arena(vec![alert("worker-9", "down", "danger")]),
            Instant::now(),
        );
        assert!(fresh.is_empty(), "reset must re-arm priming, not skip it");
    }

    #[test]
    fn a_new_alert_is_eligible_once_and_re_fires_only_after_it_clears() {
        // VOX-F02/F03. AlertDto has no id and is recomputed every snapshot, so
        // without an onset key this would speak at watcher frequency (~40Hz).
        let mut a = Announcer::new();
        primed(&mut a);

        let first = a.observe_snapshot(
            &arena(vec![alert("coder-1", "lease", "warn")]),
            Instant::now(),
        );
        assert_eq!(first.len(), 1, "first appearance is eligible");
        assert_eq!(first[0].agent_id, "coder-1");
        // dto.rs `alerts_of` only raises `lease` while `left > 0` — the lease
        // has NOT expired yet (its own `head` is "Lease expiring"). "expired"
        // would assert an event that hasn't happened (VOX-N03).
        assert_eq!(first[0].verb, "Lease expiring");

        // Same alert still present on the next 40 snapshots → silence.
        for _ in 0..40 {
            let again = a.observe_snapshot(
                &arena(vec![alert("coder-1", "lease", "warn")]),
                Instant::now(),
            );
            assert!(again.is_empty(), "a persisting alert must not re-fire");
        }

        // Condition clears and stays clear past the hysteresis window → key
        // dropped.
        let now = Instant::now();
        let after_hysteresis = now + Duration::from_millis(VOX_ONSET_HYSTERESIS_MS + 1);
        assert!(a.observe_snapshot(&arena(vec![]), now).is_empty());
        assert!(a
            .observe_snapshot(&arena(vec![]), after_hysteresis)
            .is_empty());

        // Recurs → eligible again.
        let recur = a.observe_snapshot(
            &arena(vec![alert("coder-1", "lease", "warn")]),
            after_hysteresis,
        );
        assert_eq!(
            recur.len(),
            1,
            "a cleared-then-recurring alert speaks again"
        );
    }

    #[test]
    fn onset_keys_are_per_agent_and_per_kind() {
        let mut a = Announcer::new();
        primed(&mut a);
        let batch = vec![
            alert("coder-1", "lease", "warn"),
            alert("coder-1", "loop", "warn"),
            alert("worker-2", "lease", "warn"),
        ];
        assert_eq!(
            a.observe_snapshot(&arena(batch.clone()), Instant::now())
                .len(),
            3
        );
        assert!(a.observe_snapshot(&arena(batch), Instant::now()).is_empty());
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
        primed(&mut a);
        let both = vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "down", "danger"),
        ];
        assert_eq!(
            a.observe_snapshot(&arena(both), Instant::now()).len(),
            2,
            "both onset"
        );

        // worker-2's alert clears; coder-1's persists in the same snapshot.
        let mixed = a.observe_snapshot(
            &arena(vec![alert("coder-1", "lease", "warn")]),
            Instant::now(),
        );
        assert!(
            mixed.is_empty(),
            "the still-present alert must not re-fire just because a sibling cleared"
        );

        // Both recur, once the hysteresis window has elapsed: coder-1 never
        // cleared so it must stay silent; worker-2 did clear so it is
        // eligible again.
        let later = Instant::now() + Duration::from_millis(VOX_ONSET_HYSTERESIS_MS + 1);
        // keep worker-2 absent across the whole window
        a.observe_snapshot(
            &arena(vec![alert("coder-1", "lease", "warn")]),
            later - Duration::from_millis(1),
        );
        let recur = a.observe_snapshot(
            &arena(vec![
                alert("coder-1", "lease", "warn"),
                alert("worker-2", "down", "danger"),
            ]),
            later,
        );
        assert_eq!(
            recur.len(),
            1,
            "only the key that actually cleared may re-fire"
        );
        assert_eq!(recur[0].agent_id, "worker-2");
    }

    #[test]
    fn a_cleared_alert_does_not_re_fire_before_the_hysteresis_window_elapses() {
        // VOX-F03 hysteresis / Critical regression: a presence-derived alert
        // (e.g. `idle`) can legitimately blip absent for a while (a healthy
        // agent's stale window between heartbeats) without the underlying
        // condition having meaningfully "cleared and recurred". Releasing
        // the onset the instant it disappears would re-announce a perfectly
        // healthy, regularly-heartbeating agent every cycle.
        let mut a = Announcer::new();
        primed(&mut a);
        let t0 = Instant::now();
        let first = a.observe_snapshot(&arena(vec![alert("coder-1", "idle", "warn")]), t0);
        assert_eq!(first.len(), 1);

        // Disappears, then reappears well within the hysteresis window
        // (mirrors a heartbeat-driven presence flap).
        let gone = t0 + Duration::from_millis(1_000);
        assert!(a.observe_snapshot(&arena(vec![]), gone).is_empty());
        let back = gone + Duration::from_millis(1_000);
        let recur = a.observe_snapshot(&arena(vec![alert("coder-1", "idle", "warn")]), back);
        assert!(
            recur.is_empty(),
            "a brief absence inside the hysteresis window must not re-fire"
        );
    }

    #[test]
    fn severity_and_verb_are_carried_but_never_invented() {
        // `Candidate` has no `head` field — only `severity` and `verb` are
        // carried from the `AlertDto`, so this asserts exactly those two.
        let mut a = Announcer::new();
        primed(&mut a);
        let out = a.observe_snapshot(
            &arena(vec![alert("worker-2", "down", "danger")]),
            Instant::now(),
        );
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
        primed(&mut a);
        let out = a.observe_snapshot(
            &arena(vec![
                alert("coder-1", "lease", "warn"),
                alert("worker-2", "idle", "warn"),
            ]),
            Instant::now(),
        );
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
    fn roster_derived_agent_name_is_read_from_the_actual_roster() {
        // VOX-N03 regression: agent_name must come from the roster's `name`,
        // not swapped or discarded. Every prior test used an empty roster,
        // so `agent_name` was always the id fallback — a names/tasks
        // insertion swap in `absorb_roster` would have stayed green.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut snapshot = arena(vec![alert("coder-1", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];

        let out = a.observe_snapshot(&snapshot, Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_name, "Coder");
    }

    #[test]
    fn alert_candidates_never_attach_an_unrelated_roster_task_title() {
        // Important finding: `AlertDto` carries no task id, so the roster
        // cache (`tasks`, the agent's most-recently-updated claimed/review
        // task) can name a task the alert is not about at all. Concrete
        // case: coder-1's active task is "Write the changelog", but every
        // alert kind below is about something else entirely (or, for
        // `down`/`loop`/`idle`, has no task dimension whatsoever) — none of
        // them may borrow that title.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut snapshot = arena(vec![
            alert("coder-1", "lease", "warn"),
            alert("coder-1", "bottleneck", "warn"),
            alert("coder-1", "loop", "warn"),
            alert("coder-1", "idle", "warn"),
            alert("coder-1", "down", "danger"),
        ]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Write the changelog"))];

        let out = a.observe_snapshot(&snapshot, Instant::now());
        assert_eq!(out.len(), 5);
        for c in &out {
            assert_eq!(
                c.task_title, None,
                "{} alert must not attach the roster's unrelated task title",
                c.verb
            );
        }
    }

    #[test]
    fn agent_name_falls_back_to_id_when_agent_is_absent_from_the_roster() {
        let mut a = Announcer::new();
        primed(&mut a);
        let mut snapshot = arena(vec![alert("worker-9", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];

        let out = a.observe_snapshot(&snapshot, Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_name, "worker-9");
        assert_eq!(out[0].task_title, None);
    }

    #[test]
    fn suppress_reason_is_a_distinct_branch_per_variant() {
        // MUST-FIX 3 (whole-branch review): `Suppress::OnsetDedupe` and its
        // reason string were removed — `Announcer::onset_dedupe_verdicts`
        // was genuinely dead code (zero production call sites; the Voice
        // Log renders only rows arriving on the `announce` event) behind a
        // stale `#[allow(dead_code)]`, and wiring it in naively would have
        // been actively harmful (it returns one verdict per STANDING alert
        // on every ~25ms watcher tick — two standing alerts would push
        // ~80 rows/second into the 200-entry Voice Log ring, evicting every
        // real row within ~2.5s). The six variants below are the reason set
        // that actually ships (spec VOX-F08 amended to match).
        assert_eq!(Suppress::Muted.reason(), "muted");
        assert_eq!(Suppress::Coalesced.reason(), "cooldown coalesced");
        assert_eq!(Suppress::RateCeiling.reason(), "rate ceiling reached");
        assert_eq!(Suppress::Unavailable.reason(), "agent-voice unavailable");
        assert_eq!(Suppress::Disabled.reason(), "agent-voice disabled");
        assert_eq!(
            Suppress::Speaking.reason(),
            "previous utterance still playing"
        );

        // The test's name promises distinctness (VOX-F08: "no generic
        // 'skipped'") — assert that property directly, not just the six
        // literals above, so a future copy-paste collision between two
        // variants (e.g. Coalesced's string reused for RateCeiling) fails on
        // the stated property rather than by accident of a literal mismatch.
        let reasons: std::collections::HashSet<&'static str> = [
            Suppress::Muted,
            Suppress::Coalesced,
            Suppress::RateCeiling,
            Suppress::Unavailable,
            Suppress::Disabled,
            Suppress::Speaking,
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
    fn reset_clears_onset_roster_and_objective_state_so_recurrence_speaks_again() {
        // NOTE: `minute`/`last_spoke` are deliberately NOT among the state
        // reset() clears — see `reset_preserves_the_rolling_minute_ceiling_
        // so_reopening_a_workspace_cannot_reset_it` below for that
        // (Minor review finding) and `reset`'s own doc comment for why.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut snapshot = arena(vec![alert("coder-1", "down", "danger")]);
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];
        a.observe_snapshot(&snapshot, Instant::now());
        assert!(!a.onset.is_empty());
        assert!(!a.names.is_empty());
        assert!(!a.tasks.is_empty());

        a.reset();
        assert!(a.onset.is_empty());
        assert!(a.names.is_empty());
        assert!(a.tasks.is_empty());
        assert!(!a.objective_complete);

        // State was genuinely forgotten, not just the onset key: after
        // re-priming, the same alert is eligible again, per VOX-F03.
        primed(&mut a);
        let out = a.observe_snapshot(&snapshot, Instant::now());
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn reset_preserves_the_rolling_minute_ceiling_so_reopening_a_workspace_cannot_reset_it() {
        // Minor finding: `reset()` used to clear `minute`/`last_spoke` —
        // spend-control state, not per-workspace state — so an operator who
        // reopened a workspace (main.rs::open_workspace calls `reset()` on
        // every open) right after hitting VOX_MAX_PER_MIN could reset the
        // ceiling and let an unbounded number of additional paid `say`
        // calls through inside the same wall-clock minute.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        for i in 0..VOX_MAX_PER_MIN {
            let t = t0 + Duration::from_millis((VOX_COOLDOWN_MS + 10) * (i as u64 + 1));
            let out = a.gate(vec![cand("Coder", "Lease expired", None)], t);
            assert!(
                out[0].suppressed.is_none(),
                "should speak until the ceiling"
            );
            a.speech_finished();
        }
        let ceilinged_at =
            t0 + Duration::from_millis((VOX_COOLDOWN_MS + 10) * (VOX_MAX_PER_MIN as u64 + 1));
        let hit_ceiling = a.gate(vec![cand("Worker", "Agent down", None)], ceilinged_at);
        assert_eq!(hit_ceiling[0].suppressed, Some(Suppress::RateCeiling));

        a.reset();

        // Immediately after reset — same minute, same wall clock — the
        // ceiling must still hold.
        let still_ceilinged = a.gate(
            vec![cand("Overlord", "Loop guard", None)],
            ceilinged_at + Duration::from_millis(1),
        );
        assert_eq!(
            still_ceilinged[0].suppressed,
            Some(Suppress::RateCeiling),
            "reset() must not reopen the per-minute spend ceiling"
        );
    }

    #[test]
    fn pending_backlog_is_capped_so_a_long_outage_cannot_queue_unbounded_spend() {
        // Critical finding: `pending` was uncapped and untimestamped. A
        // long muted/offline/disabled stretch queued without bound —
        // unbounded process memory — and the ENTIRE backlog then replayed
        // at up to VOX_MAX_PER_MIN paid ElevenLabs calls per minute the
        // moment the gate lifted, narrating events that could be hours
        // stale.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        for i in 0..(VOX_PENDING_CAP + 25) {
            let out = a.gate(
                vec![cand(&format!("Agent{i}"), "Agent down", None)],
                t0 + Duration::from_millis(i as u64),
            );
            assert_eq!(out[0].suppressed, Some(Suppress::Muted));
        }
        assert!(
            a.pending.len() <= VOX_PENDING_CAP,
            "pending grew past the cap: {} > {VOX_PENDING_CAP}",
            a.pending.len()
        );
    }

    #[test]
    fn a_pending_entry_older_than_the_ttl_is_never_spoken() {
        // Operator decision, on top of the cap (Critical review finding):
        // VOX_PENDING_CAP alone still let a long muted/offline/disabled
        // stretch replay up to VOX_PENDING_CAP / VOX_MAX_PER_MIN minutes of
        // hours-stale events as paid ElevenLabs calls the moment the gate
        // lifted. A backlog entry older than VOX_PENDING_TTL_MS must be
        // discarded — silently, exactly like a cap eviction — never spoken.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        let queued = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert_eq!(queued[0].suppressed, Some(Suppress::Muted));

        a.muted = false;
        let long_after = t0 + Duration::from_millis(VOX_PENDING_TTL_MS + 1);
        let out = a.gate(Vec::new(), long_after);
        assert!(
            out.is_empty(),
            "a backlog entry older than VOX_PENDING_TTL_MS must be silently \
             dropped, not spoken: {out:?}"
        );
    }

    #[test]
    fn a_pending_entry_within_the_ttl_is_still_spoken() {
        // The TTL must not be so eager it defeats the backlog's real
        // purpose: surviving a cooldown or a short outage.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        let queued = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert_eq!(queued[0].suppressed, Some(Suppress::Muted));

        a.muted = false;
        let just_before_ttl = t0 + Duration::from_millis(VOX_PENDING_TTL_MS - 1);
        let out = a.gate(Vec::new(), just_before_ttl);
        assert_eq!(out.len(), 1, "still within the TTL — must speak");
        assert!(out[0].suppressed.is_none());
        assert!(out[0].utterance.starts_with("Coder."));
    }

    #[test]
    fn the_plus_n_more_tail_excludes_expired_backlog_entries() {
        // The tail must reflect only what could still be spoken. An expired
        // entry was already reported once, as a Suppress-annotated verdict,
        // at the call site that queued it — it must not be counted again
        // here, or the operator hears a number that overstates what's left.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();

        a.gate(vec![cand("Ancient", "Agent down", None)], t0);
        a.gate(
            vec![cand("Stale", "Agent down", None)],
            t0 + Duration::from_millis(100),
        );
        let warm_at = t0 + Duration::from_millis(VOX_PENDING_TTL_MS - 5_000);
        a.gate(vec![cand("Warm", "Lease expired", None)], warm_at);
        let fresh_at = t0 + Duration::from_millis(VOX_PENDING_TTL_MS + 5_000);
        a.gate(vec![cand("Fresh", "Loop guard", None)], fresh_at);

        a.muted = false;
        let out = a.gate(Vec::new(), fresh_at);
        let spoken = out
            .iter()
            .find(|v| v.suppressed.is_none())
            .expect("the still-fresh backlog must speak");
        assert!(
            spoken.utterance.starts_with("Warm."),
            "the two expired entries must be skipped, oldest surviving entry \
             speaks: {}",
            spoken.utterance
        );
        assert!(
            spoken.utterance.contains("(+1 more)"),
            "the tail must count only the still-fresh Fresh entry, not the \
             two expired ones: {}",
            spoken.utterance
        );
    }

    #[test]
    fn the_ttl_and_the_cap_compose_so_either_can_shrink_the_backlog() {
        // The cap bounds worst-case SIZE; the TTL independently bounds
        // worst-case AGE. Neither subsumes the other, so both must remain
        // active together: a fresh-but-oversized backlog is trimmed by the
        // cap alone, and that same already-under-cap backlog must still be
        // fully cleared once every entry in it ages past the TTL.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();

        for i in 0..(VOX_PENDING_CAP + 10) {
            a.gate(
                vec![cand(&format!("Flood{i}"), "Agent down", None)],
                t0 + Duration::from_millis(i as u64),
            );
        }
        assert_eq!(
            a.pending.len(),
            VOX_PENDING_CAP,
            "cap alone must trim a fresh-but-oversized backlog"
        );

        a.muted = false;
        let long_after =
            t0 + Duration::from_millis(VOX_PENDING_TTL_MS + VOX_PENDING_CAP as u64 + 1_000);
        let out = a.gate(Vec::new(), long_after);
        assert!(
            out.is_empty(),
            "a backlog already under the cap must still be cleared by the \
             TTL, not treated as immortal once under the size limit: {out:?}"
        );
        assert!(a.pending.is_empty());
    }

    #[test]
    fn verdicts_carry_monotonic_ids_that_survive_a_reset_so_a_stale_announce_done_cannot_be_mistaken_for_the_current_one(
    ) {
        // Important finding: announce_done carried no correlation id, so a
        // slow utterance A's announce_done (emitted after the announcer
        // lock is released, on a blocking-pool thread) could arrive at the
        // webview AFTER utterance B's announce for a NEWER verdict, and
        // with nothing to tell them apart the frontend would drop the strip
        // out of SPEAKING while B was still audibly playing. Every verdict
        // now carries a distinct, strictly increasing id — and, because
        // `speaking` itself deliberately survives a workspace-swap
        // `reset()` (an old in-flight child process doesn't stop just
        // because the workspace changed), the id sequence must survive it
        // too, or a recycled id could collide with one still in flight from
        // the OLD workspace.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let first = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        a.speech_finished();
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 1);
        let second = a.gate(vec![cand("Worker", "Agent down", None)], after);
        assert_ne!(first[0].id, second[0].id);
        assert!(second[0].id > first[0].id);

        a.reset();
        let third = a.gate(vec![cand("Overlord", "Loop guard", None)], after);
        assert!(
            third[0].id > second[0].id,
            "the id sequence must not restart after reset()"
        );
    }

    fn feed(kind: &str, agent: Option<&str>) -> FeedItemDto {
        feed_with_task(kind, agent, None)
    }

    fn feed_with_task(kind: &str, agent: Option<&str>, task_id: Option<&str>) -> FeedItemDto {
        FeedItemDto {
            id: 1,
            ts: 0,
            ago: String::new(),
            kind: kind.into(),
            verb: crate::dto::verb_of_public(kind).0.into(),
            color_class: String::new(),
            agent: agent.map(str::to_string),
            detail: None,
            task_id: task_id.map(str::to_string),
        }
    }

    #[test]
    fn only_allow_listed_feed_kinds_are_eligible() {
        // VOX-F02b / D2: routine traffic is visible in the HUD, never spoken.
        let mut a = Announcer::new();
        a.task_owner.insert("t-000001".into(), "coder-1".into());
        for kind in ["task_fail", "lease_expired", "loop_break"] {
            let out = a.observe_events(&[feed_with_task(kind, Some("coder-1"), Some("t-000001"))]);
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
        assert!(a.observe_events(&[feed("lease_expired", None)]).is_empty());
        assert!(a.observe_events(&[feed("loop_break", None)]).is_empty());
        // `task_fail` with no resolvable task owner is the same "no actor"
        // case (see `task_fail_stays_silent_when_the_assignee_cannot_be_resolved`).
        assert!(a.observe_events(&[feed("task_fail", None)]).is_empty());
    }

    #[test]
    fn a_feed_event_with_an_empty_string_agent_is_not_spoken() {
        // Minor regression: an empty-string actor (e.g. `lease_expired`
        // logged via `src/herd.rs:203`'s `unwrap_or_default()` when a task's
        // assignee was already cleared) must be treated the same as no
        // actor at all — not passed through as a blank callsign.
        let mut a = Announcer::new();
        assert!(a
            .observe_events(&[feed("lease_expired", Some(""))])
            .is_empty());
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
        a.task_owner.insert("t-000001".into(), "coder-1".into());
        let cases = [
            ("task_fail", "Failed", "danger"),
            ("lease_expired", "Lease expired", "warn"),
            ("loop_break", "Loop guard", "warn"),
        ];
        for (kind, expected_verb, expected_severity) in cases {
            let out = a.observe_events(&[feed_with_task(kind, Some("coder-1"), Some("t-000001"))]);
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
        // feed event is actually about. Attaching the cached title here
        // would speak a task unrelated to the event. See the LIMITATION
        // comment on `tasks`.
        let mut a = Announcer::new();
        let mut snapshot = crate::dto::test_support::empty_arena();
        snapshot.roster = vec![card("coder-1", "Coder", Some("Refactor the parser"))];
        primed(&mut a);
        a.observe_snapshot(&snapshot, Instant::now());
        assert_eq!(
            a.tasks.get("coder-1").map(String::as_str),
            Some("Refactor the parser"),
            "precondition: the roster cache must actually hold an unrelated task"
        );
        a.task_owner.insert("t-000001".into(), "coder-1".into());

        for kind in ["task_fail", "lease_expired", "loop_break"] {
            let out = a.observe_events(&[feed_with_task(kind, Some("coder-1"), Some("t-000001"))]);
            assert_eq!(out.len(), 1, "{kind} should be eligible");
            assert_eq!(
                out[0].task_title, None,
                "{kind} must not attach the roster's unrelated task title"
            );
        }
    }

    #[test]
    fn task_fail_speaks_the_assignee_not_the_reviewer_who_failed_the_review() {
        // Important finding: `Store::fail_task` logs `agent = agent_id` = the
        // CALLER of `drover task fail` = the reviewer (src/store.rs:1000-
        // 1046), not the worker whose task was rejected — the task is
        // requeued to the worker before the event is even logged. The
        // reviewer must not be spoken as the subject of "Failed".
        let mut a = Announcer::new();
        let mut snapshot = crate::dto::test_support::empty_arena();
        snapshot.board = vec![crate::dto::TaskLaneDto {
            key: "queued".into(),
            label: "Queued".into(),
            color: String::new(),
            tasks: vec![crate::dto::TaskNodeDto {
                id: "t-a7x9k2".into(),
                title: "Refactor the parser".into(),
                assignee: Some("coder-1".into()),
                target_role: None,
                status: "queued".into(),
                ready: true,
                blocked_by: vec![],
                gate_held: false,
                awaiting_answer: false,
                stranded: false,
            }],
        }];
        snapshot.roster = vec![
            card("coder-1", "Coder", None),
            card("reviewer-1", "Reviewer", None),
        ];
        primed(&mut a);
        a.observe_snapshot(&snapshot, Instant::now());

        let event = feed_with_task("task_fail", Some("reviewer-1"), Some("t-a7x9k2"));
        let out = a.observe_events(&[event]);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].agent_id, "coder-1",
            "the worker, not the reviewer, is the subject"
        );
        assert_eq!(out[0].agent_name, "Coder");
        assert_ne!(out[0].agent_id, "reviewer-1");
    }

    #[test]
    fn task_fail_stays_silent_when_the_assignee_cannot_be_resolved() {
        // No board info for the task (e.g. it was never captured, or the
        // task id is missing) — VOX-N03 forbids falling back to the
        // reviewer as a guess. Silence, not a misattributed guess.
        let mut a = Announcer::new();
        let out = a.observe_events(&[feed_with_task(
            "task_fail",
            Some("reviewer-1"),
            Some("t-unknown"),
        )]);
        assert!(out.is_empty());
    }

    #[test]
    fn a_loop_break_feed_event_and_its_matching_loop_alert_share_one_onset_key() {
        // Important finding: a single loop trip must not produce two
        // candidates — one from `observe_snapshot`'s `loop` alert and one
        // from `observe_events`'s `loop_break` feed event — for the same
        // agent in the same tick. Whichever path runs first claims the
        // shared onset key; the other must see it already held.
        let mut a = Announcer::new();
        primed(&mut a);

        // feed path first, then alert path: alert path must stay silent.
        let feed_out = a.observe_events(&[feed("loop_break", Some("coder-1"))]);
        assert_eq!(feed_out.len(), 1);
        let alert_out = a.observe_snapshot(
            &arena(vec![alert("coder-1", "loop", "warn")]),
            Instant::now(),
        );
        assert!(
            alert_out.is_empty(),
            "the alert path must not duplicate a loop_break already reported by the feed path"
        );

        // Reverse order, different agent: alert path first, then feed path.
        let alert_out2 = a.observe_snapshot(
            &arena(vec![alert("worker-2", "loop", "warn")]),
            Instant::now(),
        );
        assert_eq!(alert_out2.len(), 1);
        let feed_out2 = a.observe_events(&[feed("loop_break", Some("worker-2"))]);
        assert!(
            feed_out2.is_empty(),
            "the feed path must not duplicate a loop alert already reported by the alert path"
        );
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
        primed(&mut a);
        let mut board = crate::dto::test_support::empty_arena();
        board.objective.done = 8;
        board.objective.total = 9; // 8 done + 1 cancelled
        assert!(a.observe_snapshot(&board, Instant::now()).is_empty());
    }

    #[test]
    fn objective_complete_fires_once_on_the_edge_only() {
        // VOX-F02c. Latched so a stable completed board does not repeat.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 5;
        done.objective.total = 5;

        let first = a.observe_snapshot(&done, Instant::now());
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].verb, "Mission complete");
        // MUST-FIX 2: this arena's roster is empty (no orchestrator-class
        // agent), so the composed utterance must read "Mission complete."
        // — never the malformed leading-dot ". Mission complete." that an
        // unguarded empty callsign used to produce.
        assert_eq!(compose(&first[0]), "Mission complete.");

        assert!(
            a.observe_snapshot(&done, Instant::now()).is_empty(),
            "must not repeat"
        );

        // New work arrives → latch releases; completing again speaks again.
        let mut more = crate::dto::test_support::empty_arena();
        more.objective.done = 5;
        more.objective.total = 9;
        assert!(a.observe_snapshot(&more, Instant::now()).is_empty());
        let mut done2 = crate::dto::test_support::empty_arena();
        done2.objective.done = 9;
        done2.objective.total = 9;
        assert_eq!(a.observe_snapshot(&done2, Instant::now()).len(), 1);
    }

    #[test]
    fn an_empty_board_is_never_complete() {
        // done==0 && total==0 must not read as "mission complete".
        let mut a = Announcer::new();
        primed(&mut a);
        assert!(a
            .observe_snapshot(&crate::dto::test_support::empty_arena(), Instant::now())
            .is_empty());
    }

    #[test]
    fn objective_complete_is_attributed_to_the_orchestrator_when_present() {
        // Every other objective-complete test uses `empty_arena()`, whose
        // roster is empty, so only the fallback ever ran. This pins the
        // `class == "orchestrator"` branch: a typo in the predicate, or
        // switching to a different roster field, must fail here.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut orch = card("orchestrator-1", "Overlord", None);
        orch.class = "orchestrator".into();

        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 1;
        done.objective.total = 1;
        done.roster = vec![orch];

        let out = a.observe_snapshot(&done, Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_id, "orchestrator-1");
        assert_eq!(out[0].agent_name, "Overlord");
        // Companion case for MUST-FIX 2's compose fix: when a real callsign
        // IS available, it must be kept, not dropped alongside the empty
        // case's clause.
        assert_eq!(compose(&out[0]), "Overlord. Mission complete.");
    }

    #[test]
    fn objective_complete_falls_back_to_an_empty_callsign_never_an_invented_one() {
        // Minor regression: no DTO field spells a herd-wide name. When no
        // roster card is class=="orchestrator", inventing one (e.g. "Herd")
        // would violate VOX-N03 — every spoken token must derive from a real
        // DTO field. Fall back to empty, matching `name_of`'s own
        // absent-from-roster behaviour, rather than authoring a literal.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut done = crate::dto::test_support::empty_arena();
        done.objective.done = 1;
        done.objective.total = 1; // no roster at all — no orchestrator card

        let out = a.observe_snapshot(&done, Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].agent_id, "");
        assert_eq!(out[0].agent_name, "");
        assert_ne!(out[0].agent_name, "Herd");
    }

    #[test]
    fn compose_drops_a_missing_callsign_instead_of_leaving_a_leading_dot() {
        // MUST-FIX 2 (whole-branch review, CONFIRMED-BLOCKER): a roster with
        // no orchestrator-class agent resolves an empty callsign for the
        // objective-complete candidate (see the fallback test above), and
        // `compose` used to build the callsign clause unconditionally —
        // producing ". Mission complete.", a malformed leading-dot fragment
        // that reached a paid `agent-voice say` call, the Voice Log, and
        // VoxStrip's `.line`. Drop the callsign clause entirely when it is
        // empty, exactly the way the task clause is already dropped when
        // `task_title` is `None` — this is the compose-level guard, and
        // `objective_complete_fires_once_on_the_edge_only` /
        // `objective_complete_is_attributed_to_the_orchestrator_when_present`
        // pin the two real call sites (no orchestrator / an orchestrator
        // present) that flow through it.
        let empty_callsign = Candidate {
            agent_id: String::new(),
            agent_name: String::new(),
            verb: "Mission complete".into(),
            task_title: None,
            severity: "ok".into(),
        };
        assert_eq!(compose(&empty_callsign), "Mission complete.");
        assert!(
            !compose(&empty_callsign).starts_with('.'),
            "an empty callsign must never leave a leading-dot fragment"
        );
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
        // The child process for that utterance has exited by the time the
        // next candidate arrives — without this, the in-flight guard (not
        // the cooldown timer) would be what's under test below.
        a.speech_finished();
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 1);
        let out = a.gate(vec![cand("Worker", "Agent down", None)], after);
        assert!(out[0].suppressed.is_none(), "cooldown elapsed → speaks");
    }

    #[test]
    fn gate_does_not_pop_pending_while_a_child_process_is_still_speaking() {
        // Important review finding: `gate`'s cooldown was measured purely
        // from `last_spoke`, stamped at GATE time — not at child-process
        // exit. `agent-voice say` (ElevenLabs synthesis + `afplay`)
        // routinely runs longer than `VOX_COOLDOWN_MS` (2.5s). Concretely:
        // mute for a long stretch while alerts pile up in `pending`, then
        // unmute — the watcher's ~1s failsafe tick now calls `gate`
        // unconditionally even on an empty batch (the fix directly above
        // this one), so every ~1s a NEW backlog item could be popped and
        // handed to `spawn_blocking` while the previous one was still
        // actually playing: two overlapping, both-paid ElevenLabs calls.
        // This test proves `gate` will not report a second `speaking`
        // verdict — i.e. will not pop `pending` — no matter how much
        // wall-clock time has passed, until `speech_finished()` confirms the
        // child process has actually exited.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let first = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert_eq!(first.len(), 1);
        assert!(first[0].suppressed.is_none(), "first candidate speaks");

        // Long past the cooldown window — but the child process has not
        // exited (`speech_finished()` not yet called).
        let well_past_cooldown = t0 + Duration::from_millis(VOX_COOLDOWN_MS * 10);
        let second = a.gate(vec![cand("Worker", "Agent down", None)], well_past_cooldown);
        assert_eq!(second.len(), 1);
        assert_eq!(
            second[0].suppressed,
            Some(Suppress::Speaking),
            "must not start a second, overlapping speech while the first is \
             still in flight, even though the fixed cooldown window has long \
             since elapsed"
        );

        // The real child process exits.
        a.speech_finished();

        // No NEW candidate arrives — mirrors the watcher's ordinary empty
        // tick (VOX-F03: a backlog built up while gated must flush promptly
        // once the gate lifts, not wait for an unrelated new candidate).
        let third = a.gate(Vec::new(), well_past_cooldown + Duration::from_millis(1));
        assert_eq!(third.len(), 1);
        assert!(third[0].suppressed.is_none());
        assert_eq!(third[0].candidate.agent_id, "x"); // cand()'s fixed id
        assert!(third[0].utterance.starts_with("Worker. Agent down."));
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
    fn muting_does_not_burn_the_rolling_minute_budget() {
        // VOX-N09 regression (finding: untested that mute skips the minute
        // window). A long muted stretch must not silently exhaust the
        // per-minute budget so the first unmuted utterance comes back
        // RateCeiling instead of actually speaking.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        for i in 0..(VOX_MAX_PER_MIN + 3) {
            a.gate(
                vec![cand("Coder", "Lease expired", None)],
                t0 + Duration::from_millis(10 * i as u64),
            );
        }
        assert!(
            a.minute.is_empty(),
            "muted candidates must not count toward the ceiling"
        );

        a.muted = false;
        let out = a.gate(
            vec![cand("Worker", "Agent down", None)],
            t0 + Duration::from_millis(10 * (VOX_MAX_PER_MIN as u64 + 3)),
        );
        assert!(
            out.iter().any(|v| v.suppressed.is_none()),
            "unmuted speech must not be blocked by a ceiling mute never should have burned"
        );
    }

    #[test]
    fn a_fully_coalesced_batch_does_not_extend_the_cooldown_clock() {
        // VOX-F04 regression (finding: untested that a coalesced-only call
        // doesn't push `last_spoke` forward). If it did, a continuous stream
        // of coalesced candidates would push the cooldown clock forward
        // forever and mute the announcer permanently.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        let clock_after_speaking = a.last_spoke;

        // Two calls, both inside the cooldown, both fully coalesced.
        a.gate(
            vec![cand("Worker", "Agent down", None)],
            t0 + Duration::from_millis(100),
        );
        a.gate(
            vec![cand("Overlord", "Loop guard", None)],
            t0 + Duration::from_millis(200),
        );
        assert_eq!(
            a.last_spoke, clock_after_speaking,
            "coalescing must not move the cooldown clock"
        );

        // The original utterance's child process has since exited.
        a.speech_finished();

        // Cooldown measured from the ORIGINAL speak time still elapses on
        // schedule and releases the backlog.
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 1);
        let out = a.gate(Vec::new(), after);
        assert!(out.iter().any(|v| v.suppressed.is_none()));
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
                None => {
                    spoken += 1;
                    // Simulate the child process exiting promptly — this
                    // test isolates the rate ceiling, not the in-flight
                    // guard (which has its own dedicated test).
                    a.speech_finished();
                }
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

    #[test]
    fn a_muted_alert_is_still_spoken_once_unmuting_lifts_even_much_later() {
        // Critical finding: onset commit happens at eligibility time inside
        // `observe_snapshot` (unchanged, still required by
        // `a_new_alert_is_eligible_once...`), so the ONLY way a permanently
        // muted standing condition avoids being lost forever is if `gate`
        // retains it across calls instead of discarding it on suppression.
        let mut a = Announcer::new();
        a.muted = true;
        let t0 = Instant::now();
        let muted_out = a.gate(vec![cand("Worker", "Agent down", None)], t0);
        assert_eq!(muted_out[0].suppressed, Some(Suppress::Muted));

        // Muted for a long stretch — no new candidates arrive (the onset key
        // is already held, so `observe_snapshot` produces nothing new), but
        // gate() keeps getting called every tick, as the real watcher does.
        for i in 1..1200u64 {
            let out = a.gate(Vec::new(), t0 + Duration::from_millis(25 * i));
            assert!(out.is_empty(), "no repeated reporting while still muted");
        }

        // Unmuted 30 seconds later: the original alert is finally spoken.
        a.muted = false;
        let out = a.gate(Vec::new(), t0 + Duration::from_secs(30));
        assert_eq!(out.len(), 1, "the backlogged alert is finally announced");
        assert!(out[0].suppressed.is_none());
        assert_eq!(out[0].candidate.agent_id, "x"); // cand()'s fixed id
        assert!(out[0].utterance.starts_with("Worker. Agent down."));
    }

    #[test]
    fn the_plus_n_more_tail_counts_everything_coalesced_since_the_last_utterance_not_just_one_batch(
    ) {
        // Critical finding: at real watcher cadence (25ms ticks), a burst
        // arrives as several SEPARATE `gate` calls, not one batch. The tail
        // on the next spoken utterance must still name the true count.
        let mut a = Announcer::new();
        let t0 = Instant::now();
        let first = a.gate(vec![cand("Coder", "Lease expired", None)], t0);
        assert!(first[0].suppressed.is_none());
        assert!(!first[0].utterance.contains("more"));

        // Four more events, each its own call, each inside the cooldown.
        for (i, name) in ["Worker", "Overlord", "Researcher", "Reviewer"]
            .iter()
            .enumerate()
        {
            let out = a.gate(
                vec![cand(name, "Agent down", None)],
                t0 + Duration::from_millis(25 * (i as u64 + 1)),
            );
            assert_eq!(out[0].suppressed, Some(Suppress::Coalesced));
        }

        // The FIRST utterance's child process has since exited.
        a.speech_finished();

        // Cooldown elapses: the oldest backlogged item speaks, with a tail
        // naming ALL FOUR still-queued events — not zero, and not just
        // whatever arrived in this final call.
        let after = t0 + Duration::from_millis(VOX_COOLDOWN_MS + 200);
        let out = a.gate(vec![cand("Latecomer", "Agent down", None)], after);
        let spoken = out.iter().find(|v| v.suppressed.is_none()).unwrap();
        assert!(
            spoken.utterance.contains("(+4 more)"),
            "expected all 4 backlogged events counted: {}",
            spoken.utterance
        );
        assert!(
            spoken.utterance.starts_with("Worker."),
            "oldest backlogged item wins, not the just-arrived one: {}",
            spoken.utterance
        );
    }

    #[test]
    fn utterances_are_pinned_for_every_spoken_kind() {
        // VOX-N03: speech is user-visible content, so it is pinned exactly like
        // every other rendered value. A wording change must be a deliberate
        // edit here, not a silent drift.
        //
        // `primed(&mut a)` first: an unprimed `Announcer::new()` silently
        // adopts whatever is in the FIRST snapshot it sees as baseline
        // (VOX-F02c) and returns no candidates for it — see
        // `the_first_observation_after_construction_primes_silently` above.
        // Without this, the assertion below would compare against `[]`
        // regardless of wording, which would falsely look like an
        // `alert_verb` regression. This is unrelated to the lease
        // expiring-vs-expired correction — do not read it as one.
        let mut a = Announcer::new();
        primed(&mut a);
        let mut arena = crate::dto::test_support::empty_arena();
        arena.roster = vec![]; // no roster → callsign falls back to the id
        arena.alerts = vec![
            alert("coder-1", "lease", "warn"),
            alert("worker-2", "down", "danger"),
            alert("overlord", "loop", "warn"),
            // `bottleneck` and `idle` are here so this test earns its name:
            // without them "Bottleneck" was pinned by NOTHING
            // (`alert_verb_covers_every_kind_alerts_of_can_emit` only asserts
            // the verb is not the `"Alert"` wildcard, so any other string
            // kept the suite green).
            alert("reviewer-1", "bottleneck", "warn"),
            alert("researcher-1", "idle", "warn"),
        ];
        let said: Vec<String> = a
            .observe_snapshot(&arena, std::time::Instant::now())
            .iter()
            .map(compose)
            .collect();
        assert_eq!(
            said,
            vec![
                "coder-1. Lease expiring.".to_string(),
                "worker-2. Agent down.".to_string(),
                "overlord. Loop guard.".to_string(),
                "reviewer-1. Bottleneck.".to_string(),
                "researcher-1. Agent idle.".to_string(),
            ]
        );
    }
}
