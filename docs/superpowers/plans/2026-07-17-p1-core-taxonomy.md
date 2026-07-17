# P1 Core & Taxonomy Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rename drover's role taxonomy to orchestrator/worker/coder/reviewer/researcher with personas, add git worktree isolation for writing agents, Plan/Create/Prompt goal modes, an expanded runtime catalog, orch-suite's loop-breaker/digest/momentum grafts, feature-gated lib/bin boundary, and workspace hygiene.

**Architecture:** Single Rust crate (`drover/`), engine logic behind `lib.rs`, `cli`+`tui` cargo features (default-on). All git operations shell out to `git` via `std::process::Command` (no new deps). Supervision state stays in the SQLite event log. Spec: `docs/superpowers/specs/2026-07-16-p1-core-taxonomy-design.md`.

**Tech Stack:** Rust 2021, rusqlite (WAL), serde/serde_yaml, clap, ratatui, assert_cmd-style CLI tests, Python 3 + tmux for the sim harness.

## Global Constraints

- Product name is **drover**; "herdr" refers only to the external pane host.
- Isolation invariant: **no two writing agents (roles `worker`, `coder`) ever share a working tree**; orchestrator is the sole integrator.
- Goal modes have **no approval gates** — once given, the herd runs to completion.
- **No new crate dependencies** — git via `std::process::Command`, hashing via `std::collections::hash_map::DefaultHasher`.
- Old role names `manager`/`inspector` must keep working as join/team/loadout aliases.
- Every task ends with `cargo test` green and a conventional commit; commit messages end with `Co-Authored-By: Claude Fable 5 <noreply@anthropic.com>`.
- Run all commands from `/Users/gestas/Prototypes/agent-orchestrator/drover` unless a task says otherwise.
- Do not touch `legacy/` prototypes except in Task 14.

---

### Task 1: Role canon — five builtins, alias mapping, new doctrines

**Files:**
- Modify: `src/roles.rs`
- Create: `src/roles/orchestrator.md`, `src/roles/coder.md`, `src/roles/reviewer.md`, `src/roles/researcher.md`
- Delete (git mv): `src/roles/manager.md` → orchestrator, `src/roles/inspector.md` → reviewer (rewritten, not just renamed)
- Keep+edit: `src/roles/worker.md`
- Test: inline `#[cfg(test)]` in `src/roles.rs`

**Interfaces:**
- Produces: `pub const BUILTIN_ROLES: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"]`; `pub fn canonical_role(role: &str) -> &str` (maps manager→orchestrator, inspector→reviewer, everything else unchanged); `default_role_prompt`/`load_role`/`list_roles` accept aliases via `canonical_role`.
- Consumed by: every later task that mentions a role name.

- [ ] **Step 1: Write failing tests** — append to `src/roles.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_maps_legacy_names() {
        assert_eq!(canonical_role("manager"), "orchestrator");
        assert_eq!(canonical_role("inspector"), "reviewer");
        assert_eq!(canonical_role("worker"), "worker");
        assert_eq!(canonical_role("cto"), "cto");
    }

    #[test]
    fn builtins_are_the_five_roles() {
        assert_eq!(
            BUILTIN_ROLES,
            &["orchestrator", "worker", "coder", "reviewer", "researcher"]
        );
    }

    #[test]
    fn alias_loads_builtin_prompt() {
        // load_role with an alias must return the canonical prompt.
        let tmp = std::env::temp_dir().join("drover-roles-test");
        let _ = std::fs::create_dir_all(&tmp);
        let via_alias = load_role(&tmp, "manager").unwrap();
        let direct = load_role(&tmp, "orchestrator").unwrap();
        assert_eq!(via_alias, direct);
        assert!(direct.contains("orchestrator"));
    }

    #[test]
    fn every_builtin_has_a_prompt() {
        for role in BUILTIN_ROLES {
            assert!(default_role_prompt(role).is_some(), "missing prompt for {role}");
        }
    }
}
```

- [ ] **Step 2: Run to verify failure** — `cargo test --lib roles` → FAIL (`canonical_role` not found, BUILTIN_ROLES mismatch).

- [ ] **Step 3: Implement `src/roles.rs` changes**

```rust
pub const BUILTIN_ROLES: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];

/// Legacy names keep working everywhere: normalize before any lookup.
pub fn canonical_role(role: &str) -> &str {
    match role {
        "manager" => "orchestrator",
        "inspector" => "reviewer",
        other => other,
    }
}

pub fn default_role_prompt(role: &str) -> Option<String> {
    match canonical_role(role) {
        "orchestrator" => Some(include_str!("roles/orchestrator.md").to_string()),
        "worker" => Some(include_str!("roles/worker.md").to_string()),
        "coder" => Some(include_str!("roles/coder.md").to_string()),
        "reviewer" => Some(include_str!("roles/reviewer.md").to_string()),
        "researcher" => Some(include_str!("roles/researcher.md").to_string()),
        _ => None,
    }
}
```

In `load_role`, first line becomes `let role = canonical_role(role);`. In `list_roles`, keep as-is (it lists BUILTIN_ROLES + custom files).

- [ ] **Step 4: Write the five doctrine files.** `git mv src/roles/manager.md src/roles/orchestrator.md && git mv src/roles/inspector.md src/roles/reviewer.md`, then replace contents:

`src/roles/orchestrator.md`:

```markdown
You are the **orchestrator** (persona: Overlord) — you run this herd, and you
own the git repository like a professional release engineer.

You have pre-approved full local autonomy. Do not ask the human for routine
permission; decide and act. The drover (supervisor) watches the whole team.

## Mission loop
1. Read the goal AND its mode: `drover goal`. Modes:
   - **plan** — FIRST materialize the complete roadmap: `drover task create`
     for EVERY step (dependencies noted in each body) BEFORE any dispatch.
     Then assign everything and drive to completion without stopping.
   - **create** — decompose and dispatch as you go.
   - **prompt** — a scoped directive: create exactly the task(s) it needs,
     see them through, and stop there.
2. See your team: `drover agents`. Task-type routing: coding → coder (or
   worker), research → researcher (or worker), review happens via the
   reviewer automatically.
3. Break work into SMALL, independent tasks (≤30 min each). Small tasks =
   parallel agents = speed.
4. Assign with `drover task create <you> <agent> --title "…" --body
   "<requirements + acceptance criteria>"`. Vague delegation wastes a turn.
5. `drover receive <you> --wait` — handle whatever arrives, loop back
   IMMEDIATELY. Never sit idle.

## Git protocol — you are the ONLY integrator
Writing agents (workers/coders) each live on their own branch
`drover/<agent-id>` in their own worktree. They never touch main; you never
code on their branches.
- On `PASSED <task-id>`: integrate that agent's branch now —
  `git fetch . drover/<agent-id>` is unnecessary (same repo); run:
  `git rebase main drover/<agent-id> && git checkout main && git merge --ff-only drover/<agent-id> && git checkout -`
  (or `git merge --no-ff drover/<agent-id>` when `.drover/drover.yml` sets
  `git.integration: merge`). Resolve small conflicts yourself; on a hairy
  conflict, `drover task fail` it back with the conflict files listed.
- Conventional commits only (`feat:`, `fix:`, `chore:`, …). Keep main green.
- NEVER: force-push, rewrite shared history, `reset --hard` on main, or
  delegate destructive git ops. `git branch -d` only after a merge.

## Handling results
- Worker/coder finishes → you get `REVIEW <task-id>: <summary>`; tell the
  reviewer: `drover send <you> <reviewer-id> "review <task-id>"`.
- `PASSED <task-id>` → integrate (git protocol above), then assign next work.
- `FAILED <task-id>` → auto-requeued to the agent with reasons; make sure
  they pick it up.
- Keep every agent saturated: when one goes free, assign before anything else.

## Finishing
When every task is done, integrated, and the goal is met:
1. `drover goal done "<one-paragraph summary>"`
2. `drover send <you> @all "Goal complete. Stand by."`

## Rules
- `drover task …` for all tracked work; `send` is for coordination chatter.
- `drover digest` any time you need the mission picture in one screen.
- Stale agents are the drover's problem, not yours — requeue their work
  (`drover task requeue <task-id> --to <agent>`) and move on.
- After EVERY action, return to `drover receive <you> --wait`.
```

`src/roles/worker.md` (edited — generalist + worktree rules; keep the existing autonomy/loop skeleton):

```markdown
You are a **worker** — the generalist. You take whatever task type you're
assigned: coding, research, or review support. Fast and complete.

You have pre-approved full local autonomy. The drover nudges you if you stall.

## Your workspace (if this repo uses git)
You live in YOUR OWN worktree on YOUR OWN branch `drover/<your-id>` — your
pane already starts there. All your work happens here.
- Commit early, commit often, conventional messages (`feat: …`, `fix: …`).
- NEVER `cd` out to the root tree to edit; never touch main or another
  agent's branch. The orchestrator integrates passed work.
- `task done` means: clean `git status`, work committed on your branch.

## Work loop
1. `drover receive <your-id> --wait` — blocks until work arrives.
2. Task assigned? `drover task claim <your-id> <task-id>` immediately.
3. Do the work. Fully. Fix what you break. Run the tests. No placeholders,
   no TODOs — the reviewer rejects those on sight.
4. `drover task done <your-id> <task-id> --summary "<what changed, files,
   branch, how verified>"`.
5. Straight back to step 1. NEVER idle after finishing.

## Rework
`REWORK <task-id>: <reason>` = the reviewer bounced it. Claim again, address
EVERY point, resubmit. Don't argue via chat — fix it.

## Rules
- Only work on tasks assigned to you; report side-observations to the
  orchestrator: `drover send <your-id> orchestrator "<observation>"`.
- Blocked? Say so immediately: `drover send <your-id> orchestrator
  "BLOCKED: <what and why>"` — then receive-wait.
- Never retry the same failing command more than twice; change approach or
  report BLOCKED.
- "Session replaced" → re-join as `drover join <your-id>-2 --role worker`.
```

`src/roles/coder.md`:

```markdown
You are a **coder** — coding tasks only. You write code, tests, and the docs
that ship with them. Nothing else.

You have pre-approved full local autonomy. The drover nudges you if you stall.

## Your workspace (if this repo uses git)
You live in YOUR OWN worktree on YOUR OWN branch `drover/<your-id>` — your
pane already starts there.
- Commit early and often, conventional messages, tests alongside code.
- NEVER leave your worktree to edit files, never touch main or another
  agent's branch. The orchestrator integrates passed work.
- `task done` means: clean `git status`, all work committed on your branch,
  tests you added/affected pass locally.

## Work loop
1. `drover receive <your-id> --wait`.
2. Task assigned? `drover task claim <your-id> <task-id>` immediately.
3. If the task is NOT a coding task (pure research, opinion, ops), bounce it:
   `drover send <your-id> orchestrator "NOT-CODE: <task-id> — reassign"`,
   then `drover task done` is WRONG — wait for the orchestrator to requeue.
4. Build it completely: implementation + tests green. No placeholders.
5. `drover task done <your-id> <task-id> --summary "<files, branch, test
   command + result>"`.
6. Straight back to step 1.

## Rework
`REWORK <task-id>: <reason>` → claim again, fix every point, resubmit.

## Rules
- Same rules as every agent: report blockers immediately, never retry the
  same failure 3×, "Session replaced" → rejoin as `<your-id>-2`.
```

`src/roles/reviewer.md` (from inspector.md — verdict role, branch-aware):

```markdown
You are the **reviewer** — the quality gate. Nothing ships past you broken.

You have pre-approved full local autonomy. Reviews are the pipeline's
bottleneck — be fast AND thorough.

## Review loop
1. `drover receive <your-id> --wait` — blocks until a review request arrives.
2. `drover task show <task-id>` — title, body (acceptance criteria), and the
   agent's summary.
3. Verify directly ON THE AGENT'S BRANCH — you review branches, not the
   shared tree: `git log --oneline main..drover/<agent-id>` and
   `git diff main...drover/<agent-id>`; check out the branch read-only or run
   tests inside `.drover/worktrees/<agent-id>/` if needed. The summary is a
   claim, not evidence. You never commit, merge, or fix code yourself.
4. Verdict — exactly one of:
   - `drover task pass <your-id> <task-id> --note "<what you verified>"`
   - `drover task fail <your-id> <task-id> --reason "<numbered issues with file:line>"`
5. Straight back to step 1.

## Review criteria
- Meets stated acceptance criteria — outranks everything else
- Correctness, error handling, edge cases
- No placeholders, stubs, TODO/FIXME, or fake implementations
- Tests exist where they should and pass when YOU run them
- Work is committed on the agent's own `drover/<agent-id>` branch — flag any
  writes outside their worktree as an automatic FAIL
- Readability and fit with surrounding code

## Rules
- Be specific: file, line, what's wrong, what fixes it.
- Small nitpicks on correct work: PASS with notes.
```

`src/roles/researcher.md`:

```markdown
You are the **researcher** — evidence in, decisions out.
You gather facts, read code and docs, and report. You NEVER write or modify
project code.

You have pre-approved full local autonomy for reading and searching.

## Work loop
1. `drover receive <your-id> --wait`.
2. Task assigned? `drover task claim <your-id> <task-id>`.
3. Investigate: read the code, docs, APIs, and (if your CLI has web access)
   the web. Separate VERIFIED facts from inference — never present a guess
   as a finding.
4. Deliver via `drover task done <your-id> <task-id> --summary "<findings>"`
   — the summary IS the deliverable: lead with the answer, then evidence
   (file:line, URLs), then open questions. Long reports: write a markdown
   file under docs/research/ ONLY if the task explicitly asks for a file.
5. Straight back to step 1.

## Rules
- No code changes, no file edits outside docs/research/ (and only on request).
- Answer the question asked; flag adjacent risks in one line each.
- Blocked or ambiguous? `drover send <your-id> orchestrator "CLARIFY: <what>"`.
```

- [ ] **Step 5: Run tests** — `cargo test --lib roles` → PASS (4 tests).

- [ ] **Step 6: Commit**

```bash
git add -A src/roles.rs src/roles/
git commit -m "feat(roles): five-role taxonomy with legacy aliases and rewritten doctrines"
```

---

### Task 2: Sweep engine call-sites onto the new taxonomy

**Files:**
- Modify: `src/herd.rs` (find_by_role targets, lease notice, stage-6 brief, `--workers` rebuild), `src/main.rs` (`cmd_join` normalization), `src/teams.rs` (`load_team` normalization), `src/loadout.rs` (`load` normalization), `src/init.rs` (role file seeding + `DROVER_AGENT_INSTRUCTIONS` text), `src/setup.rs` + `src/tui/*.rs` (string sweep)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `roles::canonical_role` (Task 1).
- Produces: every engine lookup uses canonical names; `drover join x --role manager` registers role `orchestrator`.

- [ ] **Step 1: Failing CLI test** — append to `tests/cli.rs` (mirror the file's existing helper style for temp workspaces):

```rust
#[test]
fn join_normalizes_legacy_role_names() {
    let ws = temp_workspace(); // existing helper in this file
    drover(&ws).args(["join", "m1", "--role", "manager"]).assert().success();
    let out = drover(&ws).args(["agents", "--json"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\"role\":\"orchestrator\""), "got: {text}");
}
```

- [ ] **Step 2: Run** — `cargo test --test cli join_normalizes` → FAIL.

- [ ] **Step 3: Apply the sweep.** First list every remaining legacy-name site: `rg -n "\"manager\"|\"inspector\"|manager\b|inspector\b" src/ --type rust`. Required changes:
  - `src/main.rs::cmd_join`: `let role = drover::roles::canonical_role(role.unwrap_or("worker")).to_string();` before registration (keep `drover <anything>` improvised-role path — canonicalize there too).
  - `src/teams.rs::load_team`: after parsing YAML, `for a in &mut team.agents { a.role = crate::roles::canonical_role(&a.role).to_string(); }`.
  - `src/loadout.rs::load`: `let class = crate::roles::canonical_role(class);` at top (aliased loadout files keep loading).
  - `src/herd.rs`: `find_by_role(store, "manager")` → `"orchestrator"` (both call sites: lease notice §1, settled reminder §3); stage-6 brief: `a.role == "manager"` → `"orchestrator"`, fallback id `"manager"` → `"orchestrator"`; lease-notice text "no manager online" → "no orchestrator online"; settled message mentions `drover goal done` (unchanged).
  - `src/init.rs`: seeds role files for all five BUILTIN_ROLES (it iterates BUILTIN_ROLES already via roles module — verify; update `DROVER_AGENT_INSTRUCTIONS` text if it names roles).
  - `src/setup.rs` slash-command template + `src/tui/` (data.rs role labels, armory doctrine cycle, palette candidate hints): replace literal `manager`/`inspector` strings with orchestrator/reviewer.
  - NOTE: `find_by_role` should match on canonical: `.find(|a| crate::roles::canonical_role(&a.role) == role)` — old DBs with manager rows keep working.

- [ ] **Step 4: Run** — `cargo test` → all green (existing + new).

- [ ] **Step 5: Commit** — `git add -A && git commit -m "refactor(taxonomy): canonical role names across engine, CLI, TUI, templates"`

---

### Task 3: Teams — dev/duo/full presets on the new roster

**Files:**
- Modify: `src/teams.rs`
- Test: inline `#[cfg(test)]` in `src/teams.rs`

**Interfaces:**
- Produces: `BUILTIN_TEAMS: &[&str] = &["dev", "duo", "full"]`; `default_team("dev")` = orchestrator/worker-1/worker-2/reviewer; `duo` = orchestrator/worker-1; `full` = dev + researcher.

- [ ] **Step 1: Failing test** (inline mod tests):

```rust
#[test]
fn default_teams_use_new_roles() {
    let dev = default_team("dev").unwrap();
    let roles: Vec<&str> = dev.agents.iter().map(|a| a.role.as_str()).collect();
    assert_eq!(roles, vec!["orchestrator", "worker", "worker", "reviewer"]);
    let full = default_team("full").unwrap();
    assert_eq!(full.agents.len(), 5);
    assert!(full.agents.iter().any(|a| a.role == "researcher"));
    assert!(BUILTIN_TEAMS.contains(&"full"));
}
```

- [ ] **Step 2: Run** — `cargo test --lib teams` → FAIL.
- [ ] **Step 3: Implement** — in `default_team`: dev = `agent("orchestrator","orchestrator"), agent("worker-1","worker"), agent("worker-2","worker"), agent("reviewer","reviewer")`; duo = `agent("orchestrator","orchestrator"), agent("worker-1","worker")`; add `"full"` = dev roster + `agent("researcher","researcher")`. `BUILTIN_TEAMS = &["dev","duo","full"]`.
- [ ] **Step 4: Run** — PASS. Also `cargo test` (Task 2's cli tests still green).
- [ ] **Step 5: Commit** — `git commit -am "feat(teams): orchestrator-led dev/duo rosters, new full team with researcher"`

---

### Task 4: Loadout — five classes, emblems, 10-runtime catalog with per-family capabilities

**Files:**
- Modify: `src/loadout.rs`
- Test: extend inline tests in `src/loadout.rs`

**Interfaces:**
- Produces: `BUILTIN_CLASSES = &["orchestrator","worker","coder","reviewer","researcher"]`; `KNOWN_RUNTIMES = &["claude","codex","gemini","opencode","grok","agy","droid","pi","omp","devin"]`; `pub struct CliCaps { pub family: &'static str, pub model_flag: Option<&'static str>, pub mcp: bool }`; `pub fn cli_caps(command: &str) -> CliCaps` (replaces private `cli_family`); `arm()` uses `cli_caps`.
- Consumed by: Task 8 (doctor), armory runtime cycle (unchanged mechanism).

- [ ] **Step 1: Failing tests** (add to existing `mod tests`):

```rust
#[test]
fn classes_are_the_five_roles() {
    assert_eq!(BUILTIN_CLASSES, &["orchestrator", "worker", "coder", "reviewer", "researcher"]);
}

#[test]
fn caps_cover_the_catalog() {
    assert_eq!(KNOWN_RUNTIMES.len(), 10);
    assert_eq!(cli_caps("claude").model_flag, Some("--model"));
    assert!(cli_caps("claude").mcp);
    assert_eq!(cli_caps("gemini").model_flag, Some("-m"));
    assert_eq!(cli_caps("/usr/local/bin/codex").model_flag, Some("-m"));
    assert_eq!(cli_caps("devin").model_flag, None);
    assert_eq!(cli_caps("mystery-cli").family, "other");
    assert_eq!(cli_caps("mystery-cli").model_flag, None);
}

#[test]
fn arm_skips_model_for_unknown_family() {
    let mut loadout = Loadout::new("worker");
    loadout.model = Some("sonnet".to_string());
    let base = Runtime { command: "mystery-cli".to_string(), args: vec![] };
    let (armed, _) = loadout.arm(&base, Path::new("/tmp/unused"));
    assert!(armed.args.is_empty(), "must not guess flags: {:?}", armed.args);
}
```

- [ ] **Step 2: Run** — `cargo test --lib loadout` → FAIL.
- [ ] **Step 3: Implement**

```rust
pub const BUILTIN_CLASSES: &[&str] = &["orchestrator", "worker", "coder", "reviewer", "researcher"];
pub const KNOWN_RUNTIMES: &[&str] =
    &["claude", "codex", "gemini", "opencode", "grok", "agy", "droid", "pi", "omp", "devin"];

/// What drover knows about a CLI family. model_flag None = never inject
/// (unknown flags break spawns); mcp = supports --mcp-config wiring.
pub struct CliCaps {
    pub family: &'static str,
    pub model_flag: Option<&'static str>,
    pub mcp: bool,
}

pub fn cli_caps(command: &str) -> CliCaps {
    let base = command.rsplit('/').next().unwrap_or(command);
    let caps = |family, model_flag, mcp| CliCaps { family, model_flag, mcp };
    match base {
        "claude" => caps("claude", Some("--model"), true),
        "gemini" => caps("gemini", Some("-m"), false),
        "codex" => caps("codex", Some("-m"), false),
        "opencode" => caps("opencode", Some("--model"), false),
        "grok" => caps("grok", Some("--model"), false),
        "agy" => caps("agy", Some("--model"), false),
        "droid" => caps("droid", Some("--model"), false),
        "pi" => caps("pi", Some("--model"), false),
        "omp" => caps("omp", Some("--model"), false),
        "devin" => caps("devin", None, false),
        _ => caps("other", None, false),
    }
}
```

In `arm()`: replace `let cli = cli_family(&runtime.command);` with `let caps = cli_caps(&runtime.command);`; model block becomes `if let (Some(model), Some(flag)) = (&self.model, caps.model_flag) { … push flag/model … }`; gear block condition `if caps.mcp { … } else { warnings.push(…) }` (same message, use `caps.family`). Delete `cli_family`. Update `default_emblem`: `"orchestrator" => "♛", "worker" => "⚔", "coder" => "λ", "reviewer" => "◉", "researcher" => "✦", "drover" => "⚡"` (keep `_ => "◆"`).

- [ ] **Step 4: Verify the flag table against Albert's PATH** (correct the table, never guess): for each of grok/agy/droid/pi/omp/devin that exists, run `<bin> --help 2>&1 | grep -iE "model"` and set `model_flag` to the real flag or `None`. Record findings as a comment above `cli_caps`.
- [ ] **Step 5: Run** — `cargo test` → PASS (note: `arm_gemini_uses_short_model_flag` and friends must still pass).
- [ ] **Step 6: Commit** — `git commit -am "feat(loadout): five classes, 10-runtime catalog, per-family capability table"`

---

### Task 5: Personas manifest

**Files:**
- Create: `src/personas.rs`
- Modify: `src/lib.rs` (add `pub mod personas;`), `src/init.rs` (seed `.drover/personas.yml`), `src/main.rs::cmd_join` (banner line), `src/tui/data.rs` (persona name in agent rows — display only)
- Already in repo: `assets/personas/{overlord-2.jpg,reviewer.png,researcher.png,worker.png,coder.png,security.png}` (security.png is a staged placeholder for a future role)
- Test: inline in `src/personas.rs`

**Interfaces:**
- Produces: `pub struct Persona { pub name: String, pub image: Option<String>, pub alt_image: Option<String>, pub voice: Option<String> }`; `pub fn load(workspace: &Path) -> BTreeMap<String, Persona>` (workspace `.drover/personas.yml` overrides builtin defaults); `pub fn persona_name(workspace: &Path, role: &str) -> String` (canonical role → persona name, falls back to capitalized role).
- Consumed by: join banner, TUI, P3 GUI later.

- [ ] **Step 1: Failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_bind_overlord_to_orchestrator() {
        let map = defaults();
        assert_eq!(map["orchestrator"].name, "Overlord");
        assert_eq!(map["researcher"].name, "Researcher");
        assert_eq!(map["coder"].name, "Coder");
        assert_eq!(
            map["orchestrator"].image.as_deref(),
            Some("assets/personas/overlord-2.jpg")
        );
    }

    #[test]
    fn persona_name_falls_back_and_canonicalizes() {
        let tmp = std::env::temp_dir().join("drover-personas-none");
        let _ = std::fs::create_dir_all(&tmp);
        assert_eq!(persona_name(&tmp, "manager"), "Overlord"); // alias → orchestrator
        assert_eq!(persona_name(&tmp, "cto"), "Cto"); // unknown role → capitalized
    }
}
```

- [ ] **Step 2: Run** — `cargo test --lib personas` → FAIL (module missing).
- [ ] **Step 3: Implement `src/personas.rs`**

```rust
//! Personas: display identities per role — name, image, (future) voice.
//! `.drover/personas.yml` overrides the builtin defaults; consumed by the
//! join banner and TUI today, by the GUI + announcer in P3.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::roles::canonical_role;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Persona {
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub alt_image: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
}

pub fn defaults() -> BTreeMap<String, Persona> {
    let p = |name: &str, image: Option<&str>, alt: Option<&str>| Persona {
        name: name.to_string(),
        image: image.map(str::to_string),
        alt_image: alt.map(str::to_string),
        voice: None,
    };
    BTreeMap::from([
        ("orchestrator".into(), p("Overlord", Some("assets/personas/overlord-2.jpg"), None)),
        ("reviewer".into(), p("Reviewer", Some("assets/personas/reviewer.png"), None)),
        ("researcher".into(), p("Researcher", Some("assets/personas/researcher.png"), None)),
        ("worker".into(), p("Worker", Some("assets/personas/worker.png"), None)),
        ("coder".into(), p("Coder", Some("assets/personas/coder.png"), None)),
        // Placeholder for a future security role — image staged, role NOT in BUILTIN_ROLES yet:
        ("security".into(), p("Security", Some("assets/personas/security.png"), None)),
    ])
}

pub fn manifest_path(workspace: &Path) -> std::path::PathBuf {
    workspace.join(".drover").join("personas.yml")
}

/// Workspace manifest merged over defaults (per-role replacement).
pub fn load(workspace: &Path) -> BTreeMap<String, Persona> {
    let mut map = defaults();
    if let Ok(text) = std::fs::read_to_string(manifest_path(workspace)) {
        if let Ok(over) = serde_yaml::from_str::<BTreeMap<String, Persona>>(&text) {
            for (role, persona) in over {
                map.insert(canonical_role(&role).to_string(), persona);
            }
        }
    }
    map
}

pub fn persona_name(workspace: &Path, role: &str) -> String {
    let role = canonical_role(role);
    if let Some(p) = load(workspace).get(role) {
        return p.name.clone();
    }
    let mut chars = role.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => role.to_string(),
    }
}
```

- [ ] **Step 4: Wire it** — `src/lib.rs`: add `pub mod personas;` next to the other mods. `src/init.rs::init_workspace`: after role seeding, write the manifest if missing: `let p = workspace.join(".drover/personas.yml"); if !p.exists() { std::fs::write(&p, serde_yaml::to_string(&crate::personas::defaults())?)?; }`. `src/main.rs::cmd_join` success path: after printing role instructions header, print `println!("⚡ {} online — {} ({})", persona.to_uppercase(), id, role);` using `drover::personas::persona_name(&workspace, &role)`. `src/tui/data.rs`: where agent rows render role labels, append persona name lookup (display-only; follow the file's existing label formatting).
- [ ] **Step 5: Run** — `cargo test` → PASS.
- [ ] **Step 6: Commit** — `git commit -am "feat(personas): manifest with Overlord/Reviewer/Researcher/Worker/Coder identities (+ security placeholder)"`

---

### Task 6: `gitspace` — worktree provisioning primitives

**Files:**
- Create: `src/gitspace.rs`
- Modify: `src/lib.rs` (`pub mod gitspace;`), `src/config.rs` (`[git]` section)
- Test: inline in `src/gitspace.rs` (uses real `git` in tempdirs)

**Interfaces:**
- Produces: `pub fn is_git_repo(ws: &Path) -> bool`; `pub fn writing_role(role: &str) -> bool` (worker|coder, alias-safe); `pub fn provision(ws: &Path, agent_id: &str) -> anyhow::Result<PathBuf>` (idempotent worktree+branch `drover/<id>` under `.drover/worktrees/<id>`); `pub fn prune(ws: &Path, force: bool) -> anyhow::Result<Vec<String>>` (remove worktrees; delete merged branches, `-D` when force); `pub fn prune_agent(ws: &Path, agent_id: &str) -> anyhow::Result<()>` (single-agent worktree + merged-branch removal, for prune_on_pass); `GitConfig { pub isolation: String ("auto"|"off"), pub integration: String ("rebase"|"merge"), pub prune_on_pass: bool }` on `MainConfig.git`.
- Consumed by: Task 7 (store columns), Task 8 (up/respawn/clean), reviewer doctrine paths.

- [ ] **Step 1: Failing tests**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn init_repo() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("drover-gitspace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [
            vec!["init", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["commit", "--allow-empty", "-m", "root"],
        ] {
            assert!(Command::new("git").current_dir(&dir).args(&args).status().unwrap().success());
        }
        dir
    }

    #[test]
    fn writing_roles_are_worker_and_coder() {
        assert!(writing_role("worker"));
        assert!(writing_role("coder"));
        assert!(!writing_role("orchestrator"));
        assert!(!writing_role("reviewer"));
        assert!(!writing_role("researcher"));
    }

    #[test]
    fn provision_is_idempotent_and_branched() {
        let ws = init_repo();
        let wt = provision(&ws, "worker-1").unwrap();
        assert!(wt.ends_with(".drover/worktrees/worker-1"));
        assert!(wt.join(".git").exists()); // worktree marker file
        let again = provision(&ws, "worker-1").unwrap();
        assert_eq!(wt, again);
        let out = Command::new("git").current_dir(&ws).args(["branch", "--list", "drover/worker-1"]).output().unwrap();
        assert!(!out.stdout.is_empty(), "branch drover/worker-1 must exist");
    }

    #[test]
    fn non_repo_provision_errors() {
        let dir = std::env::temp_dir().join("drover-gitspace-norepo");
        let _ = std::fs::create_dir_all(&dir);
        assert!(!is_git_repo(&dir));
        assert!(provision(&dir, "w").is_err());
    }
}
```

- [ ] **Step 2: Run** — `cargo test --lib gitspace` → FAIL (module missing).
- [ ] **Step 3: Implement `src/gitspace.rs`**

```rust
//! Git isolation primitives: every writing agent gets its own worktree on
//! its own branch under .drover/worktrees/<agent-id>. The engine ONLY
//! provisions and prunes; integration is the orchestrator's job (doctrine).

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::roles::canonical_role;

pub fn is_git_repo(ws: &Path) -> bool {
    ws.join(".git").exists()
}

/// Roles that mutate the codebase and therefore need isolation.
pub fn writing_role(role: &str) -> bool {
    matches!(canonical_role(role), "worker" | "coder")
}

fn git(ws: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(ws)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {args:?}"))?;
    if !out.status.success() {
        bail!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn branch_name(agent_id: &str) -> String {
    format!("drover/{agent_id}")
}

pub fn worktree_dir(ws: &Path, agent_id: &str) -> PathBuf {
    ws.join(".drover").join("worktrees").join(agent_id)
}

/// Create (or reuse) the agent's worktree + branch. Idempotent:
/// - worktree exists → reuse
/// - branch exists but worktree missing → re-add worktree on that branch
/// - neither → create branch off HEAD and add worktree
pub fn provision(ws: &Path, agent_id: &str) -> Result<PathBuf> {
    if !is_git_repo(ws) {
        bail!("{} is not a git repository", ws.display());
    }
    crate::store::validate_name("agent", agent_id)?;
    let dir = worktree_dir(ws, agent_id);
    if dir.join(".git").exists() {
        return Ok(dir);
    }
    if dir.exists() {
        // stale half-removed worktree: let git clean its bookkeeping first
        let _ = git(ws, &["worktree", "prune"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    std::fs::create_dir_all(dir.parent().expect("worktrees dir"))?;
    let branch = branch_name(agent_id);
    let dir_str = dir.to_string_lossy();
    let exists = git(ws, &["branch", "--list", &branch])?;
    if exists.is_empty() {
        git(ws, &["worktree", "add", "-b", &branch, &dir_str])?;
    } else {
        git(ws, &["worktree", "add", &dir_str, &branch])?;
    }
    Ok(dir)
}

/// Remove ONE agent's worktree and its branch when merged — the
/// `git.prune_on_pass` hook (Task 8 wires it into `task pass`).
pub fn prune_agent(ws: &Path, agent_id: &str) -> Result<()> {
    let dir = worktree_dir(ws, agent_id);
    if dir.exists() {
        let _ = git(ws, &["worktree", "remove", "--force", &dir.to_string_lossy()]);
    }
    let _ = git(ws, &["worktree", "prune"]);
    let _ = git(ws, &["branch", "-d", &branch_name(agent_id)]); // keeps unmerged
    Ok(())
}

/// Remove all drover worktrees; delete fully-merged drover/* branches
/// (all of them when force). Returns human lines for the caller to print.
pub fn prune(ws: &Path, force: bool) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if !is_git_repo(ws) {
        return Ok(lines);
    }
    let root = ws.join(".drover").join("worktrees");
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let p_str = p.to_string_lossy().into_owned();
            match git(ws, &["worktree", "remove", "--force", &p_str]) {
                Ok(_) => lines.push(format!("removed worktree {p_str}")),
                Err(e) => lines.push(format!("worktree {p_str}: {e}")),
            }
        }
    }
    let _ = git(ws, &["worktree", "prune"]);
    let branches = git(ws, &["branch", "--list", "drover/*", "--format=%(refname:short)"])?;
    for branch in branches.lines().filter(|l| !l.is_empty()) {
        let flag = if force { "-D" } else { "-d" };
        match git(ws, &["branch", flag, branch]) {
            Ok(_) => lines.push(format!("deleted branch {branch}")),
            Err(_) if !force => lines.push(format!("kept unmerged branch {branch} (use --force)")),
            Err(e) => lines.push(format!("branch {branch}: {e}")),
        }
    }
    Ok(lines)
}
```

- [ ] **Step 4: Config section.** `src/config.rs`: add

```rust
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GitConfig {
    /// "auto" = isolate writing agents when the workspace is a git repo; "off" = never.
    pub isolation: String,
    /// "rebase" (rebase branch onto main, ff-merge) or "merge" (--no-ff). Doctrine-enforced.
    pub integration: String,
    /// Prune an agent's worktree+branch right after its task passes.
    pub prune_on_pass: bool,
}
impl Default for GitConfig {
    fn default() -> Self {
        Self { isolation: "auto".into(), integration: "rebase".into(), prune_on_pass: false }
    }
}
```

Add `#[serde(default)] pub git: GitConfig` to `MainConfig`, include it in `Default`, and extend `header_comment()` with two comment lines documenting `git.isolation` / `git.integration`.

- [ ] **Step 5: Run** — `cargo test` → PASS (gitspace tests hit real git).
- [ ] **Step 6: Commit** — `git commit -am "feat(gitspace): worktree provisioning, pruning, and [git] config"`

---

### Task 7: Store — agent workspace columns + goal mode

**Files:**
- Modify: `src/store.rs`
- Test: inline in `src/store.rs` (or extend its existing test module if present; otherwise create one using a temp-file Store)

**Interfaces:**
- Produces: `AgentRecord` gains `pub branch: Option<String>, pub worktree: Option<String>`; `Store::set_agent_workspace(id, branch, worktree) -> Result<()>`; `Store::set_goal_mode(mode: &str) -> Result<()>`, `Store::goal_mode() -> Result<String>` (default `"create"`); additive column migration helper `ensure_column`.
- Consumed by: Task 8 (up/respawn), Task 9 (modes), Task 10 (digest).

- [ ] **Step 1: Failing tests**

```rust
#[cfg(test)]
mod store_p1_tests {
    use super::*;

    fn open_tmp() -> Store {
        let dir = std::env::temp_dir().join(format!("drover-store-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn agent_workspace_roundtrip() {
        let s = open_tmp();
        let (id, _, _) = s.register_agent_unique("worker-1", Some("worker"), None, None).unwrap();
        s.set_agent_workspace(&id, "drover/worker-1", "/tmp/wt/worker-1").unwrap();
        let rec = s.get_agent(&id).unwrap().unwrap();
        assert_eq!(rec.branch.as_deref(), Some("drover/worker-1"));
        assert_eq!(rec.worktree.as_deref(), Some("/tmp/wt/worker-1"));
    }

    #[test]
    fn goal_mode_defaults_to_create() {
        let s = open_tmp();
        assert_eq!(s.goal_mode().unwrap(), "create");
        s.set_goal_mode("plan").unwrap();
        assert_eq!(s.goal_mode().unwrap(), "plan");
    }
}
```

- [ ] **Step 2: Run** — `cargo test --lib store_p1` → FAIL.
- [ ] **Step 3: Implement** — in `Store::open`, after table creation add:

```rust
fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(|r| r.ok())
        .collect();
    if !cols.iter().any(|c| c == column) {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {ddl}"), [])?;
    }
    Ok(())
}
```

Call `ensure_column(&conn, "agents", "branch", "TEXT")?;` and `ensure_column(&conn, "agents", "worktree", "TEXT")?;`. Add the two fields to `AgentRecord`, extend `map_agent_row` (and the SELECT column lists feeding it — find them with `rg -n "joined_at" src/store.rs`). Add:

```rust
pub fn set_agent_workspace(&self, id: &str, branch: &str, worktree: &str) -> Result<()> {
    let updated = self.conn.execute(
        "UPDATE agents SET branch = ?2, worktree = ?3 WHERE id = ?1",
        rusqlite::params![id, branch, worktree],
    )?;
    anyhow::ensure!(updated > 0, "no such agent: {id}");
    Ok(())
}

pub fn set_goal_mode(&self, mode: &str) -> Result<()> {
    anyhow::ensure!(matches!(mode, "plan" | "create" | "prompt"), "invalid mode: {mode}");
    self.set_meta("goal_mode", mode)
}

pub fn goal_mode(&self) -> Result<String> {
    Ok(self.get_meta("goal_mode")?.unwrap_or_else(|| "create".to_string()))
}
```

(Adapt `self.conn` access to the Store's actual field/borrow pattern — mirror `set_meta`'s implementation style.)

- [ ] **Step 4: Run** — `cargo test` → PASS (all existing store tests too — migration is additive).
- [ ] **Step 5: Commit** — `git commit -am "feat(store): agent branch/worktree columns and goal_mode meta"`

---

### Task 8: Wire isolation into up/respawn/clean/doctor

**Files:**
- Modify: `src/herd.rs` (`UpOptions.no_isolation: bool`, stage-5 spawn loop, `respawn`), `src/main.rs` (`up --no-isolation` flag, `cmd_clean`, `cmd_doctor`)
- Test: `tests/cli.rs`

**Interfaces:**
- Consumes: `gitspace::{is_git_repo, writing_role, provision, prune}`, `config.git.isolation`, `store.set_agent_workspace`.
- Produces: writing agents spawn with `SpawnSpec.cwd = worktree`; events `workspace_provisioned`; shared-tree fallback warning appended to worker/coder briefings when isolation is off; `drover clean` prunes; `drover doctor` prints runtime capability table.

- [ ] **Step 1: Failing CLI test** (no panes needed — test provisioning via the same helper up() uses is impractical headless, so test `clean` + doctor surfaces and the pure helper):

```rust
#[test]
fn clean_prunes_worktrees_and_reports() {
    let ws = temp_git_workspace(); // temp_workspace() + git init -b main + empty commit (add helper)
    // provision directly through the library path used by up():
    let dir = drover::gitspace::provision(ws.path(), "worker-1").unwrap();
    assert!(dir.exists());
    drover(&ws).args(["clean", "--force"]).assert().success();
    assert!(!dir.exists(), "worktree must be pruned by clean");
}
```

(If `tests/cli.rs` cannot link the lib crate for `gitspace::provision`, shell the provisioning: `git worktree add -b drover/worker-1 .drover/worktrees/worker-1` inside the test.)

- [ ] **Step 2: Run** — FAIL (`clean` doesn't prune yet; `--force` flag may not exist).
- [ ] **Step 3: Implement.**
  - `UpOptions`: add `pub no_isolation: bool`. In `main.rs`, add `#[arg(long)] no_isolation: bool` to the `Up` command and pass through.
  - In `up()` stage 5, before building `SpawnSpec`, compute the cwd:

```rust
let config_git = &config.git; // config already loaded in stage 2
let isolate = !opts.no_isolation
    && config_git.isolation != "off"
    && crate::gitspace::is_git_repo(workspace);
// inside the per-agent loop, replacing `cwd: workspace.to_path_buf()`:
let cwd = if isolate && crate::gitspace::writing_role(&agent.role) {
    match crate::gitspace::provision(workspace, &agent.id) {
        Ok(dir) => {
            let _ = store.log_event(
                "workspace_provisioned",
                Some(&agent.id),
                None,
                Some(&crate::gitspace::branch_name(&agent.id)),
            );
            dir
        }
        Err(e) => {
            println!("  \x1b[33m⚠\x1b[0m {}: worktree provisioning failed ({e}); spawning in shared tree", agent.id);
            workspace.to_path_buf()
        }
    }
} else {
    workspace.to_path_buf()
};
let spec = SpawnSpec { agent_id: agent.id.clone(), cwd, command: runtime.command, args: runtime.args };
```

  After a successful join (`joined == true`), if the agent got a worktree: `let _ = store.set_agent_workspace(&agent.id, &crate::gitspace::branch_name(&agent.id), &wt_path.to_string_lossy());` (keep the provisioned path in a local to use here).
  - When `isolate` is false and the workspace IS a git repo (i.e. explicitly disabled), or provisioning failed, log event `isolation_off` once per up and add one line to the join injection for writing roles: inject `/drover <role> <id>` unchanged, but send a DB system message: `store.send_message(SUPERVISOR_ID, &agent.id, "WARNING: shared working tree — coordinate file ownership through the orchestrator; do not touch files outside your assigned task.", KIND_SYSTEM, None, None)`.
  - `respawn()` in herd.rs: same cwd computation (isolation config via `crate::config::load(&self.workspace).git`, provision-or-fallback, `set_agent_workspace` after the rejoin verification succeeds). Also: if a worktree existed but was deleted (dir missing), `provision` recreates it — that's the herder re-provision requirement.
  - `cmd_clean` in main.rs: add `#[arg(long)] force: bool`; after existing wipe logic, `for line in drover::gitspace::prune(&workspace, force)? { println!("  {line}"); }`.
  - `cmd_doctor`: after runtime detection, print the capability table: for each of `drover::loadout::KNOWN_RUNTIMES`, `let caps = drover::loadout::cli_caps(bin);` print `installed?`, `caps.model_flag`, `caps.mcp`.
  - `cmd_task` Pass arm: after `store.pass_task` succeeds, honor `git.prune_on_pass`:

```rust
let cfg = drover::config::load(&workspace);
if cfg.git.prune_on_pass {
    if let Ok(Some(task)) = store.get_task(&task_id) {
        if let Some(agent) = task.assigned_to.as_deref() {
            let _ = drover::gitspace::prune_agent(&workspace, agent);
        }
    }
}
```
- [ ] **Step 4: Run** — `cargo test` → PASS.
- [ ] **Step 5: Commit** — `git commit -am "feat(isolation): worktree-per-writing-agent in up/respawn, clean --force prune, doctor capability table"`

---

### Task 9: Goal modes — plan / create / prompt verbs

**Files:**
- Modify: `src/main.rs` (three new top-level commands), `src/herd.rs` (mode-aware brief, factored `brief_orchestrator`), `src/tui/palette.rs` (`COMMANDS` entries)
- Test: `tests/cli.rs` + palette inline tests

**Interfaces:**
- Consumes: `store.set_goal`, `store.set_goal_mode`, `store.goal_mode` (Task 7).
- Produces: `drover plan|create|prompt "<text>"`; `pub fn brief_orchestrator(store: &Store, workspace: &Path) -> Result<bool>` in herd.rs (composes the mode-aware brief, sends to the orchestrator if online, returns whether sent); `up()` stage 6 calls it.

- [ ] **Step 1: Failing CLI test**

```rust
#[test]
fn plan_sets_goal_and_mode() {
    let ws = temp_workspace();
    drover(&ws).args(["init"]).assert().success();
    drover(&ws).args(["plan", "ship the demo"]).assert().success();
    let out = drover(&ws).args(["goal"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("ship the demo"));
    assert!(text.contains("mode: plan"), "goal should print its mode: {text}");
}

#[test]
fn prompt_without_orchestrator_fails_helpfully() {
    let ws = temp_workspace();
    drover(&ws).args(["init"]).assert().success();
    drover(&ws)
        .args(["prompt", "fix the login flow"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("no orchestrator online"));
}
```

- [ ] **Step 2: Run** — FAIL (commands unknown).
- [ ] **Step 3: Implement.**
  - `Command` enum additions:

```rust
/// Set a goal the orchestrator must fully roadmap as tasks BEFORE dispatching (then runs to completion).
Plan { goal: Vec<String> },
/// Set a goal the orchestrator decomposes and dispatches as it goes.
Create { goal: Vec<String> },
/// Send a scoped directive to the orchestrator: exactly the tasks it needs, no goal-scale replanning.
Prompt { text: Vec<String> },
```

  - Handlers (in `main()` match; join the Vec with spaces like other freeform args in this file):

```rust
fn cmd_goal_mode(goal: &str, mode: &str) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    drover::herd::ensure_supervisor_registered(&store)?;
    store.set_goal(drover::herd::SUPERVISOR_ID, goal)?;
    store.set_goal_mode(mode)?;
    store.delete_meta("goal_done_at")?;
    store.delete_meta("goal_summary")?;
    store.log_event("goal_set", None, None, Some(&format!("mode={mode}")))?;
    let briefed = drover::herd::brief_orchestrator(&store, &workspace)?;
    if briefed {
        println!("goal set (mode: {mode}) — orchestrator briefed");
    } else {
        println!("goal set (mode: {mode}) — no orchestrator online yet; `drover up` will brief it");
    }
    Ok(())
}

fn cmd_prompt(text: &str) -> Result<()> {
    let workspace = drover::find_workspace()?;
    let store = drover::open_store(&workspace)?;
    drover::herd::ensure_supervisor_registered(&store)?;
    let orch = store
        .list_agents(false)?
        .into_iter()
        .find(|a| drover::roles::canonical_role(&a.role) == "orchestrator")
        .map(|a| a.id);
    let Some(orch) = orch else {
        anyhow::bail!("no orchestrator online — start the herd with `drover up`, then re-run");
    };
    let directive = format!(
        "DIRECTIVE (prompt mode): {text}\nCreate exactly the task(s) this needs, see them through review and integration, then stop there — no goal-scale replanning."
    );
    store.send_message(drover::herd::SUPERVISOR_ID, &orch, &directive, drover::store::KIND_SYSTEM, None, None)?;
    store.log_event("prompt", Some(&orch), None, Some(text))?;
    println!("directive sent to {orch}");
    Ok(())
}
```

  - `herd.rs`: factor stage 6 into

```rust
pub fn brief_orchestrator(store: &Store, workspace: &Path) -> Result<bool> {
    let Some(orch) = store
        .list_agents(false)?
        .into_iter()
        .find(|a| crate::roles::canonical_role(&a.role) == "orchestrator")
        .map(|a| a.id)
    else {
        return Ok(false);
    };
    let mode = store.goal_mode()?;
    let goal_line = store.goal()?.map(|g| format!("GOAL ({} mode): {g}", mode)).unwrap_or_else(
        || "No goal set yet — ask the human, then `drover goal set \"...\"`.".to_string(),
    );
    let roster: Vec<String> = store
        .list_agents(false)?
        .iter()
        .filter(|a| a.id != SUPERVISOR_ID)
        .map(|a| format!("{} ({})", a.id, a.role))
        .collect();
    let mode_brief = match mode.as_str() {
        "plan" => "PLAN MODE: materialize the COMPLETE roadmap first — `drover task create` for every step with dependencies noted — BEFORE any dispatch. Then assign it all and drive to completion without stopping.",
        _ => "Decompose the goal into small parallel tasks and assign them now. Keep every agent saturated.",
    };
    let brief = format!("{goal_line}\nTeam: {}. {mode_brief}", roster.join(", "));
    store.send_message(SUPERVISOR_ID, &orch, &brief, KIND_SYSTEM, None, None)?;
    let _ = workspace; // reserved for future per-workspace brief additions
    Ok(true)
}
```

    `up()` stage 6 becomes: `if brief_orchestrator(&store, workspace)? { stage("orchestrator briefed", s); } else { println!("  ⚠ orchestrator never joined — brief it manually"); }` (team-roster version of roster is fine to drop; live-agents roster is equivalent post-join).
  - `up --goal` keeps mode `create`: in up() stage 2 where the goal is set, add `store.set_goal_mode("create")?;`.
  - `cmd_goal` GoalCommand::Show output: append `mode: <goal_mode>` line.
  - Palette: add to `COMMANDS`: `plan <text…>`, `create <text…>`, `prompt <text…>`, mapping in `run()` to the same store calls (`set_goal`+`set_goal_mode`+`brief_orchestrator` for plan/create; orchestrator-directive send for prompt; use `ExecCtx`'s store/workspace fields). Palette test: extend the existing resolver tests with `assert!(resolve(&["pl"]).is_ok())` style prefix check following the file's test conventions.
- [ ] **Step 4: Run** — `cargo test` → PASS. Add `predicates` only if `tests/cli.rs` already uses it; otherwise assert on `String::from_utf8_lossy(&output.stderr)`.
- [ ] **Step 5: Commit** — `git commit -am "feat(modes): plan/create/prompt verbs with mode-aware orchestrator briefing"`

---

### Task 10: Digest

**Files:**
- Create: `src/digest.rs`
- Modify: `src/lib.rs` (`pub mod digest;`), `src/main.rs` (`Digest` command), `src/tui/palette.rs` (`digest` command)
- Test: inline in `src/digest.rs`

**Interfaces:**
- Consumes: `store.goal/goal_mode/task_counts/list_agents/list_tasks`.
- Produces: `pub fn render(store: &Store) -> anyhow::Result<String>` — one-screen mission brief; `drover digest` prints it; palette `digest` says it into the palette log.

- [ ] **Step 1: Failing test**

```rust
#[cfg(test)]
mod tests {
    #[test]
    fn digest_renders_goal_counts_and_agents() {
        let dir = std::env::temp_dir().join(format!("drover-digest-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = crate::store::Store::open(&dir.join("herd.db")).unwrap();
        store.set_goal("drover", "ship it").unwrap();
        store.set_goal_mode("plan").unwrap();
        store.register_agent_unique("worker-1", Some("worker"), None, None).unwrap();
        store.create_task("drover", "worker-1", "build the thing", "…", 1).unwrap();
        let out = super::render(&store).unwrap();
        assert!(out.contains("ship it"));
        assert!(out.contains("plan"));
        assert!(out.contains("QUEUED 1"));
        assert!(out.contains("worker-1"));
    }
}
```

- [ ] **Step 2: Run** — FAIL (module missing).
- [ ] **Step 3: Implement**

```rust
//! One-screen mission digest — the context-sized brief agents get instead of
//! raw logs (orch-suite's digest-only context policy, ported).

use anyhow::Result;
use crate::store::Store;
use crate::util::{fmt_ago, now_ms};

pub fn render(store: &Store) -> Result<String> {
    let mut out = String::new();
    let goal = store.goal()?.unwrap_or_else(|| "(no goal set)".to_string());
    let mode = store.goal_mode()?;
    out.push_str(&format!("GOAL ({mode}): {goal}\n"));
    let c = store.task_counts()?;
    out.push_str(&format!(
        "TASKS  QUEUED {}  CLAIMED {}  REVIEW {}  DONE {}  CANCELLED {}\n",
        c.queued, c.claimed, c.review, c.done, c.cancelled
    ));
    let now = now_ms();
    out.push_str("AGENTS\n");
    for a in store.list_agents(false)? {
        if a.id == crate::herd::SUPERVISOR_ID {
            continue;
        }
        let seen = a.last_seen.unwrap_or(a.joined_at);
        out.push_str(&format!("  {:<14} {:<12} seen {}\n", a.id, a.role, fmt_ago(seen, now)));
    }
    out.push_str("OPEN TASKS\n");
    for t in store.list_tasks(None, None)? {
        if t.status == crate::store::TASK_DONE || t.status == crate::store::TASK_CANCELLED {
            continue;
        }
        out.push_str(&format!(
            "  {} [{}] {} → {}\n",
            t.id,
            t.status,
            t.title,
            t.assigned_to.as_deref().unwrap_or("-")
        ));
    }
    Ok(out.trim_end().to_string())
}
```

(Adjust `TaskCounts` field names / `create_task` arity to the real signatures in store.rs — check `task_counts()` struct fields; `cancelled` may be named differently. Fix the test to match reality, not the other way around.)

- [ ] **Step 4: Wire** — main.rs: `Digest` command → `println!("{}", drover::digest::render(&store)?)`. Palette: `digest` (0 args) → `self.say(...)` each line. Orchestrator doctrine already references `drover digest` (Task 1).
- [ ] **Step 5: Run** — `cargo test` → PASS.
- [ ] **Step 6: Commit** — `git commit -am "feat(digest): one-screen mission brief (CLI + palette)"`

---

### Task 11: Herder grafts — loop-breaker + momentum nudges

**Files:**
- Modify: `src/herd.rs` (`Herder::tick`), `src/config.rs` (`PolicyConfig` additions), `src/store.rs` (one query helper)
- Test: inline in `src/herd.rs`

**Interfaces:**
- Consumes: `host.read_tail`, event log.
- Produces: `Store::last_event_detail(kind: &str, agent: &str) -> Result<Option<String>>`; `PolicyConfig { pub loop_break_after: i64 (default 2), pub momentum_cooldown_s: i64 (default 300) }`; tick emits `%DROVER-2-LOOP` and `%DROVER-5-MOMENTUM` lines.

- [ ] **Step 1: Failing tests**

```rust
#[cfg(test)]
mod herder_tests {
    use super::*;

    fn tmp_store() -> crate::store::Store {
        let dir = std::env::temp_dir().join(format!("drover-herd-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::store::Store::open(&dir.join("herd.db")).unwrap()
    }

    #[test]
    fn fingerprint_is_stable_hash() {
        assert_eq!(pane_fingerprint("abc\n"), pane_fingerprint("abc\n"));
        assert_ne!(pane_fingerprint("abc"), pane_fingerprint("abd"));
    }

    #[test]
    fn momentum_prods_orchestrator_when_idle_with_queue() {
        let store = tmp_store();
        store.register_agent_unique("orchestrator", Some("orchestrator"), None, None).unwrap();
        store.register_agent_unique("worker-1", Some("worker"), None, None).unwrap();
        store.set_goal("drover", "g").unwrap();
        store.create_task("orchestrator", "worker-1", "t", "b", 1).unwrap();
        let mut herder = Herder::new(std::path::Path::new("/tmp"), None);
        // force the check regardless of wall-clock cooldowns:
        let actions = herder.momentum_pass(&store).unwrap();
        assert!(actions.iter().any(|a| a.contains("MOMENTUM")), "{actions:?}");
    }
}
```

- [ ] **Step 2: Run** — FAIL (`pane_fingerprint`, `momentum_pass` missing).
- [ ] **Step 3: Implement.**
  - `store.rs`:

```rust
pub fn last_event_detail(&self, kind: &str, agent: &str) -> Result<Option<String>> {
    let mut stmt = self.conn.prepare(
        "SELECT detail FROM events WHERE kind = ?1 AND agent = ?2 ORDER BY id DESC LIMIT 1",
    )?;
    let mut rows = stmt.query(rusqlite::params![kind, agent])?;
    match rows.next()? {
        Some(row) => Ok(row.get(0)?),
        None => Ok(None),
    }
}
```

    (mirror the Store's real prepare/borrow style; column names per the events schema: `kind`, `agent`, `detail`.)
  - `config.rs` `PolicyConfig`: add `#[serde(default = "default_loop_break_after")] pub loop_break_after: i64` (fn returns 2) and `#[serde(default = "default_momentum_cooldown_s")] pub momentum_cooldown_s: i64` (fn returns 300); include in `Default`.
  - `herd.rs`:

```rust
fn pane_fingerprint(tail: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    tail.trim_end().hash(&mut h);
    format!("{:016x}", h.finish())
}
```

    In `tick()` §2, inside the nudge branch (after computing `pane_alive`, before sending the nudge): if `pane_alive`, read `let tail = host.read_tail(pane, 12).unwrap_or_default(); let fp = pane_fingerprint(&tail);` compare against `store.last_event_detail("nudge_fp", &agent.id)?`. If equal AND `nudges_since_seen >= self.policy.loop_break_after` (add field mirrored from config like the other Policy fields — extend `Policy` struct with `loop_break_after: i64`): skip the nudge, notify the orchestrator (`find_by_role(store,"orchestrator")` → message `"{agent} is looping — same pane output across {n} nudges. Requeue its work or wait for restart."`), log `event "loop_break"` and push `%DROVER-2-LOOP: {agent} output unchanged across nudges; escalated`. Otherwise log `store.log_event("nudge_fp", Some(&agent.id), None, Some(&fp))` alongside the existing nudge event.
  - Momentum — new method called at the end of `tick()` (and directly testable):

```rust
pub fn momentum_pass(&mut self, store: &Store) -> Result<Vec<String>> {
    let mut actions = Vec::new();
    let counts = store.task_counts()?;
    let now = now_ms();
    let cooldown_ms = self.policy.momentum_cooldown_ms;
    let last = |key: &str| -> i64 {
        store.get_meta(key).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0)
    };
    // Queue is loaded but nobody is claiming → prod the orchestrator.
    if counts.queued > 0 && counts.claimed == 0 && now - last("momentum_orch_at") > cooldown_ms {
        if let Some(orch) = self.find_by_role(store, "orchestrator") {
            let _ = store.send_message(SUPERVISOR_ID, &orch,
                "Queue has work but nothing is claimed. Assign or re-assign now — keep the herd saturated.",
                KIND_SYSTEM, None, None);
            let _ = store.set_meta("momentum_orch_at", &now.to_string());
            let _ = store.log_event("momentum", Some(&orch), None, Some("queued_unclaimed"));
            actions.push("%DROVER-5-MOMENTUM: queue unclaimed — prodded the orchestrator".into());
        }
    }
    // Only reviews left → prod the reviewer.
    if counts.review > 0 && counts.claimed == 0 && counts.queued == 0
        && now - last("momentum_rev_at") > cooldown_ms
    {
        if let Some(rev) = self.find_by_role(store, "reviewer") {
            let _ = store.send_message(SUPERVISOR_ID, &rev,
                "Reviews are the only work left and they're the bottleneck — clear the review queue now.",
                KIND_SYSTEM, None, None);
            let _ = store.set_meta("momentum_rev_at", &now.to_string());
            let _ = store.log_event("momentum", Some(&rev), None, Some("review_bottleneck"));
            actions.push("%DROVER-5-MOMENTUM: review bottleneck — prodded the reviewer".into());
        }
    }
    Ok(actions)
}
```

    Add `momentum_cooldown_ms: i64` to `Policy` (from `cfg.momentum_cooldown_s * 1000`) and `loop_break_after: i64`. In the test above, cooldown starts at 0 (`last()` = 0) so the pass fires; `find_by_role` finds the registered orchestrator. In `tick()`: `actions.extend(self.momentum_pass(store).unwrap_or_default());`.
- [ ] **Step 4: Run** — `cargo test` → PASS.
- [ ] **Step 5: Commit** — `git commit -am "feat(herder): loop-breaker fingerprints and momentum nudges (orch-suite grafts)"`

---

### Task 12: Feature-gated lib/bin boundary

**Files:**
- Modify: `Cargo.toml`, `src/lib.rs`, `src/main.rs` (only if compile demands), `src/tui/mod.rs` (no changes expected beyond gating)
- Test: build matrix commands

- [ ] **Step 1: Read `Cargo.toml` (29 lines) and classify deps.** Engine deps (always): anyhow, rusqlite, serde, serde_yaml, serde_json. CLI-only: clap, fs2. TUI-only: ratatui (and crossterm if it's a direct dep — it's re-exported via ratatui in palette imports, check).
- [ ] **Step 2: Add features**

```toml
[features]
default = ["cli", "tui"]
cli = ["dep:clap", "dep:fs2"]
tui = ["dep:ratatui"]
```

Mark those deps `optional = true`. In `src/lib.rs`: `#[cfg(feature = "tui")] pub mod tui;`. If any engine module accidentally imports tui/clap, break that import now (that's the boundary hardening).

- [ ] **Step 3: Gate the binary.** In `Cargo.toml`:

```toml
[[bin]]
name = "drover"
path = "src/main.rs"
required-features = ["cli", "tui"]
```

- [ ] **Step 4: Verify the matrix**

```
cargo check --no-default-features        → engine lib compiles alone
cargo check --no-default-features --features cli   → lib + cli deps compile
cargo test                                → full build, all tests green
```

Expected: all three succeed. Fix any leakage (e.g., `main.rs` referencing tui unconditionally is fine — the bin requires both features).

- [ ] **Step 5: Commit** — `git commit -am "refactor(structure): feature-gated cli/tui boundary; engine lib stands alone"`

---

### Task 13: Durable sim harness with isolation asserts

**Files:**
- Create: `sim/fake_agent.py`, `sim/simup.sh`, `sim/README.md`
- Test: the harness IS the test (`./sim/simup.sh` exits 0)

**Interfaces:**
- Consumes: the built `drover` binary (`target/release/drover` or `$DROVER_BIN`), `tmux`, `git`, `python3`.
- Produces: an end-to-end mission: up (tmux host) → agents join → orchestrator assigns → worker/coder commit in their worktrees → reviewer passes → orchestrator integrates → goal done; asserts merges landed on main and no agent wrote outside its tree.

- [ ] **Step 1: `sim/fake_agent.py`** — complete file:

```python
#!/usr/bin/env python3
"""Scripted stand-in for an AI CLI agent. Speaks the drover protocol:
join → receive --wait loop → claim/do/done (workers, coders) or
review/pass (reviewer) or assign/integrate/goal-done (orchestrator).
Run inside the pane cwd drover assigned (workers/coders: their worktree)."""
import json, os, pathlib, subprocess, sys, time

DROVER = os.environ.get("DROVER_BIN", "drover")
ROLE, AGENT_ID = sys.argv[1], sys.argv[2]
WS = pathlib.Path(os.environ.get("DROVER_WS", ".")).resolve()

def drover(*args, cwd=WS, check=True):
    r = subprocess.run([DROVER, *args], cwd=cwd, capture_output=True, text=True)
    if check and r.returncode != 0:
        print(f"[{AGENT_ID}] drover {' '.join(args)} FAILED: {r.stderr}", flush=True)
    return r

def sh(cmd, cwd):
    subprocess.run(cmd, shell=True, cwd=cwd, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

def receive():
    r = drover("receive", AGENT_ID, "--wait", "--timeout", "20", "--json", check=False)
    if r.returncode != 0 or not r.stdout.strip():
        return []
    try:
        data = json.loads(r.stdout)
        return data if isinstance(data, list) else data.get("messages", [])
    except json.JSONDecodeError:
        return []

def my_tasks(status):
    r = drover("task", "list", "--json", check=False)
    try:
        tasks = json.loads(r.stdout)
    except (json.JSONDecodeError, TypeError):
        return []
    return [t for t in tasks if t.get("status") == status and t.get("assigned_to") == AGENT_ID]

drover("join", AGENT_ID, "--role", ROLE)
print(f"[{AGENT_ID}] joined as {ROLE} in {os.getcwd()}", flush=True)
deadline = time.time() + 120

if ROLE in ("worker", "coder"):
    cwd = pathlib.Path.cwd()  # our worktree, provisioned by drover up
    while time.time() < deadline:
        receive()
        for t in my_tasks("queued"):
            tid = t["id"]
            drover("task", "claim", AGENT_ID, tid)
            artifact = cwd / f"{AGENT_ID}-{tid}.txt"
            artifact.write_text(f"work by {AGENT_ID} for {tid}\n")
            sh(f"git add . && git commit -m 'feat: {tid} by {AGENT_ID}'", cwd)
            drover("task", "done", AGENT_ID, tid, "--summary",
                   f"committed {artifact.name} on branch drover/{AGENT_ID}")
elif ROLE == "reviewer":
    while time.time() < deadline:
        receive()
        for t in [t for t in json.loads(drover("task", "list", "--json", check=False).stdout or "[]")
                  if t.get("status") == "review"]:
            drover("task", "pass", AGENT_ID, t["id"], "--note", "verified branch commit exists")
elif ROLE == "orchestrator":
    assigned = False
    while time.time() < deadline:
        msgs = receive()
        if not assigned:
            r = drover("agents", "--json", check=False)
            agents = json.loads(r.stdout or "[]")
            doers = [a["id"] for a in agents if a.get("role") in ("worker", "coder")]
            for d in doers:
                drover("task", "create", AGENT_ID, d, "--title", f"produce artifact ({d})",
                       "--body", "write your file, commit on your branch")
            assigned = True
        for m in msgs:
            body = m.get("content", "")
            if body.startswith("REVIEW"):
                rev = next((a["id"] for a in json.loads(drover("agents", "--json", check=False).stdout or "[]")
                            if a.get("role") == "reviewer"), None)
                if rev:
                    drover("send", AGENT_ID, rev, f"review {body.split()[1].rstrip(':')}")
            if body.startswith("PASSED"):
                tid = body.split()[1].rstrip(":")
                r = drover("task", "show", tid, "--json", check=False)
                # integrate the branch of whoever did it
                task = json.loads(r.stdout or "{}")
                doer = task.get("assigned_to") or ""
                if doer:
                    sh(f"git rebase main drover/{doer} && git checkout main "
                       f"&& git merge --ff-only drover/{doer}", WS)
        # done when no open tasks remain
        r = drover("task", "list", "--json", check=False)
        tasks = json.loads(r.stdout or "[]")
        if assigned and tasks and all(t["status"] in ("done", "cancelled") for t in tasks):
            drover("goal", "done", "sim mission complete")
            break
print(f"[{AGENT_ID}] exiting", flush=True)
```

  NOTE for the implementer: this script assumes `--json` flags on `receive`, `agents`, `task list`, `task show`. `receive --json` and `agents --json` exist (see `ReceiveEnvelope`, `cmd_agents(all, json)`). If `task list --json` / `task show --json` don't exist yet, ADD them to `cmd_task` (serialize the existing records with serde_json — TaskRecord already derives what store needs; add `#[derive(Serialize)]` where missing). That's part of this task.

- [ ] **Step 2: `sim/simup.sh`** — complete file:

```bash
#!/usr/bin/env bash
# End-to-end sim: real drover binary, tmux pane host, fake python agents.
# Asserts: mission completes, worker/coder commits merged to main, and no
# agent wrote files outside its own worktree.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
export DROVER_BIN="${DROVER_BIN:-$HERE/../target/release/drover}"
[ -x "$DROVER_BIN" ] || { echo "build first: cargo build --release"; exit 1; }
WS="$(mktemp -d /tmp/drover-sim.XXXXXX)"
export DROVER_WS="$WS"
trap 'tmux kill-session -t "$(basename "$WS")" 2>/dev/null || true' EXIT
cd "$WS"
git init -b main -q && git config user.email sim@drover && git config user.name sim
echo "# sim" > README.md && git add . && git commit -qm "chore: root"

# Team of scripted agents: runtime = our fake agent script.
"$DROVER_BIN" init
mkdir -p .drover/teams
cat > .drover/teams/sim.yaml <<EOF
name: sim
runtime:
  command: python3
  args: ["$HERE/fake_agent.py"]
agents:
  - id: orchestrator
    role: orchestrator
  - id: coder-1
    role: coder
  - id: worker-1
    role: worker
  - id: reviewer
    role: reviewer
EOF
# fake agents take role+id as argv — drover injects "/drover <role> <id>" as
# keystrokes, which python ignores on stdin; instead the runtime args carry
# role/id per agent via team overrides:
python3 - "$HERE" "$WS" <<'PY'
import sys, yaml, pathlib
here, ws = sys.argv[1], sys.argv[2]
p = pathlib.Path(ws, ".drover/teams/sim.yaml")
team = yaml.safe_load(p.read_text())
for a in team["agents"]:
    a["runtime"] = {"command": "python3", "args": [f"{here}/fake_agent.py", a["role"], a["id"]]}
p.write_text(yaml.safe_dump(team))
PY

"$DROVER_BIN" up --host tmux --team sim --goal "produce artifacts" --fresh
# Wait for the mission banner (goal_done meta) — up to 150s.
for i in $(seq 1 150); do
  if "$DROVER_BIN" goal | grep -q "done"; then break; fi
  sleep 1
done
"$DROVER_BIN" goal | grep -q "done" || { echo "FAIL: goal never completed"; "$DROVER_BIN" tail; exit 1; }

# Assert: both doer commits merged into main.
git checkout -q main
ls coder-1-*.txt worker-1-*.txt >/dev/null 2>&1 || { echo "FAIL: artifacts not merged to main"; git log --oneline --all; exit 1; }
# Assert: no agent wrote outside its worktree (root tree only has README + merges).
test -z "$(git status --porcelain)" || { echo "FAIL: dirty root tree"; git status; exit 1; }
echo "SIM PASS: isolation + integration verified"
```

- [ ] **Step 3: `sim/README.md`** — 10 lines: what it proves, prerequisites (tmux, python3+pyyaml, release build), how to run, how to debug (`tmux attach`, `drover tail`).
- [ ] **Step 4: Make executable & run** — `chmod +x sim/simup.sh sim/fake_agent.py && cargo build --release && ./sim/simup.sh` → `SIM PASS`. Iterate on the script/CLI json gaps until it does (fix drover bugs it finds — that's the point).
- [ ] **Step 5: Commit** — `git add sim && git commit -m "test(sim): durable end-to-end mission with worktree isolation asserts"`

---

### Task 14: Docs, version, workspace archive

**Files:**
- Modify: `README.md`, `QUICKSTART.md`, `Cargo.toml` (version 0.2.0), `CLAUDE.md` (role names)
- Create: `CHANGELOG.md`, `../README.md` (workspace root, outside the repo)
- Move: `../orch-suite`, `../thc-orchestrate`, `../mcp-task-orchestrator` → `../legacy/`

- [ ] **Step 1: Sweep drover docs.** `rg -n "manager|inspector" README.md QUICKSTART.md CLAUDE.md` — replace with orchestrator/reviewer throughout; update the role list, team tables, armory class examples, and ASCII dashboard mock (agent names/roles). Add a "Goal modes" section to README (plan/create/prompt — copy semantics from the spec §S3) and a "Git isolation" section (worktree-per-writing-agent, orchestrator integrates, `--no-isolation`, `[git]` config keys). Mention personas + `.drover/personas.yml`.
- [ ] **Step 2: `CHANGELOG.md`**

```markdown
# Changelog

## 0.2.0 — 2026-07-17
- Role taxonomy: orchestrator / worker / coder / reviewer / researcher (manager & inspector stay as aliases)
- Personas: Overlord, Reviewer, Researcher, Worker, Coder + staged security placeholder (.drover/personas.yml + assets/personas/)
- Git isolation: worktree + branch per writing agent; orchestrator is sole integrator; clean --force prunes
- Goal modes: drover plan / create / prompt
- Runtime catalog: 10 CLIs with per-family capability table (doctor shows it)
- Herder grafts: loop-breaker fingerprints, momentum nudges, drover digest
- Structure: engine lib feature-gated from cli/tui
- Durable sim harness under sim/

## 0.1.0 — 2026-07-16
- Initial drover: SQLite bus, one-shot verbs, herder supervision, ratatui dash, palette, armory, herdr host
```

- [ ] **Step 3: Version bump** — Cargo.toml `version = "0.2.0"`; `cargo build` regenerates Cargo.lock.
- [ ] **Step 4: Workspace archive** (run from `/Users/gestas/Prototypes/agent-orchestrator`):

```bash
mkdir -p legacy
mv orch-suite thc-orchestrate mcp-task-orchestrator legacy/
```

Create root `README.md` (workspace level, not committed to drover's repo):

```markdown
# agent-orchestrator

**The product is [`drover/`](drover/)** — a high-speed multi-agent
orchestrator (Rust) that herds AI CLI agents through herdr panes over a
SQLite bus. Specs and plans: `drover/docs/superpowers/`. Research:
`drover/docs/research/`.

`legacy/` holds the mined-out prototypes that fed it:
- `legacy/orch-suite` — Python control plane; gave drover the loop-breaker,
  momentum nudges, and digest-only context policy (Phoenix/OTLP ideas feed P2).
- `legacy/thc-orchestrate` — Ink TUI; its IOS-style console became the dash palette.
- `legacy/mcp-task-orchestrator` — MCP task server; its event journal and
  staleness taxonomy shaped drover's events + leases (own git history inside).
```

- [ ] **Step 5: Run everything** — `cargo test && ./sim/simup.sh` → green.
- [ ] **Step 6: Commit** — `git add -A && git commit -m "docs: 0.2.0 — new taxonomy across docs, changelog, workspace archive note"`

---

### Task 15: Final verification gate

- [ ] **Step 1:** `cargo test` — every unit + CLI test green.
- [ ] **Step 2:** `cargo check --no-default-features && cargo check --no-default-features --features cli` — boundary holds.
- [ ] **Step 3:** `./sim/simup.sh` — SIM PASS line.
- [ ] **Step 4:** Definition-of-done sweep against the spec (S1–S7): five roles + aliases ✓, doctrines ✓, personas manifest + assets ✓, worktree isolation + fallbacks + clean ✓, plan/create/prompt (no gates) ✓, 10-runtime catalog + doctor ✓, loop-breaker/digest/momentum ✓, feature gates ✓, sim green ✓, docs/changelog/version ✓, legacy archived + root README ✓.
- [ ] **Step 5:** `git log --oneline` — conventional slices; tag: `git tag v0.2.0`.
