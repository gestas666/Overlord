# P6 — Doctrine Coverage — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended)
> or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`)
> syntax for tracking.

**Spec:** `docs/superpowers/specs/2026-07-26-p6-doctrine-coverage-design.md` (read §2 CORRECTIONS and §4
before writing any code — the handoff's framing of this slice is *reversed* by the evidence).

**Goal:** Ship a machine-checked mapping from every shipped drover CLI verb to the audience meant to run
it, so a verb can never again ship invisible to the models that need it. Plus the nine doctrine lines
that mapping proves are missing, and two live defects grounding uncovered.

**Architecture:** A new **clap-free** lib module `src/verbs.rs` holds the inventory (the 78 clap paths),
the `Audience` classification, and a hand-rolled literal matcher. Two test surfaces enforce it: a **bin**
test in `src/main.rs`'s existing `mod tests` walks `Cli::command()` and asserts set-equality with the
inventory (the only place the private `Cli` is visible), and a **lib** test in `src/verbs.rs` asserts the
per-role doctrine predicate over the compiled-in corpus. `drover doctor` gains an advisory for on-disk
briefs that differ from the binary's builtins.

**Tech Stack:** Rust 2021, `anyhow`, `rusqlite` 0.37, `clap` 4.6; tests with `assert_cmd` 2 +
`predicates` 3 + `tempfile` 3 (dev-deps only).

> **This plan was revised after a 5-lens pre-code review (54 findings, 48 surviving refutation).** The
> revisions are load-bearing, not cosmetic: the `EXTRA_INVOCABLE_FORMS` contract was factually wrong,
> the matcher had a proven false positive, the counts could be gamed by a relabel, Task 6 and Task 8's
> assertions were vacuous, and Task 9's file list named a file that does not exist.

## Precondition

- [ ] **`git status --short` must be EMPTY before Task 1.** A review agent left a clap probe in
      `src/main.rs` mid-flight; a leftover `panic!()` in the bin test module would mask Task 1's RED
      signal entirely. Verify, and `git checkout -- .` if not.

## Global Constraints

Every task's requirements implicitly include this section.

- **⚠ THERE IS NO `regex` CRATE.** `tests/cli.rs` pins the root dependency set as an exact sorted array:
  `["anyhow","chrono","clap","fs2","ratatui","rusqlite","serde","serde_json","serde_yaml","ureq","uuid"]`.
  Adding one fails that test *and* the spec's no-new-dependency rule. **The matcher is hand-rolled
  string scanning** (Task 1). Any snippet you are tempted to write with `Regex::new` is wrong.
- **No new runtime dependency, ever.** `[dev-dependencies]` are exempt but none are needed.
- **`src/verbs.rs` must compile under `cargo build --no-default-features`** (`gate.sh:10`). No `clap`, no
  `#[cfg(feature = "cli")]` on the module or the table, no filesystem reads. `pub mod herd;`,
  `pub mod setup;` and `pub mod roles;` are all ungated (`lib.rs:6,11,13`), so referencing them is safe
  — verified by running the lib-alone build on this branch.
- **`main.rs` uses fully-qualified paths for lib modules.** Its import block is a short set of
  `use drover::…` lines; everything else is written `drover::setup::…` at the call site. **Writing
  `verbs::ALL_VERBS` unqualified in `main.rs` will not compile** — write `drover::verbs::ALL_VERBS`.
- **Never create a new `src/*.rs` before `src/lib.rs` declares it** (the P5 lesson): an undeclared file
  is never compiled, so `cargo test` reports `0 passed` instead of a compile error and the red phase is
  **vacuous**. Task 1 adds `pub mod verbs;` and the file in the same step.
- **⚠ Walk the UNBUILT command.** `Cli::command()` yields the **78** real paths. Do **not** call
  `Command::build()` before walking: a built command additionally exposes clap's auto-generated `help`
  subcommands (measured: 211 paths). Note `Cli::command().build()` does not even typecheck —
  `build(&mut self)` returns `()` — so the mistake looks like
  `let mut c = Cli::command(); c.build();`. Do not "fix" the symptom with a loose `contains("help")`
  filter; that would silently swallow a real verb one rename away.
- **Per-task `cargo test` runs neither clippy nor fmt** (the P4e lesson, and the FOURTH slice where it
  matters). After **every** Rust task run `cargo fmt`, then
  `cargo clippy --all-targets --features telemetry -- -D warnings` and `cargo fmt --check`.
  **The Rust snippets in this plan are hand-written and are NOT rustfmt-normalised** — a long `const`
  table is prime `fmt` bait, and rustfmt will expand it to roughly 550 lines. Run `cargo fmt` first and
  commit its output; do not hand-fight the formatter. Plan-authored test code has failed the gate's
  clippy/fmt three slices running.
- **`gui/src-tauri` is a standalone crate** with its own `Cargo.lock` — run its checks from inside it.
  P6 touches no GUI source; only the Task 9 version bump touches its manifests.
- **Target version `v0.17.0`** (Task 9 only; do not bump earlier). **Bump by CONTENT, never by line
  number** — the P5 lesson: the spec named `tests/cli.rs:2761/:2772` and by bump time the literals had
  moved to `:2882/:2893`, so the `sed` was a silent no-op.

## Pinned counts (the anti-vacuity contract — spec §5.6)

Measured on `p6-doctrine-coverage`, twice, by two independent implementations (a `Cli::command()` probe
and a shell walk of `--help`), and reproduced a third time by the pre-code review. If your
implementation disagrees, **you have a bug — do not adjust the constant to match your code.**

| quantity | value |
|---|---|
| clap paths from `Cli::command()` | **78** |
| namespace parents (`backlog`, `dispatch`, `gate`, `goal`, `loadout`, `task`) | **6** |
| agent-facing paths | **24** |
| operator-only paths | **48** |
| `(verb, role)` obligations | **83** |
| `EXTRA_INVOCABLE_FORMS` | **2** |
| coverage failures **before** Task 5 | **9** |
| coverage failures **after** Task 5 | **0** |

**Counts alone are gameable** — relabelling `ask` to `Operator` and promoting an operator verb keeps
every count intact while erasing 4 of the 9 failures. Task 2 therefore also pins **membership**.

---

## Task 1 — `src/verbs.rs`: the module, the `Audience` type, and the matcher

**Files:** `src/lib.rs`, `src/verbs.rs` (new)

- [ ] **RED.** Add `pub mod verbs;` to `src/lib.rs` (alphabetical: after `pub mod util;`, before
      `pub mod watch;`) **and** create `src/verbs.rs` in the same step, containing the `Audience` enum,
      unimplemented matcher fns, and the tests below. `cargo test` must fail *compiling or asserting* —
      if it reports `0 passed`, the module is not declared and the phase is vacuous.
- [ ] **GREEN.** Implement the three matcher fns.
- [ ] `cargo fmt` → `cargo clippy --all-targets --features telemetry -- -D warnings` → `cargo fmt --check`.

The matcher is the whole invariant (spec §5.4), so it is written to be trivially auditable: normalise
whitespace (doctrine wraps lines), then scan for the literal `drover <form>` with **both** word
boundaries. Three variants, because three different properties are being asserted.

```rust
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
```

```rust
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
        assert!(!names_verb("`drover task pass|fail <you> <task-id>`", "task fail"));
        assert!(names_verb("`drover task pass|fail <you> <task-id>`", "task pass"));
    }

    #[test]
    fn terminal_alias_rejects_a_following_subcommand() {
        // Verbatim src/roles/orchestrator.md:76 — must NOT credit `goal show`.
        assert!(!names_verb_terminal(
            "1. `drover goal done \"<one-paragraph summary>\"`",
            "goal"
        ));
        // Verbatim src/setup.rs:62 — must credit it.
        assert!(names_verb_terminal("Run `drover goal` to see the mission.", "goal"));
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
}
```

**Verify:** `cargo test --lib verbs::` → 6 passed. `is_none_or`/`is_some_and` require a recent
toolchain; if clippy objects, use the explicit `match` form rather than adding a dependency.

---

## Task 2 — The inventory table, with membership pinned

**Files:** `src/verbs.rs`

- [ ] **RED.** Add `pub const ALL_VERBS: &[Verb]` (empty), `EXTRA_INVOCABLE_FORMS`, and the tests below;
      they fail.
- [ ] **GREEN.** Fill the table with all 78 paths from spec §3.
- [ ] `cargo fmt` → clippy → `fmt --check`.

```rust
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
```

**Authoring rules for the 78 rows:**

- **Sort by `path`** so the table is diffable (rustfmt will expand it vertically; that is expected).
- **Every `Operator { reason }` string is copied verbatim from spec §3's 48-row table.** If a verb has
  no reason there, **STOP and amend the spec** — do not invent one at the keyboard.
- **The 24 agent-facing rows and their role sets are fixed by spec §3.** Do not add or remove one.
- `goal show` carries `terminal_aliases: &["goal"]`. It is the only alias in the table.
- `backlog add` and `ask` carry `required_flags: &["--as"]`. They are the only two.
- The 6 namespace parents are `Audience::Namespace` with empty aliases and flags.

```rust
    /// Spec §3, transcribed. This is the ANTI-RELABEL guard: counts alone let an
    /// implementer move `ask` to Operator and promote an operator verb to keep
    /// 24/48 intact while erasing four real failures. A diff here is reviewable.
    const GOLDEN_AGENT_FACING: &[(&str, &[&str])] = &[
        ("agents", &["orchestrator", "worker", "coder", "reviewer", "researcher"]),
        // … all 24 rows, sorted by path …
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
        assert_eq!(actual, expected, "agent-facing classification drifted from spec §3");
    }

    #[test]
    fn inventory_counts_are_pinned() {
        let ns = ALL_VERBS.iter().filter(|v| v.audience == Audience::Namespace).count();
        let op = ALL_VERBS
            .iter()
            .filter(|v| matches!(v.audience, Audience::Operator { .. }))
            .count();
        let ag = ALL_VERBS
            .iter()
            .filter(|v| matches!(v.audience, Audience::Agents { .. }))
            .count();
        assert_eq!(ALL_VERBS.len(), 78, "clap path count");
        assert_eq!(ns, 6, "namespace parents");
        assert_eq!(ag, 24, "agent-facing paths");
        assert_eq!(op, 48, "operator-only paths");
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
```

**Verify:** `cargo test --lib verbs::` → 11 passed.

---

## Task 3 — Make the doctrine corpus readable (visibility only)

**Files:** `src/setup.rs`, `src/herd.rs`

- [ ] `const JOIN_BODY` → `pub const JOIN_BODY` (`src/setup.rs:38`).
- [ ] `const BRIEF_ASK_LINE` / `BRIEF_BACKLOG_LINE` / `BRIEF_DISPATCH_LINE` → `pub const`
      (`src/herd.rs:220,224,231`).
- [ ] No other change, no behaviour change. `cargo test` stays green.
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo build --no-default-features` still green (these modules are ungated).

---

## Task 4 — The per-role coverage test (RED — expect exactly 9 failures)

**Files:** `src/verbs.rs`

- [ ] **RED.** Add the corpus accessor and the tests below. The coverage test must fail listing
      **exactly the 9 obligations in spec §4** — `ask` × {worker, coder, reviewer, researcher},
      `backlog add` × the same four, `backlog show` × {orchestrator}. **If it fails with a different
      set, STOP and reconcile against the spec before touching any doctrine** — a different set means
      the corpus or the matcher is wrong, not the doctrine.
- [ ] Do **not** fix the doctrine here. Task 5 owns that.

```rust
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
pub fn obligation_met(verb: &Verb, role: &str) -> bool {
    let corpus = doctrine_corpus(role);
    let direct = if verb.required_flags.is_empty() {
        names_verb(&corpus, verb.path)
    } else {
        names_verb_with(&corpus, verb.path, verb.required_flags)
    };
    direct
        || verb
            .terminal_aliases
            .iter()
            .any(|a| names_verb_terminal(&corpus, a))
}
```

```rust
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
```

**Verify:** `cargo test --lib verbs::` → the coverage test FAILS naming exactly 9 items, and
`safety_flag_obligations_are_taught_with_their_flag` FAILS for the four worker roles.

---

## Task 5 — The doctrine content fix (GREEN)

**Files:** `src/roles/worker.md`, `coder.md`, `reviewer.md`, `researcher.md`, `orchestrator.md`,
`src/setup.rs`

- [ ] Add `ask` to the four worker briefs, **including `--as <your-id>` in the same sentence**. Place it
      where each brief already handles being stuck: `worker.md`'s "Rules" (which has the `BLOCKED:`
      line), `coder.md`'s "Rules", `researcher.md`'s "Rules" (which has the `CLARIFY:` line), and
      `reviewer.md`'s "Rules" (which has **neither** — do not claim to preserve a route it lacks).
      Keep the existing `send … orchestrator` route for anything that is *not* an operator-only decision.
- [ ] Add `backlog add` to the same four briefs, **with `--as <your-id>` inline**.
- [ ] Add `backlog show` to `orchestrator.md` as unconditional doctrine (today it appears only in the
      runtime-conditional lines `herd.rs:285` / `main.rs:750`).
- [ ] In `JOIN_BODY` (`src/setup.rs:83`) split `drover task pass|fail <you> <task-id> ...` into two
      literal lines. **This changes zero obligations** (`task fail` is already covered by
      `reviewer.md:20` and `orchestrator.md:61`); it is done because doctrine should name verbs
      literally and because it removes a latent false-negative from the corpus.
- [ ] **Budget:** these briefs are read by every agent on every join. One line per addition. Do not
      restructure the briefs.
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --lib verbs::` all green, 0 missing. Then prove the test is not vacuous:
temporarily delete the `ask` line from `worker.md`, re-run, see it fail naming `ask`/`worker`, restore.
Then temporarily strip just `--as` from that line and confirm
`safety_flag_obligations_are_taught_with_their_flag` fails, restore.

---

## Task 6 — Fix the `goal set` contradiction (spec §6.4)

**Files:** `src/herd.rs`

- [ ] **GREEN-first structural step:** extract the no-goal fallback (`src/herd.rs:264`) into a named
      const beside the other three carriers:
      `pub const BRIEF_NO_GOAL_LINE: &str = …`, and use it in `brief_orchestrator`. Without this there
      is **no test seam** — the string is an inline closure, and a test asserting "the composed brief
      mentions `drover ask`" is **vacuous** because `BRIEF_ASK_LINE` is appended to every brief
      unconditionally.
- [ ] **RED.** Assert against the const in isolation:
      `assert!(!names_verb(BRIEF_NO_GOAL_LINE, "goal set"));` and
      `assert!(names_verb(BRIEF_NO_GOAL_LINE, "ask"));`
- [ ] **GREEN.** Rewrite the line. Today it reads *"No goal set yet — ask the human, then
      `drover goal set \"...\"`."*, which instructs a verb whose handler hardcodes provenance
      `store.set_goal("human", &text)` (`src/main.rs:1792`) — so an obedient orchestrator records the
      goal **as the human**. Route it to the verb it already owns for this case (`drover ask`, per
      `BRIEF_ASK_LINE`) and leave goal authorship with the operator.
- [ ] Add a second test that `brief_orchestrator` on a store with no goal produces a brief containing
      `BRIEF_NO_GOAL_LINE`, so the const cannot be orphaned.
- [ ] Do **not** change `cmd_goal_set`'s provenance — out of scope (spec §7).
- [ ] `cargo fmt` → clippy → `fmt --check`.

---

## Task 7 — The clap↔inventory parity test (bin)

**Files:** `src/main.rs`

- [ ] Extend the **existing** `#[cfg(test)] mod tests` at `src/main.rs:3243` (do not create a second
      one). `use super::*` already brings the private `Cli` into scope.
- [ ] Add `use clap::CommandFactory;` **inside** the test module, not at file scope.

```rust
    fn clap_paths() -> Vec<String> {
        fn walk(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
            for sub in cmd.get_subcommands() {
                let path = if prefix.is_empty() {
                    sub.get_name().to_string()
                } else {
                    format!("{prefix} {}", sub.get_name())
                };
                out.push(path.clone());
                walk(sub, &path, out);
            }
        }
        let mut out = Vec::new();
        // Walk the UNBUILT command: a built one also exposes clap's generated
        // `help` subcommands (211 paths instead of 78).
        walk(&Cli::command(), "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn every_clap_verb_is_classified_and_every_classified_verb_exists() {
        let paths = clap_paths();
        // Assert the help-path check FIRST: on the `.build()` mistake this gives
        // the right diagnosis, where a bare count mismatch would not.
        assert!(
            !paths.iter().any(|p| p.split(' ').any(|seg| seg == "help")),
            "generated help paths present — the command was built before walking"
        );
        let inventory: Vec<String> = drover::verbs::ALL_VERBS
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        // Set equality, no subtraction: EXTRA_INVOCABLE_FORMS are not rows.
        assert_eq!(paths, inventory, "clap tree and src/verbs.rs inventory disagree");
        assert_eq!(paths.len(), 78, "clap path count changed — classify it in src/verbs.rs");
    }

    #[test]
    fn the_two_extra_invocable_forms_are_still_needed() {
        // `drover goal` parses ONLY because of the argv rewrite at main.rs:489-494.
        // If this starts succeeding, that rewrite has become dead code.
        assert!(Cli::try_parse_from(["drover", "goal"]).is_err());
        assert_eq!(drover::verbs::EXTRA_INVOCABLE_FORMS.len(), 2);
    }
```

- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --bin drover` → 3 passed (there was exactly **1** bin test before this slice).
Then prove it bites: add a throwaway `#[command(name = "zzz")]`-style variant to the `Command` enum with
its required handler arm, watch the test fail, remove it.

---

## Task 8 — `drover doctor`: on-disk brief advisory (spec §6.5)

**Files:** `src/doctor.rs`, `src/main.rs`, `docs/doctor.md`, `tests/cli.rs`

The wiring is pinned here, because `doctor::herd_checks` takes only `&Store` and cannot reach the
workspace filesystem:

- [ ] Add `pub fn brief_drift(workspace: &Path) -> Vec<String>` to `src/doctor.rs` — **payload only**, no
      `WARN:` prefix (`cmd_doctor` owns every `println!` and both prefixes, per the P5 architecture).
      Empty vec when nothing drifts.
- [ ] Call it from `cmd_doctor` **inside the existing `if !herd_only` block** (`src/main.rs:2991`),
      immediately after the `diagnose_templates_for_platforms` loop, printing `WARN: {line}`.
      **It must never touch `failures`.**
- [ ] **The function must be infallible.** Use `std::fs::read_to_string(&path).ok()`; a `?` here would
      change the exit code through the `Err` channel, which the severity tier does not govern. A file
      that exists but is unreadable produces a WARN naming it, never an error.
- [ ] Missing file → no entry (an un-inited workspace legitimately has none). Compare with trailing
      whitespace trimmed so a cosmetic newline difference does not warn.
- [ ] **It is a `WARN` and never affects the exit code.** drover cannot distinguish "customized on
      purpose" from "predates the upgrade", and customization is a documented feature
      (`README.md:293`). Per the doctrine P5 established — *a check that can fire on a herd which
      followed drover's own doctrine is not an invariant* — the wording must state **both**
      possibilities and point at `drover init --refresh-roles`.
- [ ] **RED/tests in `tests/cli.rs`:** (a) an edited `.drover/roles/worker.md` produces the WARN naming
      `worker`, and `drover doctor` still **exits 0**; (b) an untouched workspace produces no such line
      — assert on the *specific* line, not `contains("WARN")`, which is already true unconditionally;
      (c) `drover doctor --herd` does **not** print it; (d) a brief containing invalid UTF-8 still
      exits 0.
- [ ] Document it in `docs/doctor.md` — the shipped reference for this verb — restating that it never
      affects the exit code.
- [ ] `cargo fmt` → clippy → `fmt --check`.

---

## Task 9 — Docs, CHANGELOG, and the gated version bump

**Files:** `docs/doctrine.md` (new), `README.md`, `CHANGELOG.md`, plus the eight version surfaces below.

- [ ] `docs/doctrine.md`: what the inventory is, the three audiences, how to classify a new verb, and
      the honest limit from spec §8 (ship-time invariant, not runtime; coverage ≠ usage).
- [ ] `README.md`: one pointer line from "Agent-facing commands" (`README.md:255`) — note that section
      is a *fourth* hand-maintained list that has drifted, and that the inventory is now the source of
      truth for audience.
- [ ] `CHANGELOG.md`: `## [0.17.0] — 2026-07-26 — P6 doctrine coverage`, house style, leading with what
      an operator gains, and stating the C1 reversal plainly (the handoff's headline gap was not a gap).
- [ ] **Bump 0.16.0 → 0.17.0 across exactly these eight surfaces** (measured; the earlier draft named
      `gui/package.json`, which does not exist, and missed three):
      `Cargo.toml`, `Cargo.lock`, `tests/cli.rs`, `gui/src-tauri/Cargo.toml`, `gui/src-tauri/Cargo.lock`,
      `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json`, `gui/ui/package-lock.json` (2 occurrences).
      Run `npm version --no-git-tag-version 0.17.0` from `gui/ui` so both lockfile entries move together.
- [ ] `tests/cli.rs` holds the version in **two asserted literals plus two message strings** that read
      "P5 ships as v0.16.0" — find all four **by content**, never by line number (they moved between
      P5's spec and P5's bump).
- [ ] **Verify with a path-scoped grep, not a repo-wide one** (a repo-wide `0.16.0` hunt hits
      third-party pins in lockfiles and every CHANGELOG entry, so it can never reach zero):
      `git grep -n "0\.16\.0" -- Cargo.toml tests/cli.rs gui/src-tauri/Cargo.toml gui/src-tauri/tauri.conf.json gui/ui/package.json`
      → zero hits. Quote the pattern; an unquoted `\.` misbehaves in zsh.
- [ ] **Run `./gate.sh` on the bump commit BEFORE merging** (the P4c lesson, held on P4f and P5): the
      lockfiles regenerate during the gate, so the bump must be gated *before* it is merged, or the tag
      lands on a red gate.

**Verify:** `./gate.sh` GREEN with the bump in place.

---

## Done means

- `./gate.sh` GREEN on the branch, including the bump commit.
- `cargo test --lib verbs::` — matcher (6), inventory (5), coverage (3) all green.
- `cargo test --bin drover` — 3 passed.
- The coverage test demonstrably bites: removing any one of the nine new doctrine lines fails the build
  naming the verb and the role; stripping `--as` fails the safety test.
- `drover doctor` warns on a customized brief and still exits 0; `--herd` does not print it.
- Merged `--no-ff` to master, annotated tag `v0.17.0` **on the gated merge**, gate GREEN on merged
  master.
