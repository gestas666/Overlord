//! The verb inventory and the doctrine-coverage matcher (P6).
//!
//! This module is deliberately **clap-free** and **filesystem-free** so it
//! compiles under `cargo build --no-default-features` (`gate.sh:10`).

/// Who is meant to run a verb. The classification is fixed by the P6 spec §3,
/// not chosen at implementation time: relabelling a verb to silence a coverage
/// failure also breaks the golden membership test in `mod tests`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// A namespace parent (`task`, `backlog`, …). Not invocable alone; carries
    /// no doctrine obligation.
    Namespace,
    /// The human operator at a terminal (or the GUI/TUI acting for them).
    Operator { reason: &'static str },
    /// Model-facing: must be named in the doctrine corpus of EVERY listed role.
    Agents { roles: &'static [&'static str] },
}

pub struct Verb {
    pub path: &'static str,
    /// Extra literal forms doctrine may legitimately use, matched with
    /// `names_verb_terminal` (spec §5.4). Declared per entry, never inferred.
    pub terminal_aliases: &'static [&'static str],
    /// Tokens that must share the doctrine sentence with the verb (spec §5.4).
    pub required_flags: &'static [&'static str],
    pub audience: Audience,
}

/// Invocable forms clap alone cannot produce. These are NOT rows in ALL_VERBS.
///
/// - `goal`: the clap path `goal` is a namespace PARENT that requires a
///   subcommand; the bare form works only via the argv rewrite outside clap at
///   src/main.rs:489-494, which appends "show" before parsing. It is
///   additionally declared as a terminal alias on the `goal show` row.
/// - `<role>`: `#[command(external_subcommand)]` (src/main.rs:246-247) — genuinely
///   absent from `get_subcommands()`. An alias of `join`.
///
/// The parity test in src/main.rs compares ALL_VERBS to the clap tree with NO
/// subtraction; it pins these two escapes separately so neither becomes dead
/// code unnoticed. Live behavioural pins already exist at tests/cli.rs:113
/// (`drover cto`) and tests/cli.rs:286 (bare `drover goal`).
pub const EXTRA_INVOCABLE_FORMS: &[&str] = &["goal", "<role>"];

/// All five builtin roles, in `roles::BUILTIN_ROLES` order.
const EVERY_ROLE: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];
/// The four poolable roles — `--role` is validated against every role *minus*
/// `orchestrator` and the supervisor (`docs/dispatch.md:33-37`), so any of them
/// can be dispatched a task it must claim.
const POOLABLE_ROLES: &[&str] = &["worker", "coder", "reviewer", "researcher"];
const ORCHESTRATOR_ONLY: &[&str] = &["orchestrator"];

/// Every clap path drover ships, sorted by `path`, each mapped to the audience
/// meant to run it. Transcribed from spec §3 — the classification is fixed
/// there, not chosen here, and the golden membership test in `mod tests` turns
/// any reclassification into a reviewable diff rather than a silent rebalance.
pub const ALL_VERBS: &[Verb] = &[
    Verb {
        path: "agents",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "ask",
        terminal_aliases: &[],
        required_flags: &["--as"],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "backlog",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "backlog add",
        terminal_aliases: &[],
        required_flags: &["--as"],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "backlog hold",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Parks an item out of the queue; the operator's steering lever over what runs next (`main.rs:2032`).",
        },
    },
    Verb {
        path: "backlog list",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Backlog curation: the operator's queue view, including items no agent may start (`main.rs:2126`).",
        },
    },
    Verb {
        path: "backlog mode",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Sets the run or project feed mode, `--project` editing `.drover/drover.yml` (`main.rs:2152-2153`).",
        },
    },
    Verb {
        path: "backlog move",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reorders the queue — order in the file IS the priority (`README.md:149`).",
        },
    },
    Verb {
        path: "backlog next",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Settles the active item and starts exactly one more — the manual-mode override of the supervisor's own pass (`herd/backlog.rs:181`).",
        },
    },
    Verb {
        path: "backlog release",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Returns a retargeted item to the queue; printed to agents labelled \"(operator: …)\" (`main.rs:778`).",
        },
    },
    Verb {
        path: "backlog resume",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The explicit human gate that promotes agent-queued (`held`) work to `pending` (`docs/backlog.md:146-147`).",
        },
    },
    Verb {
        path: "backlog rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Destructively drops a queued item; curation authority over work the herd did not create (`main.rs:2000-2012`).",
        },
    },
    Verb {
        path: "backlog show",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "backlog status",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reports the effective mode and its source — operator instructions, not herd state (`main.rs:2126,2129`).",
        },
    },
    Verb {
        path: "clean",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Deletes `herd.db` and every session token, invalidating all agents including the caller (`main.rs:3182`).",
        },
    },
    Verb {
        path: "cleanup",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Uninstaller for `setup`; removes the slash-command files from the operator's `$HOME` (`main.rs:244-245`).",
        },
    },
    Verb {
        path: "config",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Dumps the project config `.drover/drover.yml`; zero args, zero caller identity (`main.rs:217-218`).",
        },
    },
    Verb {
        path: "create",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Same `cmd_goal_mode` pathway as `plan`, differing only in the mode string (`main.rs:564`).",
        },
    },
    Verb {
        path: "dash",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Full-screen ratatui TUI in raw mode; an agent has no terminal to render into (`tui/mod.rs:99`).",
        },
    },
    Verb {
        path: "digest",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "dispatch",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "dispatch mode",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Run-wide scheduling policy; the orchestrator is doctrinally a reader of the mode (`orchestrator.md:35`).",
        },
    },
    Verb {
        path: "dispatch status",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "doctor",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Host-machine and herd diagnostics with an exit-code contract written for a human or CI (`docs/doctor.md:9-14`).",
        },
    },
    // Sorted position, not intuition: byte order puts `down` between `doctor`
    // and `export` (`inventory_paths_are_unique_and_sorted` enforces it), which
    // is nowhere near the `dash`/`up` verbs it belongs with conceptually.
    Verb {
        path: "down",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Closes every pane the herd owns and archives every agent — an agent running it would kill its own pane, and its teammates', mid-mission (`herd.rs:teardown_panes`).",
        },
    },
    Verb {
        path: "export",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Telemetry plumbing; also runs automatically each herder tick, so an agent invoking it adds nothing (`README.md: Observability — `drover export [--flush]``).",
        },
    },
    Verb {
        path: "gate",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "gate approve",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The human checkpoint — approving your own gate voids the gate's entire purpose (`docs/dispatch.md:134-135`).",
        },
    },
    Verb {
        path: "gate hold",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Inverse of `gate approve`; the same human-checkpoint authority (`main.rs:397-398`).",
        },
    },
    Verb {
        path: "goal",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "goal done",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "goal set",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Hardcodes `\"human\"` provenance; an agent calling it forges operator attribution (`main.rs:1792`). See §6.4.",
        },
    },
    Verb {
        path: "goal show",
        terminal_aliases: &["goal"],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "herd",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Launches the supervisor loop itself; agents are its subjects, not its callers (`herd.rs:1936-1941`).",
        },
    },
    Verb {
        path: "history",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "inbox",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "\"The operator's inbox\" (`main.rs:2836`) — the destination of `ask`, not a herd-side read.",
        },
    },
    Verb {
        path: "init",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "join",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "leave",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Archives an agent by id with no caller identity and no session check (`main.rs:1066-1073`); the positional is the target, not the caller. See §7.",
        },
    },
    Verb {
        path: "loadout",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "loadout gear",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Lists the operator's available host gear; no args, no herd scope at all (`main.rs:451-452`).",
        },
    },
    Verb {
        path: "loadout gear-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reads the operator's own `~/.claude.json` — a host-machine resource, not a herd one (`main.rs:942-961`).",
        },
    },
    Verb {
        path: "loadout gear-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes host-machine gear from a class; same host-side authority as `gear-add` (`main.rs:449-450`).",
        },
    },
    Verb {
        path: "loadout list",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Class-scoped pre-spawn configuration; the CLI itself points at `drover dash`'s armory to edit it (`main.rs:824`).",
        },
    },
    Verb {
        path: "loadout perk-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Perks are prompt text injected into agents at join, so their author is by definition not an agent (`main.rs:814-816`).",
        },
    },
    Verb {
        path: "loadout perk-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes an injected perk by index — the same pre-spawn authorship as `perk-add` (`main.rs:445-446`).",
        },
    },
    Verb {
        path: "loadout set",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Rewrites what a whole class spawns with, before any agent of it exists (`main.rs:418-442`).",
        },
    },
    Verb {
        path: "loadout show",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reads a class's loadout, not an agent's — there is no agent-scoped form (`main.rs:416-417`).",
        },
    },
    Verb {
        path: "loadout subagent-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Adds a subagent definition the spawned CLI receives at launch — pre-spawn only (`main.rs:453-454`).",
        },
    },
    Verb {
        path: "loadout subagent-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes a pre-spawn subagent definition from a class (`main.rs:455-456`).",
        },
    },
    Verb {
        path: "loadout subagents",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Lists the bundled subagent definitions available to spawn with; no args (`main.rs:457-458`).",
        },
    },
    Verb {
        path: "nudge",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Injects text into another agent's pane from the supervisor; the positional is the target (`herd.rs:nudge_agent`).",
        },
    },
    Verb {
        path: "pending",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "plan",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Sets the goal as the supervisor and briefs the orchestrator — its recipient cannot be its caller (`herd.rs:publish_goal`).",
        },
    },
    Verb {
        path: "prompt",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Sends a scoped directive to the orchestrator from the supervisor (`herd.rs:send_prompt_directive`).",
        },
    },
    Verb {
        path: "receive",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "reply",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Hard-refuses any message not addressed to the supervisor, precisely so it cannot forge agent mail (`main.rs:2901-2907`).",
        },
    },
    Verb {
        path: "respawn",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Requires a pane host and re-arms a pane — impossible and meaningless from inside one (`herd.rs:respawn_agent`).",
        },
    },
    Verb {
        path: "roles",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "send",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "setup",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Writes the slash-command doctrine into the operator's `$HOME` — it is the verb that creates agent doctrine (`setup.rs:17`).",
        },
    },
    Verb {
        path: "stats",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Operator reporting over the whole herd; no caller identity and no per-agent scope (`main.rs:158-166`).",
        },
    },
    Verb {
        path: "tail",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The operator's chronicle view — named in-code as an operator surface (`main.rs:2241-2243`).",
        },
    },
    Verb {
        path: "task",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Namespace,
    },
    Verb {
        path: "task block",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Agentless by design: \"no agent did this, you did\" (`docs/dep-editing.md:89`). C1.",
        },
    },
    Verb {
        path: "task cancel",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Destructive and cascading (it cancels dependents) with no caller identity (`main.rs:1603-1607`).",
        },
    },
    Verb {
        path: "task claim",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: POOLABLE_ROLES,
        },
    },
    Verb {
        path: "task create",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "task done",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: POOLABLE_ROLES,
        },
    },
    Verb {
        path: "task fail",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: &["reviewer", "orchestrator"],
        },
    },
    Verb {
        path: "task list",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "task pass",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: &["reviewer"],
        },
    },
    Verb {
        path: "task ready",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "task requeue",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents {
            roles: ORCHESTRATOR_ONLY,
        },
    },
    Verb {
        path: "task show",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Agents { roles: EVERY_ROLE },
    },
    Verb {
        path: "task unblock",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The inverse edit, equally agentless; `task_dep_removed` records that an operator removed it (`docs/dep-editing.md:86`).",
        },
    },
    Verb {
        path: "team",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Selects a pre-spawn roster template by name; a spawn-time concern with no caller (`main.rs:223-224`).",
        },
    },
    Verb {
        path: "teams",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Lists the roster templates `up --team` selects from — pre-spawn configuration (`main.rs:221-222`).",
        },
    },
    Verb {
        path: "up",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Attaches a TTY and spawns the whole roster's panes — an agent running it forks a second herd (`herd.rs:up (TmuxHost::attach)`).",
        },
    },
];

/// Collapse every whitespace run to a single space, so a verb split across a
/// wrapped doctrine line still matches.
fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_word_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-'
}

/// Byte offsets just past every boundary-valid occurrence of `drover <form>`.
fn match_ends(haystack: &str, form: &str) -> Vec<usize> {
    let needle = format!("drover {form}");
    let bytes = haystack.as_bytes();
    let mut ends = Vec::new();
    let mut from = 0usize;
    while let Some(offset) = haystack[from..].find(&needle) {
        let start = from + offset;
        let end = start + needle.len();
        // `needle` is ASCII and `start` is a char boundary, so `end` is too.
        let left_ok = start == 0 || !is_word_byte(bytes[start - 1]);
        let right_ok = bytes.get(end).is_none_or(|&c| !is_word_byte(c));
        if left_ok && right_ok {
            ends.push(end);
        }
        from = end;
    }
    ends
}

/// Does `text` name `drover <form>` as a verb (not as prose)?
///
/// Both boundaries are load-bearing. Without the right one,
/// `src/roles/worker.md:4` — "The drover nudges you if you stall." — scores as
/// coverage for `drover nudge`.
pub fn names_verb(text: &str, form: &str) -> bool {
    !match_ends(&normalize(text), form).is_empty()
}

/// Like `names_verb`, but the form must be TERMINAL — not followed by a further
/// path segment. Declared aliases use this.
///
/// ⚠ Without it the sole alias in the inventory is unsound: after matching
/// `drover goal` in `` `drover goal done "<summary>"` `` the next byte is a
/// space, which passes an ordinary boundary test, so `orchestrator.md:76` would
/// credit `goal show`. Proven true of the naive matcher during pre-code review.
pub fn names_verb_terminal(text: &str, form: &str) -> bool {
    let haystack = normalize(text);
    match_ends(&haystack, form)
        .into_iter()
        .any(|end| haystack.as_bytes().get(end).is_some_and(|&c| c != b' '))
}

/// Like `names_verb`, but every token in `required` must also appear in the
/// same doctrine sentence as the verb. Used for the two SAFETY obligations
/// (`backlog add` and `ask` must be taught WITH `--as`) — spec §5.4.
pub fn names_verb_with(text: &str, form: &str, required: &[&str]) -> bool {
    let haystack = normalize(text);
    match_ends(&haystack, form).into_iter().any(|end| {
        let rest = &haystack[end..];
        let sentence = rest.split_once(". ").map_or(rest, |(head, _)| head);
        required.iter().all(|tok| sentence.contains(tok))
    })
}

/// The doctrine a model in `role` actually reads at ship time (spec §4).
///
/// `JOIN_BODY` is universal — the slash-command body every agent expands before
/// joining. The three `BRIEF_*` lines are appended unconditionally in
/// `herd::brief_orchestrator` (src/herd.rs:278-282) and reach the orchestrator
/// ONLY, so they count for that role alone.
///
/// Deliberately EXCLUDED (spec §4): `mode_brief` (src/herd.rs:272-275) is
/// conditional on goal mode and the backlog-item line (:285) on an active item —
/// neither can satisfy an unconditional obligation; loadout perks are
/// operator-authored and empty by default; and `init::DROVER_AGENT_INSTRUCTIONS`
/// is role-agnostic and lives in user-editable repo files.
///
/// Panics on a non-builtin role — `every_obligated_role_is_a_builtin` (Task 2)
/// guarantees that cannot happen from the inventory.
pub fn doctrine_corpus(role: &str) -> String {
    let mut text = crate::roles::default_role_prompt(role)
        .expect("doctrine_corpus is defined for builtin roles only");
    text.push('\n');
    text.push_str(crate::setup::JOIN_BODY);
    if crate::roles::canonical_role(role) == "orchestrator" {
        for line in [
            crate::herd::BRIEF_ASK_LINE,
            crate::herd::BRIEF_BACKLOG_LINE,
            crate::herd::BRIEF_DISPATCH_LINE,
        ] {
            text.push('\n');
            text.push_str(line);
        }
    }
    text
}

/// Every (verb, role) obligation the inventory implies.
pub fn obligations() -> Vec<(&'static Verb, &'static str)> {
    let mut out = Vec::new();
    for v in ALL_VERBS {
        if let Audience::Agents { roles } = v.audience {
            for role in roles {
                out.push((v, *role));
            }
        }
    }
    out
}

/// Is this obligation satisfied by the role's shipped doctrine?
///
/// `required_flags` binds the ALIAS branch too. An earlier version let a
/// terminal alias satisfy the obligation without the flag, so a safety
/// obligation could have been met by a flagless alias — latent today (the only
/// alias, `goal`, is on `goal show`, which requires no flag) but a trap for the
/// next entry that carries both.
pub fn obligation_met(verb: &Verb, role: &str) -> bool {
    let corpus = doctrine_corpus(role);
    let named = |form: &str, terminal: bool| -> bool {
        if verb.required_flags.is_empty() {
            if terminal {
                names_verb_terminal(&corpus, form)
            } else {
                names_verb(&corpus, form)
            }
        } else {
            names_verb_with(&corpus, form, verb.required_flags)
                && (!terminal || names_verb_terminal(&corpus, form))
        }
    };
    named(verb.path, false) || verb.terminal_aliases.iter().any(|a| named(a, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matcher_requires_a_right_word_boundary() {
        // The exact false positive measured in grounding (src/roles/worker.md:4).
        assert!(!names_verb("The drover nudges you if you stall.", "nudge"));
        assert!(names_verb("Run `drover nudge <agent>` now.", "nudge"));
    }

    #[test]
    fn matcher_requires_a_left_word_boundary() {
        assert!(!names_verb("run xdrover nudge now", "nudge"));
    }

    #[test]
    fn matcher_skips_a_boundary_miss_and_finds_a_later_hit() {
        // Exercises the rescan: the first occurrence fails the boundary check.
        assert!(names_verb("drover nudges, then `drover nudge w1`", "nudge"));
    }

    #[test]
    fn matcher_is_literal_not_alternation() {
        // JOIN_BODY historically wrote `drover task pass|fail <you> …`. Task 5
        // rewrites doctrine to name verbs literally rather than teaching the
        // matcher to parse alternations.
        assert!(!names_verb(
            "`drover task pass|fail <you> <task-id>`",
            "task fail"
        ));
        assert!(names_verb(
            "`drover task pass|fail <you> <task-id>`",
            "task pass"
        ));
    }

    #[test]
    fn boundary_rejects_a_hyphenated_continuation() {
        // The `c == b'-'` clause of `is_word_byte`. Without it, a hyphenated
        // longer token would score its own prefix as a verb.
        assert!(!names_verb(
            "see `drover task-list-legacy` (removed)",
            "task"
        ));
        assert!(names_verb("see `drover task list`", "task list"));
    }

    #[test]
    fn matcher_spans_a_wrapped_doctrine_line() {
        // `normalize` collapses newlines, so a verb broken across a wrapped
        // markdown line still scores. Real briefs wrap at ~72 columns.
        assert!(names_verb(
            "queue it with `drover backlog\n  show <item-id>` any time",
            "backlog show"
        ));
    }

    #[test]
    fn a_namespace_parent_never_scores_its_leaves() {
        // spec §5.4's sixth rule. `orchestrator.md` says "`drover task …` for
        // all tracked work" — a bare namespace mention that teaches no leaf.
        let text = "- `drover task …` for all tracked work; `send` is chatter.";
        for leaf in ["task create", "task claim", "task block"] {
            assert!(
                !names_verb(text, leaf),
                "{leaf} scored off a bare namespace"
            );
        }
    }

    #[test]
    fn terminal_alias_rejects_a_following_subcommand() {
        // Verbatim src/roles/orchestrator.md:76 — must NOT credit `goal show`.
        assert!(!names_verb_terminal(
            "1. `drover goal done \"<one-paragraph summary>\"`",
            "goal"
        ));
        // Verbatim src/setup.rs:62 — must credit it.
        assert!(names_verb_terminal(
            "Run `drover goal` to see the mission.",
            "goal"
        ));
        // Verbatim src/roles/orchestrator.md:8.
        assert!(names_verb_terminal(
            "1. Read the goal AND its mode: `drover goal`. Modes:",
            "goal"
        ));
    }

    #[test]
    fn required_flag_must_share_the_sentence() {
        assert!(names_verb_with(
            "capture it with `drover backlog add \"<title>\" --as <your-id>`",
            "backlog add",
            &["--as"]
        ));
        assert!(!names_verb_with(
            "capture it with `drover backlog add \"<title>\"`. Pass --as later.",
            "backlog add",
            &["--as"]
        ));
    }

    /// Spec §3, transcribed. This is the ANTI-RELABEL guard: counts alone let an
    /// implementer move `ask` to Operator and promote an operator verb to keep
    /// 24/48 intact while erasing four real failures. A diff here is reviewable.
    const GOLDEN_AGENT_FACING: &[(&str, &[&str])] = &[
        (
            "agents",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "ask",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "backlog add",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        ("backlog show", &["orchestrator"]),
        ("digest", &["orchestrator"]),
        ("dispatch status", &["orchestrator"]),
        ("goal done", &["orchestrator"]),
        (
            "goal show",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "history",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "init",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "join",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "pending",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "receive",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "roles",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        (
            "send",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        ("task claim", &["worker", "coder", "reviewer", "researcher"]),
        ("task create", &["orchestrator"]),
        ("task done", &["worker", "coder", "reviewer", "researcher"]),
        ("task fail", &["reviewer", "orchestrator"]),
        (
            "task list",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
        ("task pass", &["reviewer"]),
        ("task ready", &["orchestrator"]),
        ("task requeue", &["orchestrator"]),
        (
            "task show",
            &["orchestrator", "worker", "coder", "reviewer", "researcher"],
        ),
    ];

    #[test]
    fn agent_facing_membership_matches_the_spec() {
        let actual: Vec<(&str, Vec<&str>)> = ALL_VERBS
            .iter()
            .filter_map(|v| match v.audience {
                Audience::Agents { roles } => Some((v.path, roles.to_vec())),
                _ => None,
            })
            .collect();
        let expected: Vec<(&str, Vec<&str>)> = GOLDEN_AGENT_FACING
            .iter()
            .map(|(p, r)| (*p, r.to_vec()))
            .collect();
        assert_eq!(
            actual, expected,
            "agent-facing classification drifted from spec §3"
        );
    }

    #[test]
    fn inventory_counts_are_pinned() {
        let ns = ALL_VERBS
            .iter()
            .filter(|v| v.audience == Audience::Namespace)
            .count();
        let op = ALL_VERBS
            .iter()
            .filter(|v| matches!(v.audience, Audience::Operator { .. }))
            .count();
        let ag = ALL_VERBS
            .iter()
            .filter(|v| matches!(v.audience, Audience::Agents { .. }))
            .count();
        assert_eq!(ALL_VERBS.len(), 79, "clap path count");
        assert_eq!(ns, 6, "namespace parents");
        assert_eq!(ag, 24, "agent-facing paths");
        assert_eq!(op, 49, "operator-only paths");
        assert_eq!(EXTRA_INVOCABLE_FORMS.len(), 2);
    }

    #[test]
    fn operator_reasons_are_substantive_cited_and_distinct() {
        let mut seen: Vec<&str> = Vec::new();
        for v in ALL_VERBS {
            if let Audience::Operator { reason } = v.audience {
                assert!(
                    reason.contains(".rs:") || reason.contains(".md:"),
                    "{}: reason must cite file:line evidence: {reason:?}",
                    v.path
                );
                assert!(!seen.contains(&reason), "{}: duplicated reason", v.path);
                seen.push(reason);
            }
        }
    }

    #[test]
    fn inventory_paths_are_unique_and_sorted() {
        let paths: Vec<&str> = ALL_VERBS.iter().map(|v| v.path).collect();
        let mut sorted = paths.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(paths, sorted, "ALL_VERBS must be sorted and duplicate-free");
    }

    #[test]
    fn every_obligated_role_is_a_builtin() {
        // Guards doctrine_corpus's `expect`: a typo'd role would otherwise be a
        // silent downgrade to a JOIN_BODY-only corpus.
        for v in ALL_VERBS {
            if let Audience::Agents { roles } = v.audience {
                for role in roles {
                    assert!(
                        crate::roles::BUILTIN_ROLES.contains(role),
                        "{}: unknown role {role}",
                        v.path
                    );
                }
            }
        }
    }

    #[test]
    fn obligation_count_is_pinned() {
        assert_eq!(obligations().len(), 83);
    }

    #[test]
    fn every_model_facing_verb_is_named_in_its_roles_doctrine() {
        let missing: Vec<String> = obligations()
            .into_iter()
            .filter(|(v, role)| !obligation_met(v, role))
            .map(|(v, role)| {
                format!(
                    "`drover {}` is not named in {role} doctrine \
                     (src/roles/{role}.md, JOIN_BODY, or the BRIEF_* carriers)",
                    v.path
                )
            })
            .collect();
        assert!(
            missing.is_empty(),
            "{} model-facing verb(s) unreachable:\n  {}",
            missing.len(),
            missing.join("\n  ")
        );
    }

    #[test]
    fn safety_flag_obligations_are_taught_with_their_flag() {
        // Not merely a naming obligation: an `--as`-less `backlog add` records
        // the item as the OPERATOR's and it auto-starts unattended (spec §4).
        for path in ["backlog add", "ask"] {
            let v = ALL_VERBS.iter().find(|v| v.path == path).expect("in table");
            assert_eq!(v.required_flags, &["--as"], "{path} must require --as");
            for role in crate::roles::BUILTIN_ROLES {
                assert!(
                    names_verb_with(&doctrine_corpus(role), path, &["--as"]),
                    "{role} doctrine teaches `drover {path}` without --as"
                );
            }
        }
    }
}
