# P6 — Doctrine Coverage — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended)
> or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`)
> syntax for tracking.

**Spec:** `docs/superpowers/specs/2026-07-26-p6-doctrine-coverage-design.md` (read §2 CORRECTIONS and §4
before writing any code — the handoff's framing of this slice is *reversed* by the evidence).

**Goal:** Ship a machine-checked mapping from every shipped drover CLI verb to the audience meant to run
it, so a verb can never again ship invisible to the models that need it. Plus the nine doctrine lines
that mapping proves are missing, and two live defects grounding uncovered.

**Architecture:** A new **clap-free** lib module `src/verbs.rs` holds the inventory (78 clap paths +
2 non-clap invocable forms), the `Audience` classification, and a hand-rolled literal matcher. Two test
surfaces enforce it: a **bin** test in `src/main.rs`'s existing `mod tests` walks `Cli::command()` and
asserts set-equality with the inventory (the only place the private `Cli` is visible), and a **lib**
test in `src/verbs.rs` asserts the per-role doctrine predicate over the compiled-in corpus. `drover
doctor` gains an advisory for on-disk briefs that differ from the binary's builtins.

**Tech Stack:** Rust 2021, `anyhow`, `rusqlite` 0.37, `clap` 4.6; tests with `assert_cmd` 2 +
`predicates` 3 + `tempfile` 3 (dev-deps only).

## Global Constraints

Every task's requirements implicitly include this section.

- **⚠ THERE IS NO `regex` CRATE.** `tests/cli.rs` pins the root dependency set as an exact sorted array:
  `["anyhow","chrono","clap","fs2","ratatui","rusqlite","serde","serde_json","serde_yaml","ureq","uuid"]`.
  Adding one fails that test *and* the spec's no-new-dependency rule. **The matcher is hand-rolled
  string scanning** (Task 1). Any snippet you are tempted to write with `Regex::new` is wrong.
- **No new runtime dependency, ever.** `[dev-dependencies]` are exempt but none are needed.
- **`src/verbs.rs` must compile under `cargo build --no-default-features`** (`gate.sh:9`). No `clap`, no
  `#[cfg(feature = "cli")]` on the module or the table, no filesystem reads. `pub mod herd;`,
  `pub mod setup;` and `pub mod roles;` are all ungated (`lib.rs:6,11,13`), so referencing them is safe.
- **`main.rs` uses fully-qualified paths for lib modules.** Its import block is a short set of
  `use drover::…` lines; everything else is written `drover::setup::…` at the call site. **Writing
  `verbs::ALL_VERBS` unqualified in `main.rs` will not compile** — write `drover::verbs::ALL_VERBS`.
- **Never create a new `src/*.rs` before `src/lib.rs` declares it** (the P5 lesson): an undeclared file
  is never compiled, so `cargo test` reports `0 passed` instead of a compile error and the red phase is
  **vacuous**. Task 1 adds `pub mod verbs;` and the file in the same step.
- **⚠ `Cli::command()`, NEVER `Cli::command().build()`.** Measured: `command()` → **78** paths;
  `command().build()` → **211**, because clap injects 133 auto-generated `help` paths (`help`,
  `help task block`, `task help`, `backlog help help`, …). Do not "fix" this with a loose
  `contains("help")` filter — that would silently swallow a real verb one rename away.
- **Per-task `cargo test` runs neither clippy nor fmt** (the P4e lesson, and the FOURTH slice where it
  matters). After **every** Rust task run `cargo fmt`, then
  `cargo clippy --all-targets --features telemetry -- -D warnings` and `cargo fmt --check`.
  **The Rust snippets in this plan are hand-written and are NOT rustfmt-normalised** — a long `const`
  table is prime `fmt` bait. Run `cargo fmt` first and commit its output; do not hand-fight the
  formatter. Plan-authored test code has failed the gate's clippy/fmt three slices running.
- **`gui/src-tauri` is a standalone crate** with its own `Cargo.lock` — run its checks from inside it.
  P6 touches no GUI source; only the Task 9 version bump touches its manifests.
- **Target version `v0.17.0`** (Task 9 only; do not bump earlier). **Bump by CONTENT, never by line
  number** — the P5 lesson: the spec named `tests/cli.rs:2761/:2772` and by bump time the literals had
  moved to `:2882/:2893`, so the `sed` was a silent no-op. Grep for the OLD version string and assert
  zero hits afterwards.

## Pinned counts (the anti-vacuity contract — spec §5.6)

These are **measured on `p6-doctrine-coverage` @ `21972aa`**, twice, by two independent implementations
(a `Cli::command()` probe and a shell walk of `--help`). If your implementation disagrees, **you have a
bug — do not adjust the constant to match your code.**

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

---

## Task 1 — `src/verbs.rs`: the module, the `Audience` type, and the matcher

**Files:** `src/lib.rs`, `src/verbs.rs` (new)

- [ ] **RED.** Add `pub mod verbs;` to `src/lib.rs` (alphabetical: after `pub mod util;`, before
      `pub mod watch;`) **and** create `src/verbs.rs` in the same step, containing the `Audience` enum,
      an unimplemented `names_verb`, and the matcher tests below. `cargo test` must fail *compiling or
      asserting* — if it reports `0 passed`, the module is not declared and the phase is vacuous.
- [ ] **GREEN.** Implement `names_verb`.
- [ ] `cargo fmt` → `cargo clippy --all-targets --features telemetry -- -D warnings` → `cargo fmt --check`.

The matcher is the whole invariant, so it is written to be trivially auditable: normalise whitespace
(doctrine wraps lines), then scan for the literal `drover <form>` with an ASCII word-boundary
terminator.

```rust
/// Who is meant to run a verb. The classification is fixed by the P6 spec §3,
/// not chosen at implementation time: relabelling a verb to silence a coverage
/// failure also breaks the pinned counts in `mod tests`.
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

/// Does `text` name `drover <form>` as a verb (not as prose)?
///
/// The word-boundary terminator is load-bearing. Without it,
/// `src/roles/worker.md:4` — "The drover nudges you if you stall." — scores as
/// coverage for `drover nudge`.
pub fn names_verb(text: &str, form: &str) -> bool {
    let haystack = normalize(text);
    let needle = format!("drover {form}");
    let bytes = haystack.as_bytes();
    let mut from = 0usize;
    while let Some(offset) = haystack[from..].find(&needle) {
        let start = from + offset;
        let end = start + needle.len();
        // `needle` is ASCII and `start` is a char boundary, so `end` is too.
        let boundary = match bytes.get(end) {
            None => true,
            Some(&c) => !(c.is_ascii_alphanumeric() || c == b'-'),
        };
        if boundary {
            return true;
        }
        from = end;
    }
    false
}
```

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matcher_requires_a_word_boundary() {
        // The exact false positive measured in grounding (src/roles/worker.md:4).
        assert!(!names_verb("The drover nudges you if you stall.", "nudge"));
        assert!(names_verb("Run `drover nudge <agent>` now.", "nudge"));
    }

    #[test]
    fn matcher_rejects_a_longer_verb_with_the_same_prefix() {
        assert!(!names_verb("`drover task unblock <id>`", "task unblock x"));
        assert!(!names_verb("`drover backlog release <id>`", "backlog rel"));
    }

    #[test]
    fn matcher_accepts_a_verb_wrapped_across_lines() {
        assert!(names_verb("see `drover task\n   ready` for the frontier", "task ready"));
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
    fn matcher_finds_a_later_occurrence_after_a_boundary_miss() {
        assert!(names_verb("drover nudges, then `drover nudge w1`", "nudge"));
    }
}
```

**Verify:** `cargo test --lib verbs::` → 5 passed.

---

## Task 2 — The inventory table

**Files:** `src/verbs.rs`

- [ ] **RED.** Add `pub const ALL_VERBS: &[Verb]` (empty) + `EXTRA_INVOCABLE_FORMS` and the pinned-count
      tests; they fail.
- [ ] **GREEN.** Fill the table with all 78 paths.
- [ ] `cargo fmt` → clippy → `fmt --check`.

```rust
pub struct Verb {
    pub path: &'static str,
    /// Extra literal forms doctrine may legitimately use (spec §5.4). Declared
    /// per entry, never inferred.
    pub aliases: &'static [&'static str],
    pub audience: Audience,
}

/// Invocable forms that are NOT in the clap subcommand tree. Both verified
/// absent from `get_subcommands()`; the parity test (src/main.rs) subtracts
/// these before comparing, so neither escape can drift unnoticed.
pub const EXTRA_INVOCABLE_FORMS: &[&str] = &[
    // `drover goal` with no subcommand — an argv rewrite OUTSIDE clap
    // (src/main.rs:489-494) that appends "show" before parsing.
    "goal",
    // `#[command(external_subcommand)]` (src/main.rs:247, handled :668):
    // `drover cto` joins as a CTO. An alias of `join`.
    "<role>",
];
```

**Authoring rules for the 78 rows:**

- **Order:** exactly the clap walk order is *not* required; sort by `path` so the table is diffable.
- **Every `Operator { reason }` string is copied from spec §3**, not invented. A reason like "operator
  verb" is a review failure — it must say *why teaching it to a model would be wrong or useless*.
- **The 24 agent-facing rows and their role sets are fixed by spec §3.** Do not add or remove one.
- `goal show` carries `aliases: &["goal"]`.
- The 6 namespace parents are `Audience::Namespace` with empty aliases.

```rust
#[test]
fn inventory_counts_are_pinned() {
    // Spec §5.6. If your implementation disagrees with these, you have a bug —
    // do not adjust the constant to match the code.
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
fn every_operator_entry_states_a_reason() {
    for v in ALL_VERBS {
        if let Audience::Operator { reason } = v.audience {
            assert!(reason.len() > 20, "{}: reason too thin: {reason:?}", v.path);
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
```

**Verify:** `cargo test --lib verbs::` → 8 passed.

---

## Task 3 — Make the doctrine corpus readable (visibility only)

**Files:** `src/setup.rs`, `src/herd.rs`

- [ ] `const JOIN_BODY` → `pub const JOIN_BODY` (`src/setup.rs:38`).
- [ ] `const BRIEF_ASK_LINE` / `BRIEF_BACKLOG_LINE` / `BRIEF_DISPATCH_LINE` → `pub const`
      (`src/herd.rs:220,224,231`).
- [ ] No other change. No behaviour change. `cargo test` stays green.
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo build --no-default-features` still green (these modules are ungated).

---

## Task 4 — The per-role coverage test (RED — expect exactly 9 failures)

**Files:** `src/verbs.rs`

- [ ] **RED.** Add the corpus accessor and the coverage test. It must fail listing **exactly the 9
      obligations in spec §4** — `ask` × {worker, coder, reviewer, researcher}, `backlog add` × the same
      four, `backlog show` × {orchestrator}. **If it fails with a different set, stop and reconcile
      against the spec before touching any doctrine** — a different set means the corpus or the matcher
      is wrong, not the doctrine.
- [ ] Do **not** fix the doctrine in this task. Task 5 owns that.

```rust
/// The doctrine a model in `role` actually reads at ship time (spec §4).
///
/// `JOIN_BODY` is universal — it is the slash-command body every agent expands
/// before joining. The three `BRIEF_*` lines are appended unconditionally in
/// `herd::brief_orchestrator` (src/herd.rs:278-282) and reach the orchestrator
/// ONLY, so they count for that role alone.
///
/// Deliberately EXCLUDED: `mode_brief` (src/herd.rs:272-275) is conditional on
/// goal mode, and the backlog-item line (:285) is conditional on an active
/// item — neither can satisfy an unconditional obligation. Loadout perks are
/// operator-authored and empty by default.
pub fn doctrine_corpus(role: &str) -> String {
    let mut text = crate::roles::default_role_prompt(role).unwrap_or_default();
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
pub fn obligations() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for v in ALL_VERBS {
        if let Audience::Agents { roles } = v.audience {
            for role in roles {
                out.push((v.path, *role));
            }
        }
    }
    out
}
```

```rust
#[test]
fn obligation_count_is_pinned() {
    assert_eq!(obligations().len(), 83);
}

#[test]
fn every_model_facing_verb_is_named_in_its_roles_doctrine() {
    let mut missing: Vec<String> = Vec::new();
    for (path, role) in obligations() {
        let verb = ALL_VERBS.iter().find(|v| v.path == path).expect("in table");
        let corpus = doctrine_corpus(role);
        let named = std::iter::once(path)
            .chain(verb.aliases.iter().copied())
            .any(|form| names_verb(&corpus, form));
        if !named {
            missing.push(format!(
                "`drover {path}` is not named in {role} doctrine \
                 (src/roles/{role}.md, JOIN_BODY, or the BRIEF_* carriers)"
            ));
        }
    }
    assert!(
        missing.is_empty(),
        "{} model-facing verb(s) unreachable:\n  {}",
        missing.len(),
        missing.join("\n  ")
    );
}
```

**Verify:** `cargo test --lib verbs::` → the coverage test FAILS naming exactly 9 items.

---

## Task 5 — The doctrine content fix (GREEN)

**Files:** `src/roles/worker.md`, `coder.md`, `reviewer.md`, `researcher.md`, `orchestrator.md`,
`src/setup.rs`

- [ ] Add `ask` to the four worker briefs — in each brief's existing blocked/rules section, preserving
      the `send … orchestrator "BLOCKED: …"` route for anything that is *not* an operator-only decision.
      The line must name `drover ask` literally and include `--as <your-id>`.
- [ ] Add `backlog add` to the same four briefs. **`--as <your-id>` must appear inline** — the
      `--as`-less form is the failure mode (it records the item as the operator's and it auto-starts).
- [ ] Add `backlog show` to `orchestrator.md` as unconditional doctrine (today it appears only in the
      runtime-conditional lines `herd.rs:285` / `main.rs:750`).
- [ ] In `JOIN_BODY` (`src/setup.rs:83`) split the alternation `drover task pass|fail <you> <task-id> ...`
      into two literal lines naming `drover task pass` and `drover task fail`.
- [ ] **Budget:** these briefs are read by every agent on every join. Keep each addition to one line.
      Do not restructure the briefs.
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --lib verbs::` → all green, 0 missing. Then confirm the test is not vacuous:
temporarily delete the `ask` line from `worker.md`, re-run, see it fail naming `ask`/`worker`, restore.

---

## Task 6 — Fix the `goal set` contradiction (spec §6.4)

**Files:** `src/herd.rs`

- [ ] **RED.** Add a test asserting the orchestrator brief's no-goal line does **not** instruct
      `drover goal set`, and does route the orchestrator to `drover ask`.
- [ ] **GREEN.** Rewrite the fallback at `src/herd.rs:264`. Today:
      `"No goal set yet — ask the human, then `drover goal set \"...\"`."` — which tells the orchestrator
      to run a verb whose handler hardcodes provenance `store.set_goal("human", &text)`
      (`src/main.rs:1792`), so an obedient orchestrator records the goal **as the human**. Route it to
      the verb it already owns for exactly this case (`drover ask`, per `BRIEF_ASK_LINE`) and leave goal
      authorship with the operator.
- [ ] Do **not** change `cmd_goal_set`'s provenance. That is a wider decision and is out of scope
      (spec §7).
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --lib herd::` green; the new test fails if the old line is restored.

---

## Task 7 — The clap↔inventory parity test (bin)

**Files:** `src/main.rs`

- [ ] Extend the **existing** `#[cfg(test)] mod tests` at `src/main.rs:3243` (do not create a second
      one). `use super::*` already brings the private `Cli` into scope.
- [ ] Add `use clap::CommandFactory;` **inside the test module**, not at file scope — file scope would
      make it an unused import in non-test builds and fail clippy.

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
        // NEVER `.build()` — it injects 133 auto-generated `help` paths (211 vs 78).
        walk(&Cli::command(), "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn every_clap_verb_is_classified_and_every_classified_verb_exists() {
        let paths = clap_paths();
        assert_eq!(paths.len(), 78, "clap path count changed — classify the new verb in src/verbs.rs");
        assert!(
            !paths.iter().any(|p| p.split(' ').any(|seg| seg == "help")),
            "`.build()` was called somewhere — the tree must not contain generated help paths"
        );
        let inventory: Vec<String> = drover::verbs::ALL_VERBS
            .iter()
            .map(|v| v.path.to_string())
            .collect();
        assert_eq!(paths, inventory, "clap tree and src/verbs.rs inventory disagree");
    }
```

- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --bin drover` → 2 passed (this is only the **second** bin test ever). Then
prove it bites: add a throwaway subcommand to the `Command` enum, watch the test fail, remove it.

---

## Task 8 — `drover doctor`: on-disk brief advisory (spec §6.5)

**Files:** `src/doctor.rs`, `src/main.rs`, `tests/cli.rs`

- [ ] **RED.** Test: a workspace whose `.drover/roles/worker.md` differs from the builtin produces a
      `WARN:` line naming `worker` and `drover init --refresh-roles`; an untouched workspace does not.
- [ ] **GREEN.** Add the check to `src/doctor.rs` (payload only — `cmd_doctor` owns every `println!`
      and both prefixes, per the P5 architecture). Compare each `.drover/roles/<builtin>.md` against
      `roles::default_role_prompt(<builtin>)`.
- [ ] **It is a `WARN` and must never touch the exit code.** drover cannot distinguish "customized on
      purpose" from "predates the upgrade", and customization is a documented feature. Per the doctrine
      P5 established — *a check that can fire on a herd which followed drover's own doctrine is not an
      invariant* — the wording must state **both** possibilities, not accuse the operator of being
      stale.
- [ ] Missing file → no warning (an un-inited workspace legitimately has none).
- [ ] `cargo fmt` → clippy → `fmt --check`.

**Verify:** `cargo test --test cli doctor` green; `drover doctor` in a workspace with an edited brief
exits **0**.

---

## Task 9 — Docs, CHANGELOG, and the gated version bump

**Files:** `docs/doctrine.md` (new), `README.md`, `CHANGELOG.md`, `Cargo.toml`, `Cargo.lock`,
`gui/src-tauri/Cargo.toml`, `gui/src-tauri/Cargo.lock`, `gui/package.json` (if versioned), `tests/cli.rs`

- [ ] `docs/doctrine.md`: what the inventory is, the three audiences, how to classify a new verb, and
      the honest limit from spec §8 (ship-time invariant, not runtime; coverage ≠ usage).
- [ ] `README.md`: one pointer line from the "Agent-facing commands" section (`README.md:255`) — note
      that section is a *fourth* hand-maintained list that has drifted, and say the inventory is now the
      source of truth for audience.
- [ ] `CHANGELOG.md`: a `## [0.17.0] — 2026-07-26 — P6 doctrine coverage` entry in house style — lead
      with what an operator gains, and state the C1 reversal plainly (the handoff's headline gap was
      not a gap).
- [ ] **Bump 0.16.0 → 0.17.0 BY CONTENT.** Find every literal first:
      `grep -rn "0\.16\.0" --include=Cargo.toml --include=Cargo.lock --include=*.rs --include=*.json .`
      Then edit, then re-grep and assert **zero** remaining hits outside `CHANGELOG.md`.
- [ ] `tests/cli.rs` pins the version in **two** places (they were at `:2882`/`:2893` at P5's bump and
      **will have moved again** — find them by content, never by line number).
- [ ] **Run `./gate.sh` on the bump commit BEFORE merging** (the P4c lesson, held on P4f and P5): the
      lockfiles regenerate during the gate, so the bump must be gated *before* it is committed-and-merged,
      or the tag lands on a red gate.

**Verify:** `./gate.sh` GREEN, then `git grep -n "0\.16\.0" -- . ':!CHANGELOG.md'` → no hits.

---

## Done means

- `./gate.sh` GREEN on the branch, including the bump commit.
- `cargo test --lib verbs::` — matcher (5), inventory (3), coverage (2) all green.
- `cargo test --bin drover` — 2 passed.
- The coverage test demonstrably bites: removing any one of the nine new doctrine lines fails the build
  naming the verb and the role.
- `drover doctor` warns on a customized brief and still exits 0.
- Merged `--no-ff` to master, annotated tag `v0.17.0` **on the gated merge**, gate GREEN on merged
  master.
