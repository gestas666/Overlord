//! The verb inventory and the doctrine-coverage matcher (P6).
//!
//! This module is deliberately **clap-free** and **filesystem-free** so it
//! compiles under `gate.sh`'s `cargo build --no-default-features` stage.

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
///   subcommand; the bare form works only via the argv rewrite outside clap
///   that runs just before `src/main.rs:Cli::parse_from` and appends "show".
///   It is additionally declared as a terminal alias on the `goal show` row.
/// - `<role>`: `#[command(external_subcommand)]` (`src/main.rs:external_subcommand`) — genuinely
///   absent from `get_subcommands()`. An alias of `join`.
///
/// The parity test in src/main.rs compares ALL_VERBS to the clap tree with NO
/// subtraction; it pins these two escapes separately so neither becomes dead
/// code unnoticed. Live behavioural pins already exist in
/// `tests/cli.rs:unknown_subcommand_joins_as_that_role` (`drover cto`) and
/// `tests/cli.rs:goal_flow_and_stats` (bare `drover goal`).
pub const EXTRA_INVOCABLE_FORMS: &[&str] = &["goal", "<role>"];

/// All five builtin roles, in `roles::BUILTIN_ROLES` order.
const EVERY_ROLE: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];
/// The four poolable roles — `--role` is validated against every role *minus*
/// `orchestrator` and the supervisor (`docs/dispatch.md: ## Pooled tasks`), so any of them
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
        // `--default` joined `--as` as a SAFETY flag in E2E-01-8: `ask` now
        // blocks, and a blocking call with no fallback is what let one
        // unanswered question hold the herd for four hours past its ceiling
        // (`main.rs:cmd_ask` refuses the pair). Doctrine that taught `ask`
        // without it would teach a command the CLI rejects.
        path: "ask",
        terminal_aliases: &[],
        required_flags: &["--as", "--default"],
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
            reason: "Parks an item out of the queue; the operator's steering lever over what runs next (`main.rs:BacklogCommand::Hold`).",
        },
    },
    Verb {
        path: "backlog list",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Backlog curation: the operator's queue view, including items no agent may start (`main.rs:BacklogCommand::List`).",
        },
    },
    Verb {
        path: "backlog mode",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Sets the run or project feed mode, `--project` editing `.drover/drover.yml` (`main.rs:BacklogCommand::Mode`).",
        },
    },
    Verb {
        path: "backlog move",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reorders the queue — order in the file IS the priority (`README.md: ## The backlog`).",
        },
    },
    Verb {
        path: "backlog next",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Settles the active item and starts exactly one more — the manual-mode override of the supervisor's own pass (`herd/backlog.rs:advance_backlog`).",
        },
    },
    Verb {
        path: "backlog release",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Returns a retargeted item to the queue; printed to agents labelled \"(operator: …)\" (`main.rs:ItemPointer::Disowned`).",
        },
    },
    Verb {
        path: "backlog resume",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The explicit human gate that promotes agent-queued (`held`) work to `pending` (`docs/backlog.md: ## Who may queue work`).",
        },
    },
    Verb {
        path: "backlog rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Destructively drops a queued item; curation authority over work the herd did not create (`main.rs:BacklogCommand::Rm`).",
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
            reason: "Reports the effective mode and its source — operator instructions, not herd state (`main.rs:BacklogCommand::Status`).",
        },
    },
    Verb {
        path: "clean",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Deletes `herd.db` and every session token, invalidating all agents including the caller (`main.rs:cmd_clean`).",
        },
    },
    Verb {
        path: "cleanup",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Uninstaller for `setup`; removes the slash-command files from the operator's `$HOME` (`main.rs:Command::Cleanup`).",
        },
    },
    Verb {
        path: "config",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Dumps the project config `.drover/drover.yml`; zero args, zero caller identity (`main.rs:Command::Config`).",
        },
    },
    Verb {
        path: "create",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Same `cmd_goal_mode` pathway as `plan`, differing only in the mode string (`main.rs:Command::Create`).",
        },
    },
    Verb {
        path: "dash",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Full-screen ratatui TUI in raw mode; an agent has no terminal to render into (`tui/mod.rs:ratatui::init`).",
        },
    },
    Verb {
        path: "deadline",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Sets or removes the hard wall-clock ceiling on the herd's own spend — an agent able to raise or clear the limit it runs under is not bounded by one (`herd.rs:META_DEADLINE_AT`).",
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
            reason: "Run-wide scheduling policy; the orchestrator is doctrinally a reader of the mode (`orchestrator.md: ## Pooling the ready frontier`).",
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
            reason: "Host-machine and herd diagnostics with an exit-code contract written for a human or CI (`docs/doctor.md: ## The contract: WARN advises, FAIL exits non-zero`).",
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
            reason: "Telemetry plumbing; also runs automatically each herder tick, so an agent invoking it adds nothing (`README.md: ## Observability`).",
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
            reason: "The human checkpoint — approving your own gate voids the gate's entire purpose (`docs/dispatch.md: ## Gates (steering)`).",
        },
    },
    Verb {
        path: "gate hold",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Inverse of `gate approve`; the same human-checkpoint authority (`main.rs:GateCommand::Hold`).",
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
            reason: "Hardcodes `\"human\"` provenance; an agent calling it forges operator attribution (`main.rs:cmd_goal`). See §6.4.",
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
            reason: "Launches the supervisor loop itself; agents are its subjects, not its callers (`herd.rs:herd_loop`).",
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
            reason: "\"The operator's inbox\" (`main.rs:cmd_inbox`) — the destination of `ask`, not a herd-side read.",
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
            reason: "Archives an agent by id with no caller identity and no session check (`main.rs:cmd_leave`); the positional is the target, not the caller. See §7.",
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
            reason: "Lists the operator's available host gear; no args, no herd scope at all (`main.rs:LoadoutCommand::Gear`).",
        },
    },
    Verb {
        path: "loadout gear-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reads the operator's own `~/.claude.json` — a host-machine resource, not a herd one (`main.rs:LoadoutCommand::GearAdd`).",
        },
    },
    Verb {
        path: "loadout gear-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes host-machine gear from a class; same host-side authority as `gear-add` (`main.rs:LoadoutCommand::GearRm`).",
        },
    },
    Verb {
        path: "loadout list",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Class-scoped pre-spawn configuration; the CLI itself points at `drover dash`'s armory to edit it (`main.rs:LoadoutCommand::List`).",
        },
    },
    Verb {
        path: "loadout perk-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Perks are prompt text injected into agents at join, so their author is by definition not an agent (`main.rs:cmd_join`).",
        },
    },
    Verb {
        path: "loadout perk-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes an injected perk by index — the same pre-spawn authorship as `perk-add` (`main.rs:LoadoutCommand::PerkRm`).",
        },
    },
    Verb {
        path: "loadout set",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Rewrites what a whole class spawns with, before any agent of it exists (`main.rs:LoadoutCommand::Set`).",
        },
    },
    Verb {
        path: "loadout show",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Reads a class's loadout, not an agent's — there is no agent-scoped form (`main.rs:LoadoutCommand::Show`).",
        },
    },
    Verb {
        path: "loadout subagent-add",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Adds a subagent definition the spawned CLI receives at launch — pre-spawn only (`main.rs:LoadoutCommand::SubagentAdd`).",
        },
    },
    Verb {
        path: "loadout subagent-rm",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Removes a pre-spawn subagent definition from a class (`main.rs:LoadoutCommand::SubagentRm`).",
        },
    },
    Verb {
        path: "loadout subagents",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Lists the bundled subagent definitions available to spawn with; no args (`main.rs:LoadoutCommand::Subagents`).",
        },
    },
    Verb {
        path: "nudge",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Injects text into another agent's pane from the supervisor; the positional is the target (`herd.rs:nudge_now`).",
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
            reason: "Hard-refuses any message not addressed to the supervisor, precisely so it cannot forge agent mail (`main.rs:cmd_reply`).",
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
            reason: "Writes the slash-command doctrine into the operator's `$HOME` — it is the verb that creates agent doctrine (`setup.rs:run_setup`).",
        },
    },
    Verb {
        path: "stats",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Operator reporting over the whole herd; no caller identity and no per-agent scope (`main.rs:cmd_stats`).",
        },
    },
    Verb {
        path: "tail",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "The operator's chronicle view — named in-code as an operator surface (`main.rs:warn_if_broke_stale`).",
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
            reason: "Agentless by design: \"no agent did this, you did\"; `task_blocked` records that an operator added the edge (`docs/dep-editing.md:task_blocked`). C1.",
        },
    },
    Verb {
        path: "task cancel",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Destructive and cascading (it cancels dependents) with no caller identity (`main.rs:TaskCommand::Cancel`).",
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
            reason: "The inverse edit, equally agentless; `task_dep_removed` records that an operator removed it (`docs/dep-editing.md:task_dep_removed`).",
        },
    },
    Verb {
        path: "team",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Selects a pre-spawn roster template by name; a spawn-time concern with no caller (`main.rs:Command::Team`).",
        },
    },
    Verb {
        path: "teams",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Lists the roster templates `up --team` selects from — pre-spawn configuration (`main.rs:Command::Teams`).",
        },
    },
    Verb {
        path: "up",
        terminal_aliases: &[],
        required_flags: &[],
        audience: Audience::Operator {
            reason: "Attaches a TTY and spawns the whole roster's panes — an agent running it forks a second herd (`herd.rs:pub fn up`, `host.rs:pub fn attach`).",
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
/// `src/roles/worker.md: The drover nudges you if you stall.` scores as
/// coverage for `drover nudge`.
pub fn names_verb(text: &str, form: &str) -> bool {
    !match_ends(&normalize(text), form).is_empty()
}

/// Like `names_verb`, but the form must be TERMINAL — not followed by a further
/// path segment. Declared aliases use this.
///
/// ⚠ Without it the sole alias in the inventory is unsound: after matching
/// `drover goal` in `` `drover goal done "<summary>"` `` the next byte is a
/// space, which passes an ordinary boundary test, so `orchestrator.md: ## Finishing` would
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

/// Levenshtein distance, capped: returns `None` as soon as it is provably > 1.
///
/// Only the "did you mean" check below uses it, and that check only ever cares
/// about distance 1, so the full matrix is never needed — but the early exit is
/// not the reason it is capped. The CAP IS THE POLICY, and it lives here so it
/// cannot be loosened by accident somewhere else.
fn distance_at_most_1(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (long, short) = if a.len() >= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if long.len() - short.len() > 1 {
        return false;
    }
    // One walk with at most one allowed divergence: on a mismatch, either both
    // advance (a substitution) or only `long` does (an insertion). Equal lengths
    // can only ever be substitutions, so the branch is decided by the lengths.
    let mut edits = 0;
    let (mut i, mut j) = (0, 0);
    while i < long.len() && j < short.len() {
        if long[i] == short[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        if long.len() == short.len() {
            i += 1;
            j += 1;
        } else {
            i += 1;
        }
    }
    edits + (long.len() - i) + (short.len() - j) <= 1
}

/// The verb a mistyped token was probably meant to be, if any.
///
/// ## Why this exists
///
/// Joining is `drover <id>` via clap's `external_subcommand`
/// (`src/main.rs:Command::External`), so **every token drover does not recognise
/// is a valid join**. In the first live run an operator typed `drover tasks` —
/// the plural of a real verb — and it registered a SIXTH agent in a running
/// four-agent herd. `doctor --herd` then printed seven OKs with the phantom
/// sitting among them. Nothing failed; the herd simply grew a member nobody
/// composed (E2E-01-7).
///
/// P7 met the same defect one word at a time: `drover down` used to fall through
/// to `cmd_join` and print "Joined as down (role: down)", and the fix was to
/// make `down` a real verb. That reclaimed exactly one token. This is the
/// general form of it — every top-level path in [`ALL_VERBS`]
/// now defends its own neighbourhood, and a verb added later is covered the day
/// it is added, because the inventory is the source and the gate keeps the
/// inventory equal to the clap tree.
///
/// ## Why distance 1, and not 2
///
/// Measured against the inventory rather than guessed. Distance 1 catches every
/// realistic slip — `tasks`→`task`, `dow`→`down`, `docter`→`doctor`,
/// `replys`→`reply`, `goals`→`goal`, `plans`→`plan`, `creates`→`create`,
/// `stat`→`stats` — and among plausible role names collides only with
/// `judge`→`nudge`. Distance 2 would additionally refuse `qa`, `ops`, `pm`,
/// `lead` and `docs`, all of which are ordinary things to call an agent, and
/// buys only rarer transposition typos in return. The trade is not symmetric,
/// but it is not free either, which is why the escape hatch is named in the
/// refusal: `drover join <id> --role <role>` states the intent explicitly and is
/// never second-guessed.
///
/// ## What this does NOT close
///
/// A token that resembles no verb at all — `drover tsk`, `drover statuz` — still
/// joins silently. The discriminator here is "looks like a verb", which is the
/// only structural signal separating a typo from a deliberate `drover cto`. The
/// remaining general case is a detection problem, not a parsing one: an agent
/// registered outside the composed roster is what `doctor --herd` should notice.
///
/// Compares against TOP-LEVEL paths only. `backlog add` is not reachable as a
/// bare token, and its first segment `backlog` is already in the set.
pub fn nearest_verb(token: &str) -> Option<&'static str> {
    // Two-character tokens have too many neighbours at distance 1 to judge
    // ("up" would swallow "ip", "op", "us"), and no verb that short is worth
    // defending — `up` is one keystroke from correct anyway.
    if token.chars().count() < 3 {
        return None;
    }
    ALL_VERBS
        .iter()
        .map(|v| v.path.split(' ').next().unwrap_or(v.path))
        .find(|top| *top != token && distance_at_most_1(token, top))
}

/// The doctrine a model in `role` actually reads at ship time (spec §4).
///
/// `JOIN_BODY` is universal — the slash-command body every agent expands before
/// joining. The three `BRIEF_*` lines are appended unconditionally in
/// `src/herd.rs:brief_orchestrator` and reach the orchestrator ONLY, so they
/// count for that role alone.
///
/// Deliberately EXCLUDED (spec §4): `src/herd.rs:mode_brief` is conditional on
/// goal mode, and the backlog-item line beside it on an active item —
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

    /// The measured typo: `drover tasks` registered a sixth agent in a live
    /// four-agent herd, and `doctor --herd` certified all seven (E2E-01-7).
    #[test]
    fn the_typo_that_joined_a_live_herd_is_recognised_as_a_verb() {
        assert_eq!(nearest_verb("tasks"), Some("task"));
    }

    #[test]
    fn ordinary_slips_across_the_inventory_resolve_to_their_verb() {
        for (typo, want) in [
            ("dow", "down"),
            ("docter", "doctor"),
            ("replys", "reply"),
            ("goals", "goal"),
            ("plans", "plan"),
            ("creates", "create"),
            ("stat", "stats"),
            ("agent", "agents"),
            ("teams", "team"), // an exact verb never reaches here; the pair is still distance 1
        ] {
            assert_eq!(nearest_verb(typo), Some(want), "{typo}");
        }
    }

    /// The other half of the trade, and the reason the threshold is 1 rather
    /// than 2: these are ordinary things to call an agent, and `drover <role>`
    /// must keep working for them. Measured against the whole inventory — every
    /// one of these is within distance 2 of some verb.
    #[test]
    fn plausible_role_names_still_join() {
        for role in [
            "cto",
            "qa",
            "ops",
            "pm",
            "lead",
            "docs",
            "architect",
            "orchestrator",
            "worker",
            "coder",
            "reviewer",
            "researcher",
            "analyst",
            "designer",
        ] {
            assert_eq!(nearest_verb(role), None, "{role} must still be joinable");
        }
    }

    /// Every verb defends itself, including ones added after this was written —
    /// the inventory is the source, and the gate keeps it equal to the clap tree.
    /// Guards against a `find` that silently matched nothing.
    #[test]
    fn every_top_level_verb_has_a_defended_neighbourhood() {
        let tops: Vec<&str> = ALL_VERBS
            .iter()
            .map(|v| v.path.split(' ').next().unwrap())
            .collect();
        for top in &tops {
            if top.chars().count() < 3 {
                continue; // `up` — see nearest_verb's guard
            }
            let plural = format!("{top}s");
            if tops.contains(&plural.as_str()) {
                continue; // `team`/`teams` both exist; the plural is not a typo
            }
            assert_eq!(nearest_verb(&plural), Some(*top), "{plural}");
        }
    }

    /// `distance_at_most_1` is a hand-rolled single-divergence walk, not a
    /// matrix — cheaper, and wrong in ways that are easy to miss by inspection
    /// (a transposition is distance 2 but *looks* like one edit; a trailing
    /// insertion has to be counted after the loop ends). So it is checked
    /// against a textbook Levenshtein over every pair drawn from the real verb
    /// inventory plus the role names and typos this module reasons about —
    /// agreement on the whole cross product, not on chosen examples.
    #[test]
    fn the_walk_agrees_with_a_reference_levenshtein() {
        fn levenshtein(a: &str, b: &str) -> usize {
            let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
            let mut prev: Vec<usize> = (0..=b.len()).collect();
            for (i, ca) in a.iter().enumerate() {
                let mut cur = vec![i + 1];
                for (j, cb) in b.iter().enumerate() {
                    cur.push(
                        (prev[j + 1] + 1)
                            .min(cur[j] + 1)
                            .min(prev[j] + usize::from(ca != cb)),
                    );
                }
                prev = cur;
            }
            prev[b.len()]
        }

        let mut corpus: Vec<&str> = ALL_VERBS
            .iter()
            .map(|v| v.path.split(' ').next().unwrap())
            .collect();
        corpus.extend([
            "",
            "a",
            "ab",
            "tasks",
            "dow",
            "docter",
            "recieve",
            "replys",
            "stat",
            "qa",
            "ops",
            "lead",
            "docs",
            "judge",
            "cto",
            "orchestrator",
            "reviewer",
            "taks",   // transposition
            "taskss", // two insertions
        ]);

        for x in &corpus {
            for y in &corpus {
                assert_eq!(
                    distance_at_most_1(x, y),
                    levenshtein(x, y) <= 1,
                    "disagreed on {x:?} vs {y:?} (reference distance {})",
                    levenshtein(x, y)
                );
            }
        }
    }

    #[test]
    fn distance_2_is_not_close_enough() {
        // `recieve` is a real typo and is deliberately NOT caught — the cost of
        // catching it is refusing `qa`, `ops`, `pm`, `lead` and `docs` as roles.
        assert_eq!(nearest_verb("recieve"), None);
        assert_eq!(nearest_verb("wholly-unrelated"), None);
    }

    #[test]
    fn matcher_requires_a_right_word_boundary() {
        // The exact false positive measured in grounding (src/roles/worker.md).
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
        // Verbatim from `src/roles/orchestrator.md: ## Finishing` — must NOT credit
        // `goal show`.
        assert!(!names_verb_terminal(
            "1. `drover goal done \"<one-paragraph summary>\"`",
            "goal"
        ));
        // Verbatim from `src/setup.rs:JOIN_BODY` — must credit it.
        assert!(names_verb_terminal(
            "Run `drover goal` to see the mission.",
            "goal"
        ));
        // Verbatim from `src/roles/orchestrator.md: ## Mission loop`.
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
        assert_eq!(ALL_VERBS.len(), 80, "clap path count");
        assert_eq!(ns, 6, "namespace parents");
        assert_eq!(ag, 24, "agent-facing paths");
        assert_eq!(op, 50, "operator-only paths");
        assert_eq!(EXTRA_INVOCABLE_FORMS.len(), 2);
    }

    /// Roots a citation's path may be written relative to, in resolution order:
    /// the crate root (`README.md`, `docs/backlog.md`, `tests/cli.rs`), then
    /// `src/` (`main.rs`, `herd/backlog.rs`), then `src/roles/`
    /// (`orchestrator.md`). Every form already in the inventory lands under one
    /// of the three; a citation that resolves under none of them is a dead
    /// reference and fails as loudly as a dead anchor.
    const CITATION_ROOTS: &[&str] = &["", "src", "src/roles"];

    /// Suffixes that make a backticked `<path>:<anchor>` span a CITATION rather
    /// than an ordinary Rust path. Load-bearing: without it a reason mentioning
    /// `` `TmuxHost::attach` `` would parse as a citation of a file named
    /// `TmuxHost`.
    const CITED_SUFFIXES: &[&str] = &[".rs", ".md", ".sh", ".toml", ".yml", ".json"];

    /// Every `` `<path>:<anchor>` `` citation in `text`.
    ///
    /// Citations are always backticked, so the CLOSING BACKTICK — not the next
    /// space — ends the anchor. That is what lets an anchor be a markdown
    /// heading as well as a Rust symbol. Splitting at the FIRST colon after the
    /// path is what keeps a `Type::Variant` anchor intact.
    fn citations(text: &str) -> Vec<(&str, &str)> {
        text.split('`')
            .skip(1)
            .step_by(2)
            .filter_map(|span| {
                let (path, anchor) = span.split_once(':')?;
                CITED_SUFFIXES
                    .iter()
                    .any(|ext| path.ends_with(ext))
                    .then_some((path, anchor.trim()))
            })
            .collect()
    }

    /// Read the file a citation names, trying each root in turn. Returns the
    /// path it resolved to as well as the text, because "which file did this
    /// land on" is itself part of the verdict.
    ///
    /// ⚠ The module doc calls this file filesystem-free. That is a claim about
    /// the SHIPPED code: `cargo build --no-default-features` never compiles
    /// `#[cfg(test)]` items, so reading the cited files here cannot break it.
    fn read_cited_file(path: &str) -> Option<(std::path::PathBuf, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        CITATION_ROOTS.iter().find_map(|prefix| {
            let full = root.join(prefix).join(path);
            std::fs::read_to_string(&full).ok().map(|text| (full, text))
        })
    }

    /// Why this citation is not evidence, or `None` if it resolves.
    ///
    /// Resolution is deliberately a plain substring search rather than a parse:
    /// the corpus spans Rust, markdown and shell, and the property worth
    /// enforcing is "somebody can grep for this and land on the thing", not
    /// "this is a definition site". The floor that buys is real but LOW — a
    /// one-character anchor that happens to occur in the cited file passes, so
    /// this proves a citation is greppable, never that it is informative.
    /// Raising it would take a minimum length plus a word-boundary rule; that
    /// is a deliberate non-goal here, not an oversight.
    ///
    /// A citation naming THIS module is refused outright. Otherwise the check
    /// is self-serving by construction: the citing string is itself part of the
    /// haystack, so any invented anchor pointed at `verbs.rs` would resolve
    /// against the very line that invented it. An invariant whose whole job is
    /// refusing unbacked evidence must not accept its own assertion as the
    /// backing.
    fn citation_defect(path: &str, anchor: &str) -> Option<String> {
        if anchor.is_empty() {
            return Some(format!("`{path}:` cites nothing"));
        }
        if anchor.starts_with(|c: char| c.is_ascii_digit()) {
            return Some(format!(
                "`{path}:{anchor}` is a LINE NUMBER — anchor to a symbol or a heading"
            ));
        }
        let this_module = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file!());
        match read_cited_file(path) {
            None => Some(format!(
                "`{path}:{anchor}` names no file under any of {CITATION_ROOTS:?}"
            )),
            Some((full, _)) if full == this_module => Some(format!(
                "`{path}:{anchor}` cites the citing module — a file cannot be its own evidence"
            )),
            Some((_, text)) if !text.contains(anchor) => Some(format!(
                "`{path}:{anchor}` does not resolve — {path} contains no {anchor:?}"
            )),
            Some(_) => None,
        }
    }

    /// ⚠ Strengthened by P7 Task 4, because the old form was DECORATIVE: it
    /// asserted only that a reason contained a `.rs` or `.md` followed by a
    /// colon, and that reasons were unique, and it never opened the cited file.
    /// A fabricated citation passed clean, and three shipped ones were: `nudge`
    /// cited a `nudge_agent` function in `herd.rs` that has never existed (it is
    /// `nudge_now`), `up` cited `TmuxHost::attach` to `herd.rs` when it lives in
    /// `host.rs`, and `export` cited a `README.md` heading that is not the one
    /// it has. All three survived the whole of P6 under the old assertion.
    ///
    /// Every citation must now RESOLVE, and a line number is refused outright:
    /// Task 3 inserted one clap variant and moved every subsequent line of
    /// `main.rs`, which would silently have invalidated the 42 numeric citations
    /// this test found in the inventory — the fourth recurrence of a lesson this
    /// repo has already paid for three times. The whole module held 56, so the
    /// two sibling tests below are not redundant with this one.
    #[test]
    fn operator_reasons_are_substantive_cited_and_distinct() {
        let mut seen: Vec<&str> = Vec::new();
        let mut defects: Vec<String> = Vec::new();
        for v in ALL_VERBS {
            if let Audience::Operator { reason } = v.audience {
                let cites = citations(reason);
                if cites.is_empty() {
                    defects.push(format!("{}: reason cites no evidence: {reason:?}", v.path));
                }
                for (path, anchor) in cites {
                    if let Some(why) = citation_defect(path, anchor) {
                        defects.push(format!("{}: {why}", v.path));
                    }
                }
                assert!(!seen.contains(&reason), "{}: duplicated reason", v.path);
                seen.push(reason);
            }
        }
        assert!(
            defects.is_empty(),
            "{} unresolvable citation(s) in the verb inventory:\n  {}",
            defects.len(),
            defects.join("\n  ")
        );
    }

    /// One excerpt of an offending source line, for a failure report a human can
    /// act on without opening an editor. Deliberately quotes the TEXT rather
    /// than a line number: a report that rots the moment the file shifts is the
    /// exact failure mode these two tests exist to end.
    fn excerpt(line: &str) -> String {
        line.trim().chars().take(140).collect()
    }

    /// The reason test above walks only `Audience::Operator` strings. This walks
    /// EVERY line of the module — the reasons again, and the prose around them,
    /// where the stalest citations in the file lived: `EXTRA_INVOCABLE_FORMS`'s
    /// doc comment named two `main.rs` line ranges that Task 3's clap insertion
    /// moved, and no test could see them because a doc comment is not a value.
    ///
    /// ⚠ It applies the FULL verdict, not just the numeric one. The first cut of
    /// this test only rejected a digit after the extension, which left the whole
    /// doc-comment half of the file guarded against the weaker of the two
    /// failure modes: a FABRICATED citation in a comment still passed clean —
    /// and fabrication is what actually shipped through P6 (`nudge` cited a
    /// `nudge_agent` that has never existed). Adversarial verification proved it
    /// by renaming a doc comment's cited symbol to one that exists nowhere in
    /// the tree and watching the suite stay green.
    ///
    /// Scoped to this file on purpose: a larger population of numeric
    /// self-citations into `store.rs` and `herd.rs` predates P7 across
    /// `doctor.rs`, `herd.rs` and `store.rs`, and re-anchoring them is a
    /// separate cleanup slice plus a lint over the whole tree, not a Task 4
    /// smuggle.
    #[test]
    fn every_citation_in_this_module_resolves() {
        let mut defects: Vec<String> = Vec::new();
        // Line by line: `citations` pairs backticks by position, so scanning the
        // whole file at once would let one stray backtick invert the parity of
        // everything after it. A line is the smallest blast radius available.
        for line in include_str!("verbs.rs").lines() {
            for (path, anchor) in citations(line) {
                if let Some(why) = citation_defect(path, anchor) {
                    defects.push(format!("{why}\n      in: {}", excerpt(line)));
                }
            }
        }
        assert!(
            defects.is_empty(),
            "{} unresolvable citation(s) in this module:\n  {}",
            defects.len(),
            defects.join("\n  ")
        );
    }

    /// The sibling above only sees citations inside BACKTICKS, because that is
    /// what `citations` parses. This one reads the raw text, so an un-backticked
    /// `main.rs` line reference in an ordinary `//` comment — the form most of
    /// this repo's rotted citations are actually written in — is still a build
    /// failure. Neither test subsumes the other: this one catches what the
    /// parser cannot see, the other catches what a digit scan cannot judge.
    ///
    /// The whitespace skip is not cosmetic. This slice's own house style writes
    /// a space after the colon for heading anchors (`<file>: ## Heading`), so
    /// `<file>: 1234` is now the NATURAL way for a future author to write the
    /// thing this test forbids, and the first cut of the scan — which demanded
    /// the digit immediately after the colon — let it through. Trimming is
    /// bounded to the line so a citation-shaped fragment at a line end cannot
    /// swallow the indentation of the next line.
    #[test]
    fn no_citation_in_this_module_names_a_line_number() {
        let mut hits: Vec<String> = Vec::new();
        for line in include_str!("verbs.rs").lines() {
            for ext in CITED_SUFFIXES {
                let needle = format!("{ext}:");
                let mut from = 0usize;
                // `needle` is ASCII and `find` returns a char boundary, so every
                // index derived here is one too.
                while let Some(offset) = line[from..].find(&needle) {
                    let end = from + offset + needle.len();
                    if line[end..]
                        .trim_start()
                        .starts_with(|c: char| c.is_ascii_digit())
                    {
                        hits.push(excerpt(line));
                    }
                    from = end;
                }
            }
        }
        assert!(
            hits.is_empty(),
            "{} line-number citation(s) in this module — anchor each to a symbol:\n  {}",
            hits.len(),
            hits.join("\n  ")
        );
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
        // Not merely a naming obligation. An `--as`-less `backlog add` records
        // the item as the OPERATOR's and it auto-starts unattended (spec §4).
        // A `--default`-less `ask` is refused outright by `main.rs:cmd_ask`
        // since E2E-01-8, because the call now BLOCKS and a block with no
        // fallback is what held the live herd four hours past its ceiling — so
        // doctrine teaching it without one would teach a rejected command.
        for (path, flags) in [
            ("backlog add", &["--as"][..]),
            ("ask", &["--as", "--default"][..]),
        ] {
            let v = ALL_VERBS.iter().find(|v| v.path == path).expect("in table");
            assert_eq!(v.required_flags, flags, "{path} required_flags");
            for role in crate::roles::BUILTIN_ROLES {
                assert!(
                    names_verb_with(&doctrine_corpus(role), path, flags),
                    "{role} doctrine teaches `drover {path}` without {flags:?}"
                );
            }
        }
    }
}
