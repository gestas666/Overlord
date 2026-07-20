# P3c — Command Deck Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn the read-only drover GUI into a Command Deck that composes a 2/4/6/8 squad, DEPLOYs it as a real herd, and commands the live herd — the first write-capable slice (v0.7.0).

**Architecture:** Reads stay in-proc (the shipped 25ms `data_version` watcher, unchanged). Herd/DB-affecting writes shell out to the `drover` CLI through an allow-listed runner; config-file authoring (team + loadout files) uses the crate's own writers in-proc (`teams::save_team`, `loadout::save`) — no DB handle is ever opened for writing. A new fourth view (tab 4 / key `4`) hosts both Compose and Command modes; the Armory view gains the shared loadout editor.

**Tech Stack:** Rust (drover crate + `drover-gui` Tauri v2 crate), React 18 + Vite + TypeScript + zustand, Vitest (frontend TDD), cargo test/clippy/fmt (Rust). Visual source of truth: `gui/design/deck.html`.

## Global Constraints

*(Copied verbatim from `docs/superpowers/specs/2026-07-19-p3c-command-deck-design.md`. Every task's requirements implicitly include this section.)*

- **Version → v0.7.0**; requirement prefix **`DECK-`** (D10).
- **Write pathway (D3/N01):** reads in-proc; herd/DB-affecting writes shell out to `drover <verb>`; config-file authoring (team/loadout files) uses `teams::save_team` / `loadout::save` in-proc. The GUI process **must not** open a writable/schema-migrating **DB** handle (`Store::open` for writing).
- **Verb allow-list (D9/N02):** the GUI drives only token-free supervisor verbs — `goal set`, `goal done`, `plan`, `create`, `prompt`, `nudge`, `respawn`, `task requeue`, `task cancel`, `leave`, `up`, `up --fresh`. **Never** `send`/`receive`/`task claim/done/pass/fail`. Worktree isolation + orchestrator-sole-integrator stay intact.
- **Data honesty (N03):** every displayed value derives from real data; a gamified label maps to exactly one real command and surfaces it. Consequence counts use: **live = DEPLOYED + HOLDING**, **down = DOWN**, **in-flight = queued + claimed + review**.
- **Text-fit (N05/D11):** all text truncates/ellipsizes gracefully — zero overflow/clipping — at 1440×900 and when narrower.
- **Actions (N04):** quick verbs are fire-then-observe (no optimistic store mutation — the watcher reflects the result); long verbs (`up`, DEPLOY, `respawn`) are supervised async with a pending state; the Command-mode flip is watcher-driven.
- **cli_caps gating (N09):** reads `loadout::cli_caps` via `loadout_options().caps` — never a re-encoded table. Gear + subagents claude-only; model control off when `model_flag` is `None` (droid).
- **Errors (N06/N07):** locate `drover` robustly (configured path → PATH → bundled sidecar) with a clear error if missing; every write failure (shell-out nonzero exit/stderr or in-proc writer error) surfaces (toast + Order-Ledger failure entry) — no silent no-ops.
- **A11y/motion (N08):** honor `prefers-reduced-motion`; visible keyboard focus, WCAG-AA contrast, labeled controls.
- **Styling:** port markup/CSS/animation from the approved `gui/design/deck.html`; reuse `gui/ui/src/theme.css` tokens — do not invent a new visual language.
- **⚙ Build note:** `drover-gui` is a **standalone crate** (not a workspace member) — its Rust tests run via `cd gui/src-tauri && cargo test` or `./gate.sh`, **not** `cargo test -p drover-gui` from the repo root. Run `cargo fmt` before committing Rust (plan code is not guaranteed fmt-clean). Execute via the **Workflow** tool, not bare `Agent` (per the P3a/P3b env note).

---

## File Structure

**drover crate (Rust — additive):**
- `src/teams.rs` — add `save_team`, `runtime_for` (+ `live_agents_of_class` helper if placed here).
- `src/herd.rs` — add public `respawn_agent` / `respawn_class` wrappers (over the private `Herder::respawn`), `live_agents_of_class`, and `select_up_team` (the `up --fresh`→META_TEAM roster fix inside `up()`).
- `src/main.rs` — add the `Respawn { agent, --class }` subcommand + `cmd_respawn` + `parse_respawn`.

**`drover-gui` backend (`gui/src-tauri/src` — additive):**
- `src/main.rs` — new commands `herd_action`, `save_team`, `save_loadout`, `loadout_options`, `list_teams`; helpers `workspace_path`, `resolve_drover_bin`, `run_drover`, `resolve_bin`; types `ActionOutcome`, `AgentSpec`, `LoadoutSpec`, `OptionSources` (incl. `caps` map), `Caps`; the `ALLOWED` verb map; register all in `invoke_handler!`.
- `src/appstate.rs` — add `AppPrefs.drover_path: Option<String>` (`#[serde(default)]`).

**`drover-gui` frontend (`gui/ui/src` — additive):**
- `views/Deck.tsx` — the fourth view (owns `gridSize`, `editorTarget`, `deployedTeam` local state + both mode branches).
- `components/` — `SquadGrid.tsx`, `BayCard.tsx`, `ComposeSlot.tsx`, `ActionRail.tsx`, `MissionControlBar.tsx`, `TextEntry.tsx`, `ConfirmModal.tsx`, `OrderLedger.tsx`, `LoadoutEditor.tsx`.
- `lib/actions.ts` — `ACTIONS`, `consequence`, `commandLabel`, `DEFAULT_NUDGE`, `LONG`.
- `lib/roles.ts` — `BUILTIN_ROLES`, `isBuiltinRole`, `roleColor`, `roleEmblem` (custom-role fallback).
- `store.ts` — `View` += `"deck"`; state `deckMode`, `ledger`, `pending` + actions.
- `api.ts` — `herdAction`, `saveTeam`, `saveLoadout`, `loadoutOptions`, `listTeams`.
- `types.ts` — `DeckMode`, `Order`, `ActionOutcome`, `AgentSpecJs`, `LoadoutSpecJs`, `OptionSources` (incl. inline `caps: Record<string,{model,mcp,subagents}>`), `SlotDraft`.
- `App.tsx` — keydown `4` + `c`/`C`; `deck-full` chrome branch; 4th tabpanel. `components/TopNav.tsx` — 4th tab. `views/Armory.tsx` — mount `<LoadoutEditor>` where `ReArmCTA` was.
- `CHANGELOG.md` / `README.md` / version files — `## [0.7.0]` bump (Task 15).

## Cross-task conventions (read before executing)
1. **cli_caps to the webview (N09):** delivered as a `caps` map inside `loadout_options()` (`OptionSources.caps: Record<runtime,{model,mcp,subagents}>`, built from `loadout::cli_caps`). Both the compose-slot summary (Task 10) and the loadout editor (Task 13) read `options.caps[runtime]`. There is **no** separate `cli_caps` command.
2. **`list_teams` command** (Task 5) backs the DEPLOY overwrite warning (Task 11).
3. **`ConfirmModal` props are `{ action: ActionDef, consequence: string, command: string, onAuthorize, onClose }`** (strings passed in) — Tasks 9 and 13 use this exact shape (Task 12 uses `window.confirm` for its lightweight overwrite guard, not `ConfirmModal`); `consequence(action, arena, target?, deployedTeam?)` (lib/actions.ts) or a caller-built string fills `consequence`.
4. **`Deck.tsx` owns `gridSize` (shared by Command + Compose), `editorTarget: {cls,agentId?}|null`, and `deployedTeam: string|null`.** The `.gridsel` buttons have accessible names `"2"/"4"/"6"/"8"`.
5. **Deck is full-page** like the HUD: App's chrome ternary extends to `view==="deck" ? "app deck-full" : …` (ObjectiveHeader + RosterRail hidden), matching the mockup's own sub-bar/dock.
6. **FRESH RESTART team naming (N03):** the consequence names `deployedTeam` when the deck launched the herd; otherwise it says "the running herd" (never fabricates a team name) — no DTO change (the arena DTO stays frozen; `AgentCardDto.color` is the signature, tier comes from `arena.loadouts`).
7. **`respawn_class` returns an empty list** when no live agent matches — the caller messages "no live agents of class X."

---
### Task 1: `teams::save_team` + `teams::runtime_for` (crate writer + runtime factory)

**Files:**
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/teams.rs`
- Test: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/teams.rs` (append to the existing `#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `TeamConfig`/`TeamAgent`/`Runtime` (teams.rs), `roles::canonical_role` + `roles::list_roles` (roles.rs), private `default_args()` (teams.rs), `load_team` (round-trip verification).
- Produces: `pub fn teams::save_team(workspace:&Path, team:&TeamConfig) -> anyhow::Result<std::path::PathBuf>`; `pub fn teams::runtime_for(command:&str) -> Runtime`. Consumed by DEPLOY (Task 12) and the Tauri `save_team`/`save_loadout` commands (Task 5).

- [ ] **Step 1: Write the failing test** — append to `mod tests` in `src/teams.rs`:
```rust
    #[test]
    fn save_team_round_trips_and_sets_runtime_args() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = TeamConfig {
            name: "strike".into(),
            runtime: Runtime::default(),
            agents: vec![
                TeamAgent { id: "orchestrator".into(), role: "orchestrator".into(), runtime: None },
                // per-pane non-claude override
                TeamAgent { id: "worker-1".into(), role: "worker".into(), runtime: Some(runtime_for("codex")) },
                // per-pane claude override
                TeamAgent { id: "worker-2".into(), role: "worker".into(), runtime: Some(runtime_for("claude")) },
            ],
        };
        let path = save_team(ws, &team).unwrap();
        assert!(path.ends_with(".drover/teams/strike.yaml"), "wrote {}", path.display());
        assert!(path.exists());

        // Round-trips through the canonical loader (roles unchanged for builtins).
        let loaded = load_team(ws, "strike").unwrap();
        assert_eq!(loaded.agents.len(), 3);
        assert_eq!(loaded.agents[1].role, "worker");

        // non-claude override must NOT inherit claude's --dangerously-skip-permissions.
        let codex = loaded.agents[1].runtime.as_ref().unwrap();
        assert_eq!(codex.command, "codex");
        assert!(codex.args.is_empty(), "non-claude args must be empty, got {:?}", codex.args);
        // claude override DOES carry the default arg.
        let claude = loaded.agents[2].runtime.as_ref().unwrap();
        assert_eq!(claude.args, vec!["--dangerously-skip-permissions".to_string()]);
    }

    #[test]
    fn save_team_rejects_unknown_role_and_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = TeamConfig {
            name: "bad".into(),
            runtime: Runtime::default(),
            agents: vec![TeamAgent { id: "x".into(), role: "wizard".into(), runtime: None }],
        };
        let err = save_team(ws, &team).unwrap_err();
        assert!(err.to_string().contains("unknown role: wizard"), "got {err}");
        // validation runs before any write — no partial file.
        assert!(!ws.join(".drover/teams/bad.yaml").exists());
    }
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cargo test -p drover save_team_round_trips_and_sets_runtime_args save_team_rejects_unknown_role_and_writes_nothing`  Expected: FAIL "cannot find function `save_team`/`runtime_for` in this scope"

- [ ] **Step 3: Implement** — add to `src/teams.rs` (after `load_team`; `use anyhow::{Context, Result}` is already imported, `bail!` via `anyhow::bail!`):
```rust
/// Build a per-pane `Runtime` for a runtime-override command. Only `claude`
/// carries drover's default args (`--dangerously-skip-permissions`); every
/// other CLI gets EMPTY args so a non-claude override never inherits a flag it
/// does not understand.
pub fn runtime_for(command: &str) -> Runtime {
    Runtime {
        command: command.to_string(),
        args: if command == "claude" { default_args() } else { Vec::new() },
    }
}

/// Persist a composed roster as a named team file at
/// `.drover/teams/<name>.yaml`. Validates every agent's role by membership in
/// `roles::list_roles(workspace)` (after `canonical_role` normalization) BEFORE
/// writing, so an invalid roster leaves no partial file. Returns the path.
pub fn save_team(workspace: &Path, team: &TeamConfig) -> Result<std::path::PathBuf> {
    let known = crate::roles::list_roles(workspace);
    for a in &team.agents {
        let r = crate::roles::canonical_role(&a.role);
        if !known.iter().any(|x| x == r) {
            anyhow::bail!("unknown role: {r}");
        }
    }
    let dir = workspace.join(".drover").join("teams");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create {}", dir.display()))?;
    let path = dir.join(format!("{}.yaml", team.name));
    let yaml = serde_yaml::to_string(team)?;
    std::fs::write(&path, yaml)
        .with_context(|| format!("failed to write team: {}", path.display()))?;
    Ok(path)
}
```

- [ ] **Step 4: Run test to verify it passes** — Run: `cargo test -p drover save_team_round_trips_and_sets_runtime_args save_team_rejects_unknown_role_and_writes_nothing`  Expected: PASS

- [ ] **Step 5: Commit** — `git add src/teams.rs && git commit -m "feat(cli): add teams::save_team writer + runtime_for factory (DECK-F07/D3/D8)"`

---

### Task 2: public respawn wrappers `herd::respawn_agent` / `herd::respawn_class`

**Files:**
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/herd.rs`
- Test: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/herd.rs` (append to the existing `#[cfg(test)] mod herder_tests` at herd.rs:1000)

**Interfaces:**
- Consumes: private `Herder::respawn(&self, store, agent_id, role) -> Result<bool>` (@505 — stays PRIVATE; the new free-fn wrappers are in the SAME module, so they call it WITHOUT a visibility change), `Herder::new` (@160), `observer_host(workspace)` (@610), `effective_team`/`SUPERVISOR_ID`, `crate::open_store`, `store.get_agent`/`store.list_agents`, `roles::canonical_role`.
- Produces: `pub fn herd::respawn_agent(workspace:&Path, agent_id:&str) -> anyhow::Result<bool>`; `pub fn herd::respawn_class(workspace:&Path, class:&str) -> anyhow::Result<Vec<(String,bool)>>`; private helper `fn live_agents_of_class(store,&str) -> Result<Vec<String>>`. Consumed by the `drover respawn` verb (Task 3) and the GUI RE-ARM NOW pathway (Task 13 via `herd_action`).

> **Coverage note:** the unit tests below cover the no-host / lookup-failure / empty-class / canonical-role-filter paths (no pane host needed). `respawn`'s archive+respawn *success* path and `respawn_class`'s partial-failure path are host-dependent (they spawn real panes) and are exercised by the **T-20 live smoke** in Task 15, not in jsdom/unit tests.

- [ ] **Step 1: Write the failing test** — append to `mod herder_tests` in `src/herd.rs`:
```rust
    fn tmp_workspace() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".drover")).unwrap();
        dir
    }

    #[test]
    fn respawn_agent_errors_on_unknown_target() {
        let ws = tmp_workspace();
        // No host is even needed: the agent lookup fails first.
        let err = respawn_agent(ws.path(), "ghost").unwrap_err();
        assert!(err.to_string().contains("ghost"), "got {err}");
    }

    #[test]
    fn respawn_class_is_empty_with_no_live_match() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();
        store.register_agent_unique("worker-1", Some("worker"), None, None).unwrap();
        drop(store);
        // No reviewers live → returns empty WITHOUT needing a pane host.
        let results = respawn_class(ws.path(), "reviewer").unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn live_agents_of_class_filters_by_canonical_role() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap();
        store.register_agent_unique("orchestrator", Some("orchestrator"), None, None).unwrap();
        store.register_agent_unique("reviewer-1", Some("reviewer"), None, None).unwrap();
        store.register_agent_unique("reviewer-2", Some("inspector"), None, None).unwrap(); // legacy → reviewer
        store.register_agent_unique("worker-1", Some("worker"), None, None).unwrap();
        let mut got = live_agents_of_class(&store, "reviewer").unwrap();
        got.sort();
        assert_eq!(got, vec!["reviewer-1".to_string(), "reviewer-2".to_string()]);
        // A legacy CLASS argument resolves the same way.
        assert_eq!(live_agents_of_class(&store, "inspector").unwrap().len(), 2);
    }
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cargo test -p drover respawn_agent_errors_on_unknown_target respawn_class_is_empty_with_no_live_match live_agents_of_class_filters_by_canonical_role`  Expected: FAIL "cannot find function `respawn_agent`/`respawn_class`/`live_agents_of_class`"

- [ ] **Step 3: Implement** — add free functions to `src/herd.rs` (after `nudge_now`, alongside `observer_host`; `Herder::respawn` stays private — a free fn in the same module can call it):
```rust
/// Restart one agent with its current loadout: looks up the agent's (canonical)
/// role from the store, builds an observer `Herder`, and reuses the supervisor's
/// respawn path (archive registration + spawn a fresh pane + re-inject the join).
/// Errs if the agent is unknown or no pane host is available.
pub fn respawn_agent(workspace: &Path, agent_id: &str) -> Result<bool> {
    let store = crate::open_store(workspace)?;
    let role = store
        .get_agent(agent_id)?
        .map(|a| crate::roles::canonical_role(&a.role).to_string())
        .with_context(|| format!("no such agent: {agent_id}"))?;
    let host = observer_host(workspace)
        .with_context(|| format!("no pane host available to respawn {agent_id}"))?;
    let herder = Herder::new(workspace, Some(host));
    herder.respawn(&store, agent_id, &role)
}

/// Restart every LIVE agent whose canonical role matches `class`, reusing one
/// observer `Herder`. Returns `(agent_id, ok)` per agent; a per-agent failure is
/// logged and surfaced as `ok=false` rather than aborting the batch. Returns an
/// empty vec (no host needed) when no live agent matches; errs only if a match
/// exists but no pane host is available.
pub fn respawn_class(workspace: &Path, class: &str) -> Result<Vec<(String, bool)>> {
    let store = crate::open_store(workspace)?;
    let ids = live_agents_of_class(&store, class)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let want = crate::roles::canonical_role(class).to_string();
    let host = observer_host(workspace)
        .with_context(|| format!("no pane host available to respawn class {class}"))?;
    let herder = Herder::new(workspace, Some(host));
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        match herder.respawn(&store, &id, &want) {
            Ok(ok) => out.push((id, ok)),
            Err(e) => {
                let _ = store.log_event("respawn_failed", Some(&id), None, Some(&e.to_string()));
                eprintln!("%DROVER-3-RESPAWN: {id} respawn failed: {e}");
                out.push((id, false));
            }
        }
    }
    Ok(out)
}

/// IDs of active (non-archived, non-supervisor) agents whose canonical role
/// equals `class`'s canonical role.
fn live_agents_of_class(store: &Store, class: &str) -> Result<Vec<String>> {
    let want = crate::roles::canonical_role(class);
    Ok(store
        .list_agents(false)?
        .into_iter()
        .filter(|a| a.id != SUPERVISOR_ID)
        .filter(|a| crate::roles::canonical_role(&a.role) == want)
        .map(|a| a.id)
        .collect())
}
```

- [ ] **Step 4: Run test to verify it passes** — Run: `cargo test -p drover respawn_agent_errors_on_unknown_target respawn_class_is_empty_with_no_live_match live_agents_of_class_filters_by_canonical_role`  Expected: PASS

- [ ] **Step 5: Commit** — `git add src/herd.rs && git commit -m "feat(cli): public respawn_agent/respawn_class wrappers over Herder::respawn (DECK-F08/F10/D5)"`

---

### Task 3: `drover respawn <agent> | --class <class>` CLI verb

**Files:**
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/main.rs`
- Test: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/main.rs` (new `#[cfg(test)] mod tests` — none exists today)

**Interfaces:**
- Consumes: `herd::respawn_agent`/`herd::respawn_class` (Task 2), `drover::find_workspace`, clap `Command` enum + dispatch `match`.
- Produces: `Command::Respawn { agent: Option<String>, #[arg(long)] class: Option<String> }`, `fn cmd_respawn(agent, class) -> Result<()>`, pure helper `fn parse_respawn(...) -> Result<RespawnTarget>` (enables the "exactly one" unit test without a live herd).

- [ ] **Step 1: Write the failing test** — add a test module at the end of `src/main.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respawn_requires_exactly_one_target() {
        assert!(matches!(
            parse_respawn(Some("coder-1".into()), None).unwrap(),
            RespawnTarget::Agent(ref a) if a == "coder-1"
        ));
        assert!(matches!(
            parse_respawn(None, Some("reviewer".into())).unwrap(),
            RespawnTarget::Class(ref c) if c == "reviewer"
        ));
        // both → rejected
        assert!(parse_respawn(Some("a".into()), Some("b".into())).is_err());
        // neither → rejected
        assert!(parse_respawn(None, None).is_err());
    }
}
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cargo test -p drover --bin drover respawn_requires_exactly_one_target`  Expected: FAIL "cannot find `parse_respawn`/`RespawnTarget`"

- [ ] **Step 3: Implement** — (a) add the enum variant after `Nudge { .. }` (@126) in `enum Command`:
```rust
    /// Restart an agent (or a whole class) with its current loadout
    Respawn {
        /// The agent id to respawn (mutually exclusive with --class)
        agent: Option<String>,
        /// Respawn every LIVE agent of this class instead
        #[arg(long)]
        class: Option<String>,
    },
```
(b) add the dispatch arm in the `match cli.command` (next to the inline `Command::Nudge` arm, @406 — Nudge is handled inline in the dispatch match, not via a separate command fn):
```rust
        Command::Respawn { agent, class } => cmd_respawn(agent, class),
```
(c) add the helper + command fn (near `cmd_leave`, main.rs:768):
```rust
enum RespawnTarget {
    Agent(String),
    Class(String),
}

fn parse_respawn(agent: Option<String>, class: Option<String>) -> Result<RespawnTarget> {
    match (agent, class) {
        (Some(a), None) => Ok(RespawnTarget::Agent(a)),
        (None, Some(c)) => Ok(RespawnTarget::Class(c)),
        (Some(_), Some(_)) => bail!("pass either an agent id or --class, not both"),
        (None, None) => bail!("pass an agent id or --class <class>"),
    }
}

fn cmd_respawn(agent: Option<String>, class: Option<String>) -> Result<()> {
    let workspace = drover::find_workspace()?;
    match parse_respawn(agent, class)? {
        RespawnTarget::Agent(id) => {
            let ok = drover::herd::respawn_agent(&workspace, &id)?;
            if ok {
                println!("Respawned {id}.");
            } else {
                println!("Could not respawn {id} (no pane host).");
            }
            Ok(())
        }
        RespawnTarget::Class(class) => {
            let results = drover::herd::respawn_class(&workspace, &class)?;
            if results.is_empty() {
                println!("No live agents of class '{class}' to respawn.");
            }
            for (id, ok) in results {
                println!("{} {id}", if ok { "✓ respawned" } else { "✗ failed" });
            }
            Ok(())
        }
    }
}
```
(`bail!` is already used throughout `main.rs`, so it is in scope.)

- [ ] **Step 4: Run test to verify it passes** — Run: `cargo test -p drover --bin drover respawn_requires_exactly_one_target`  Expected: PASS

- [ ] **Step 5: Commit** — `git add src/main.rs && git commit -m "feat(cli): add drover respawn <agent>|--class verb (DECK-F10/D5)"`

---

### Task 4: `up --fresh` prefers `META_TEAM` when no `--team`

**Files:**
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/herd.rs` (the `up()` roster-selection block @707-731 + a new `select_up_team` helper)
- Test: `/Users/gestas/Prototypes/agent-orchestrator/drover/src/herd.rs` (append to `mod herder_tests`)

**Interfaces:**
- Consumes: `effective_team` (@643), `META_TEAM` const (@22), `crate::teams::load_team`, `crate::config::load`, `Store::get_meta`, `Store::set_meta`.
- Produces: private `fn select_up_team(store:&Store, workspace:&Path, opts_team:&Option<String>, fresh:bool) -> Result<TeamConfig>`; `up()` now delegates roster selection to it. Behavior change covered by T-03 (CHANGELOG-worthy — recorded in Task 15's CHANGELOG entry).

- [ ] **Step 1: Write the failing test** — append to `mod herder_tests` (uses `tmp_workspace()` from Task 2):
```rust
    #[test]
    fn fresh_restart_prefers_meta_team_over_config_team() {
        let ws = tmp_workspace();
        // config.team says "dev"; the running herd (META_TEAM) is a custom "strike".
        let store = crate::open_store(ws.path()).unwrap();
        let running = TeamConfig {
            name: "strike".into(),
            runtime: crate::teams::Runtime::default(),
            agents: vec![crate::teams::TeamAgent {
                id: "solo".into(), role: "worker".into(), runtime: None,
            }],
        };
        store.set_meta(META_TEAM, &serde_yaml::to_string(&running).unwrap()).unwrap();

        // fresh + no --team → the RUNNING roster.
        let picked = select_up_team(&store, ws.path(), &None, true).unwrap();
        assert_eq!(picked.name, "strike");
        assert_eq!(picked.agents.len(), 1);

        // NOT fresh → falls back to config.team ("dev" builtin), ignoring META_TEAM.
        let default = select_up_team(&store, ws.path(), &None, false).unwrap();
        assert_eq!(default.name, "dev");

        // An explicit --team always wins, even on fresh.
        let explicit = select_up_team(&store, ws.path(), &Some("duo".into()), true).unwrap();
        assert_eq!(explicit.name, "duo");
    }

    #[test]
    fn fresh_restart_without_meta_team_uses_config_default() {
        let ws = tmp_workspace();
        let store = crate::open_store(ws.path()).unwrap(); // no META_TEAM set
        let picked = select_up_team(&store, ws.path(), &None, true).unwrap();
        assert_eq!(picked.name, "dev"); // first fresh launch → config.team default
    }
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cargo test -p drover fresh_restart_prefers_meta_team_over_config_team fresh_restart_without_meta_team_uses_config_default`  Expected: FAIL "cannot find function `select_up_team`"

- [ ] **Step 3: Implement** — (a) add the helper near `effective_team` in `src/herd.rs`:
```rust
/// The roster `drover up` launches. A fresh restart with NO explicit `--team`
/// restarts the RUNNING herd, so it prefers `META_TEAM` (the roster that
/// actually launched) over `config.team`. Every other path — an explicit
/// `--team`, a non-fresh `up`, or a first fresh launch with no `META_TEAM` yet —
/// uses the requested/configured team.
fn select_up_team(
    store: &Store,
    workspace: &Path,
    opts_team: &Option<String>,
    fresh: bool,
) -> Result<TeamConfig> {
    if fresh && opts_team.is_none() && store.get_meta(META_TEAM)?.is_some() {
        return Ok(effective_team(store, workspace));
    }
    let name = opts_team
        .clone()
        .unwrap_or_else(|| crate::config::load(workspace).team.clone());
    crate::teams::load_team(workspace, &name)
}
```
(b) rewrite the `// 2. Team + store` block in `up()` (@707-731) to open the store first and delegate — replace lines from `let config = crate::config::load(workspace);` through the `let store = crate::open_store(workspace)?;` line so `store` is opened BEFORE roster selection:
```rust
    // 2. Team + store
    let s = Instant::now();
    let config = crate::config::load(workspace);
    let store = crate::open_store(workspace)?;
    let mut team = select_up_team(&store, workspace, &opts.team, opts.fresh)?;
    if let Some(n) = opts.workers {
        let mut agents: Vec<_> = team
            .agents
            .iter()
            .filter(|a| a.role != "worker")
            .cloned()
            .collect();
        for i in 1..=n {
            agents.push(crate::teams::TeamAgent {
                id: format!("worker-{i}"),
                role: "worker".to_string(),
                runtime: None,
            });
        }
        team.agents = agents;
    }
    ensure_supervisor_registered(&store)?;
    // Persist the roster that ACTUALLY launched — respawns read this.
    store.set_meta(META_TEAM, &serde_yaml::to_string(&team)?)?;
```
(NOTE: this DELETES the now-duplicate `let store = crate::open_store(workspace)?;` that previously sat at @728, and removes the old `team_name`/`load_team` lines — `config` is still bound because it is used later for `config.host` @747. Leave everything from `if let Some(goal) = &opts.goal` onward unchanged.)

- [ ] **Step 4: Run test to verify it passes** — Run: `cargo test -p drover fresh_restart_prefers_meta_team_over_config_team fresh_restart_without_meta_team_uses_config_default && cargo test -p drover --lib herd`  Expected: PASS (second run guards the unchanged `up`/herder tests)

- [ ] **Step 5: Commit** — `git add src/herd.rs && git commit -m "feat(cli): up --fresh restarts the running herd via META_TEAM when no --team (DECK-F10/N03/D8)"`

---

### Task 5: Tauri write foundation — bin resolver, allow-list runner, in-proc config writers, option sources

**Files:**
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/gui/src-tauri/src/appstate.rs` (add `AppPrefs.drover_path`)
- Modify: `/Users/gestas/Prototypes/agent-orchestrator/drover/gui/src-tauri/src/main.rs` (new commands + helpers + register)
- Test: `/Users/gestas/Prototypes/agent-orchestrator/drover/gui/src-tauri/src/main.rs` (`#[cfg(test)] mod deck_tests`)

**Interfaces:**
- Consumes: `teams::save_team`/`teams::runtime_for` (Task 1), `teams::list_teams` (EXISTING crate fn — do NOT add it to the crate), `roles::list_roles`, `loadout::{save, default_emblem, installed_runtimes, cli_caps, MODEL_PRESETS, available_mcp_servers, available_subagents, Loadout}`, `teams::{TeamConfig, TeamAgent, Runtime}`, `load_prefs`/`save_prefs`/`AppPrefs` (appstate.rs), Tauri `State`/`generate_handler!`.
- Produces: `AppPrefs.drover_path:Option<String>`; commands `herd_action`, `save_team`, `save_loadout`, `loadout_options`, `list_teams`; structs `ActionOutcome`, `AgentSpec`, `LoadoutSpec`, `OptionSources` (incl. `caps` map), `Caps`; helpers `workspace_path`, `resolve_drover_bin`, `resolve_bin`, `lookup_allowed`, `run_drover`, const `ALLOWED`. Consumed by Task 8 (Command mode `herd_action`), Task 12 (DEPLOY `save_team`), Task 11 (overwrite warning `list_teams`), Task 13 (LoadoutEditor `save_loadout`/`loadout_options` incl. `caps`) via the `api.ts` wrappers.

- [ ] **Step 1: Write the failing test** — first extend `appstate.rs` `AppPrefs` (needed to compile the test), then add tests to `main.rs`.

In `appstate.rs`, add the field (with `#[serde(default)]` so existing prefs.json loads):
```rust
    /// Configured path to the `drover` CLI (N06 binary resolver). None = scan PATH.
    #[serde(default)]
    pub drover_path: Option<String>,
```

In `main.rs`, add:
```rust
#[cfg(test)]
mod deck_tests {
    use super::*;
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn allow_list_includes_goal_done_and_rejects_agent_verbs() {
        // supervisor verbs present
        assert_eq!(lookup_allowed("goal_done"), Some(&["goal", "done"][..]));
        assert_eq!(lookup_allowed("respawn"), Some(&["respawn"][..]));
        assert_eq!(lookup_allowed("up_fresh"), Some(&["up", "--fresh"][..]));
        // session-token-gated agent-identity/integration verbs are NOT keys (N02/D9)
        for banned in ["send", "receive", "claim", "done", "pass", "fail",
                       "task_claim", "task_done", "task_pass", "task_fail"] {
            assert!(lookup_allowed(banned).is_none(), "{banned} must not be allow-listed");
        }
    }

    #[test]
    fn resolve_bin_prefers_configured_then_path_then_errors() {
        let tmp = tempfile::tempdir().unwrap();
        // a fake `drover` executable file
        let bin = tmp.path().join("drover");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        let bin_str = bin.to_string_lossy().to_string();

        // configured path that exists wins
        assert_eq!(resolve_bin(Some(&bin_str), None).unwrap(), bin);
        // PATH scan finds it when unconfigured
        assert_eq!(resolve_bin(None, Some(tmp.path().as_os_str())).unwrap(), bin);
        // missing everywhere → typed, actionable error
        let empty = tempfile::tempdir().unwrap();
        let err = resolve_bin(None, Some(empty.path().as_os_str())).unwrap_err();
        assert!(err.contains("Couldn't find the drover CLI"), "got {err}");
    }

    #[test]
    fn run_drover_surfaces_nonzero_exit_and_stderr() {
        // drive `sh` as a stand-in child: prefix ++ args form the argv (no shell string).
        let boom = run_drover(Path::new("sh"), None, &["-c"],
            &["echo boom >&2; exit 2".to_string()]);
        assert!(!boom.ok);
        assert_eq!(boom.code, 2);
        assert!(boom.stderr.contains("boom"));
        // positive control
        let ok = run_drover(Path::new("sh"), None, &["-c"], &["echo hi".to_string()]);
        assert!(ok.ok);
        assert_eq!(ok.code, 0);
        assert!(ok.stdout.contains("hi"));
    }

    #[test]
    fn caps_map_reflects_cli_caps_per_runtime() {
        // The caps map `loadout_options` builds mirrors `loadout::cli_caps`
        // exactly (N09) — claude is fully capable; droid exposes no --model flag
        // and no gear/subagents. Drives the SAME derivation the command uses.
        let claude = drover::loadout::cli_caps("claude");
        let c = Caps { model: claude.model_flag.is_some(), mcp: claude.mcp, subagents: claude.subagents };
        assert!(c.model && c.mcp && c.subagents, "claude caps should be {{true,true,true}}");

        let droid = drover::loadout::cli_caps("droid");
        let d = Caps { model: droid.model_flag.is_some(), mcp: droid.mcp, subagents: droid.subagents };
        assert!(!d.model, "droid exposes no --model flag");
        assert!(!d.mcp && !d.subagents, "droid has no gear/subagents");
    }

    #[test]
    fn list_teams_returns_saved_team_names() {
        // `list_teams` wraps the EXISTING crate fn; a team written by save_team
        // (Task 1) shows up in the listing.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let team = drover::teams::TeamConfig {
            name: "strike".into(),
            runtime: drover::teams::Runtime::default(),
            agents: vec![drover::teams::TeamAgent {
                id: "orchestrator".into(), role: "orchestrator".into(), runtime: None,
            }],
        };
        drover::teams::save_team(ws, &team).unwrap();
        let names = drover::teams::list_teams(ws);
        assert!(names.iter().any(|n| n == "strike"), "got {names:?}");
    }

    #[test]
    fn save_team_command_maps_writer_error_to_err_string() {
        // The save_team command maps any in-proc-writer error to Err(String)
        // (T-06 / N07 — no silent no-op). Drive the writer's failure path with
        // the SAME formatting the command uses and confirm a message surfaces.
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();
        std::fs::create_dir_all(ws.join(".drover")).unwrap();
        let bad = drover::teams::TeamConfig {
            name: "bad".into(),
            runtime: drover::teams::Runtime::default(),
            agents: vec![drover::teams::TeamAgent {
                id: "x".into(), role: "wizard".into(), runtime: None,
            }],
        };
        let out: Result<String, String> = drover::teams::save_team(ws, &bad)
            .map(|p| p.display().to_string())
            .map_err(|e| format!("{e:#}"));
        let msg = out.unwrap_err();
        assert!(msg.contains("unknown role"), "got {msg}");
    }
}
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/src-tauri && cargo test deck_tests`  Expected: FAIL "cannot find `lookup_allowed`/`resolve_bin`/`run_drover`/`Caps`/`list_teams`"

- [ ] **Step 3: Implement** — in `gui/src-tauri/src/main.rs`:

(a) imports — add near the top:
```rust
use serde::Deserialize;
use std::ffi::OsStr;
```

(b) the allow-list, structs, resolver, and runner (place above `fn main`):
```rust
/// Token-free supervisor verbs the GUI may shell out (spec D9). Maps a stable
/// action KEY to its `drover` argv prefix. Deliberately EXCLUDES every
/// session-token-gated agent-identity/integration verb (send/receive/claim/
/// done/pass/fail) — N02.
const ALLOWED: &[(&str, &[&str])] = &[
    ("goal_set", &["goal", "set"]),
    ("goal_done", &["goal", "done"]),
    ("plan", &["plan"]),
    ("create", &["create"]),
    ("prompt", &["prompt"]),
    ("nudge", &["nudge"]),
    ("respawn", &["respawn"]),
    ("task_requeue", &["task", "requeue"]),
    ("task_cancel", &["task", "cancel"]),
    ("leave", &["leave"]),
    ("up", &["up"]),
    ("up_fresh", &["up", "--fresh"]),
];

fn lookup_allowed(verb: &str) -> Option<&'static [&'static str]> {
    ALLOWED.iter().find(|(k, _)| *k == verb).map(|(_, p)| *p)
}

#[derive(Serialize)]
struct ActionOutcome {
    ok: bool,
    code: i32,
    stdout: String,
    stderr: String,
}

/// The open workspace (from GUI prefs). Err when none is open.
fn workspace_path(gui: &Gui) -> Result<PathBuf, String> {
    load_prefs(&gui.data_dir)
        .last
        .map(PathBuf::from)
        .ok_or_else(|| "no workspace open".to_string())
}

/// Locate the `drover` CLI (N06): configured prefs path → PATH scan → typed
/// error. The bundled-sidecar tier from the spec is DEFERRED to backlog for
/// v0.7.0 (a packaging follow-up) — see "Deviations from the spec" at the end
/// of this plan.
fn resolve_drover_bin(gui: &Gui) -> Result<PathBuf, String> {
    let prefs = load_prefs(&gui.data_dir);
    resolve_bin(prefs.drover_path.as_deref(), std::env::var_os("PATH").as_deref())
}

/// Pure resolver used by `resolve_drover_bin` (testable without Tauri State).
fn resolve_bin(configured: Option<&str>, path_var: Option<&OsStr>) -> Result<PathBuf, String> {
    if let Some(p) = configured {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Ok(pb);
        }
    }
    if let Some(paths) = path_var {
        for dir in std::env::split_paths(paths) {
            let cand = dir.join("drover");
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    Err("Couldn't find the drover CLI — set its path in settings or add it to PATH".into())
}

/// Spawn `drover` with an argv array (NO shell interpolation). `cwd` is the
/// workspace so the child's `find_workspace()` resolves. A spawn failure is
/// itself an honest failed outcome (N07), never a silent no-op.
fn run_drover(bin: &Path, cwd: Option<&Path>, prefix: &[&str], args: &[String]) -> ActionOutcome {
    let mut cmd = std::process::Command::new(bin);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.args(prefix).args(args);
    match cmd.output() {
        Ok(out) => ActionOutcome {
            ok: out.status.success(),
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        },
        Err(e) => ActionOutcome {
            ok: false,
            code: -1,
            stdout: String::new(),
            stderr: format!("failed to spawn drover: {e}"),
        },
    }
}
```

> **Descope note (DECK-N06/T-05):** `resolve_bin` intentionally implements only **configured path → PATH → typed error**. The spec's bundled-sidecar tier is deferred to backlog for v0.7.0 (a packaging follow-up) — recorded under "Deviations from the spec" at the end of this plan. The `resolve_bin_prefers_configured_then_path_then_errors` test pins exactly these two tiers + the typed error.

(c) the commands (async runner + in-proc writers + option sources):
```rust
/// Allow-listed supervisor-verb runner (spec D3/D9). async so long verbs
/// (up/respawn) don't block the webview; the blocking spawn runs on the
/// Tauri blocking pool.
#[tauri::command]
async fn herd_action(
    gui: State<'_, Gui>,
    verb: String,
    args: Vec<String>,
) -> Result<ActionOutcome, String> {
    let prefix = lookup_allowed(&verb).ok_or_else(|| format!("action not allowed: {verb}"))?;
    let bin = resolve_drover_bin(&gui)?;
    let ws = workspace_path(&gui)?;
    tauri::async_runtime::spawn_blocking(move || run_drover(&bin, Some(&ws), prefix, &args))
        .await
        .map_err(|e| format!("action task failed: {e}"))
}

#[derive(Deserialize)]
struct AgentSpec {
    id: String,
    role: String,
    runtime: Option<String>,
}

/// Write a composed squad to `.drover/teams/<name>.yaml` in-proc (D3 — no DB
/// handle). Returns the written path.
#[tauri::command]
fn save_team(gui: State<'_, Gui>, name: String, agents: Vec<AgentSpec>) -> Result<String, String> {
    let ws = workspace_path(&gui)?;
    let team = drover::teams::TeamConfig {
        name,
        runtime: drover::teams::Runtime::default(),
        agents: agents
            .into_iter()
            .map(|a| drover::teams::TeamAgent {
                id: a.id,
                role: a.role,
                runtime: a.runtime.map(|c| drover::teams::runtime_for(&c)),
            })
            .collect(),
    };
    drover::teams::save_team(&ws, &team)
        .map(|p| p.display().to_string())
        .map_err(|e| format!("{e:#}"))
}

#[derive(Deserialize)]
struct LoadoutSpec {
    class: String,
    runtime: Option<String>,
    model: Option<String>,
    doctrine: Option<String>,
    perks: Vec<String>,
    gear: Vec<String>,
    subagents: Vec<String>,
}

/// Persist a whole class loadout atomically via `loadout::save` (D3 — no DB).
#[tauri::command]
fn save_loadout(gui: State<'_, Gui>, spec: LoadoutSpec) -> Result<(), String> {
    let ws = workspace_path(&gui)?;
    let lo = drover::loadout::Loadout {
        class: spec.class.clone(),
        emblem: drover::loadout::default_emblem(&spec.class).to_string(),
        runtime: spec.runtime.map(|c| drover::teams::runtime_for(&c)),
        model: spec.model,
        doctrine: spec.doctrine,
        perks: spec.perks,
        gear: spec.gear,
        subagents: spec.subagents,
    };
    drover::loadout::save(&ws, &lo).map_err(|e| format!("{e:#}"))
}

/// Per-runtime capability flags derived from `loadout::cli_caps` (N09) — the ONE
/// source the compose slot + loadout editor gate on (never a re-encoded table).
/// `model` is true iff the CLI exposes a `--model` flag (droid ⇒ false).
#[derive(Serialize)]
struct Caps {
    model: bool,
    mcp: bool,
    subagents: bool,
}

#[derive(Serialize)]
struct OptionSources {
    roles: Vec<String>,
    runtimes: Vec<String>,
    models: Vec<String>,
    mcp: Vec<String>,
    subagents: Vec<String>,
    caps: std::collections::BTreeMap<String, Caps>,
}

/// Option sources for the compose slot + loadout editor — the SAME pub crate
/// reads the TUI armory uses (N09), never a re-encoded copy. `caps` carries the
/// per-runtime cli_caps flags so the webview gates model/gear/subagents honestly.
#[tauri::command]
fn loadout_options(gui: State<'_, Gui>) -> Result<OptionSources, String> {
    let ws = workspace_path(&gui)?;
    let runtimes = drover::loadout::installed_runtimes();
    let caps = runtimes
        .iter()
        .map(|rt| {
            let c = drover::loadout::cli_caps(rt);
            (
                rt.clone(),
                Caps { model: c.model_flag.is_some(), mcp: c.mcp, subagents: c.subagents },
            )
        })
        .collect();
    Ok(OptionSources {
        roles: drover::roles::list_roles(&ws),
        runtimes,
        models: drover::loadout::MODEL_PRESETS.iter().map(|s| s.to_string()).collect(),
        mcp: drover::loadout::available_mcp_servers(),
        subagents: drover::loadout::available_subagents(&ws),
        caps,
    })
}

/// The named team files under `.drover/teams/` — backs the DEPLOY overwrite
/// warning (Task 11). Wraps the EXISTING crate fn `drover::teams::list_teams`.
#[tauri::command]
fn list_teams(gui: State<'_, Gui>) -> Result<Vec<String>, String> {
    let ws = workspace_path(&gui)?;
    Ok(drover::teams::list_teams(&ws))
}
```

(d) register in `invoke_handler` and carry the new pref field through `list_recents`'s `AppPrefs { .. }` literal:
```rust
        .invoke_handler(tauri::generate_handler![
            list_recents,
            open_workspace,
            persona_image,
            set_selected_hero,
            herd_action,
            save_team,
            save_loadout,
            loadout_options,
            list_teams
        ])
```
In `list_recents`, add `drover_path: prefs.drover_path,` to the `AppPrefs { recents, last, selected }` struct literal so the field survives the recents-prune rewrite (only `prefs.recents` is moved earlier, so `prefs.drover_path` is still available).

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/src-tauri && cargo test deck_tests`  Expected: PASS (all six: allow-list, resolve_bin, run_drover, caps map, list_teams, save_team error). Then `cd gui/src-tauri && cargo clippy --all-targets -- -D warnings` Expected: clean.

- [ ] **Step 5: Commit** — `git add gui/src-tauri/src/main.rs gui/src-tauri/src/appstate.rs && git commit -m "feat(gui): Tauri write foundation — bin resolver, allow-list runner, in-proc config writers (DECK-N01/N02/N06/N07/D3/D9)"`
### Task 6: Route the Command Deck as view 4 (store · types · api · App · TopNav · Deck skeleton)

**Files:**
- Modify: `gui/ui/src/store.ts`
- Modify: `gui/ui/src/types.ts`
- Modify: `gui/ui/src/api.ts`
- Modify: `gui/ui/src/App.tsx`
- Modify: `gui/ui/src/components/TopNav.tsx`
- Create: `gui/ui/src/views/Deck.tsx`
- Modify: `gui/ui/src/theme.css` (port deck.html `.sub`/`.modetog` lines 93–100, `.tab` lines 75–83, `.foot` lines 502–507, reduced-motion block 513–524)
- Create/Test: `gui/ui/src/components/deck.test.tsx`

**Interfaces:**
- Consumes: `useGui` store, `Arena`/`ObjectiveDto` types, `invoke` wrapper pattern from `api.ts`.
- Produces: `View = "arena"|"armory"|"hud"|"deck"`; store state `deckMode/ledger/pending` + actions `setDeckMode/pushOrder/setPending`; TS types `DeckMode/Order/ActionOutcome/AgentSpecJs/LoadoutSpecJs/OptionSources` (incl. `caps`); api `herdAction/saveTeam/saveLoadout/loadoutOptions/listTeams`; `Deck` default export with the `[COMMAND|COMPOSE]` toggle + `data-testid` bodies `deck-command`/`deck-compose` that Tasks 7/9 + Tasks 11/12 fill.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/deck.test.tsx`:
```tsx
import { render, fireEvent, screen } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test, vi } from "vitest";

// Only App/api touch Tauri — stub the whole surface (same pattern as hud.test.tsx),
// incl. the new deck write wrappers so a jsdom mount never hits a live backend.
vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/x.yaml"),
  saveLoadout: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: [], models: [], mcp: [], subagents: [], caps: {} })),
}));

const live = (a: Arena, isLive: boolean): Arena => ({
  ...a,
  objective: { ...a.objective, live: isLive },
});

beforeEach(() => {
  useGui.getState().reset();
});

test("key 4 + tab route to the deck (DECK-F01, T-07)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().view).toBe("deck");
  expect(screen.getByRole("tab", { name: /deck/i })).toHaveAttribute("aria-selected", "true");
  // returning to another view still works
  fireEvent.keyDown(window, { key: "1" });
  expect(useGui.getState().view).toBe("arena");
});

test("default mode follows herd liveness; key C toggles it (DECK-F01, T-07)", () => {
  // A LIVE herd opens the deck in COMMAND.
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  const r1 = render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().deckMode).toBe("command");
  expect(screen.getByTestId("deck-command")).toBeInTheDocument();
  // C toggles command <-> compose while the deck is open.
  fireEvent.keyDown(window, { key: "c" });
  expect(useGui.getState().deckMode).toBe("compose");
  expect(screen.getByTestId("deck-compose")).toBeInTheDocument();
  r1.unmount();

  // An IDLE/empty herd opens the deck in COMPOSE.
  useGui.getState().reset();
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, false), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().deckMode).toBe("compose");
});

test("in-view [COMMAND|COMPOSE] toggle drives deckMode (DECK-F01)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  fireEvent.click(screen.getByRole("button", { name: /compose/i }));
  expect(useGui.getState().deckMode).toBe("compose");
  fireEvent.click(screen.getByRole("button", { name: /^command$/i }));
  expect(useGui.getState().deckMode).toBe("command");
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: FAIL "No `deck` in View / `deckMode` undefined / no tab named deck / Deck not routed"

- [ ] **Step 3: Implement**

`types.ts` (append the deck contract mirrors after `RecentsDto`):
```ts
/** Command-deck local view mode (spec DECK-F01). */
export type DeckMode = "command" | "compose";

/** One issued order recorded in the session Order Ledger (spec DECK-F09). */
export interface Order { ts: number; label: string; command: string; ok: boolean; }

/** Mirrors the Rust `ActionOutcome` returned by `herd_action`. */
export interface ActionOutcome { ok: boolean; code: number; stdout: string; stderr: string; }

/** One composed bay → Rust `AgentSpec` (compose/DEPLOY, Tasks 11/12). */
export interface AgentSpecJs { id: string; role: string; runtime: string | null; }

/** Loadout editor payload → Rust `LoadoutSpec` (Task 13). */
export interface LoadoutSpecJs {
  class: string; runtime: string | null; model: string | null; doctrine: string | null;
  perks: string[]; gear: string[]; subagents: string[];
}

/** Mirrors the Rust `OptionSources` from `loadout_options` (Task 5; consumed by Tasks 10/11/13).
 *  `caps` is the per-runtime cli_caps map — the ONE source the compose slot + loadout
 *  editor gate on (N09), never a re-encoded table. */
export interface OptionSources {
  roles: string[]; runtimes: string[]; models: string[]; mcp: string[]; subagents: string[];
  caps: Record<string, { model: boolean; mcp: boolean; subagents: boolean }>;
}
```

`store.ts` — widen the union, add state + reducers (NO domain-mutation reducer — N04/T-16):
```ts
import type { Arena, DeckMode, FeedItem, InitialPayload, Order } from "./types";
// ...
export type View = "arena" | "armory" | "hud" | "deck";
```
Extend `GuiState` + `BaseState` with:
```ts
  deckMode: DeckMode;   // deck-local presentation only (spec DECK-F01)
  ledger: Order[];      // session Order Ledger, newest-first (spec DECK-F09)
  pending: string | null; // long-verb in-flight command label (spec DECK-N04)

  setDeckMode: (m: DeckMode) => void;
  pushOrder: (o: Order) => void;
  setPending: (p: string | null) => void;
```
`INITIAL` gains `deckMode: "command", ledger: [], pending: null,` (default "command" per contract; the Deck derives the liveness default on open). Reducers:
```ts
  setDeckMode: (m) => set({ deckMode: m }),
  pushOrder: (o) => set((s) => ({ ledger: [o, ...s.ledger] })),
  setPending: (p) => set({ pending: p }),
```

`api.ts` — add the write/read wrappers (the only Tauri-touching file). Keys mirror the Rust command params exactly (`open_workspace`/`persona_image` precedent):
```ts
import type {
  ActionOutcome, AgentSpecJs, Arena, FeedItem, InitialPayload,
  LoadoutSpecJs, OptionSources, RecentsDto,
} from "./types";

/** Shell an allow-listed supervisor verb via the Rust runner (spec D9/N04). */
export function herdAction(verb: string, args: string[]): Promise<ActionOutcome> {
  return invoke<ActionOutcome>("herd_action", { verb, args });
}
/** Write a composed team file in-proc (spec D3/F07); returns the file path. */
export function saveTeam(name: string, agents: AgentSpecJs[]): Promise<string> {
  return invoke<string>("save_team", { name, agents });
}
/** Persist a class loadout in-proc, apply-on-next-spawn (spec D3/F08). */
export function saveLoadout(spec: LoadoutSpecJs): Promise<void> {
  return invoke("save_loadout", { spec });
}
/** Option sources matching the TUI armory, incl. the per-runtime `caps` map (spec F08/N09). */
export function loadoutOptions(): Promise<OptionSources> {
  return invoke<OptionSources>("loadout_options");
}
/** Existing team names under `.drover/teams/` — backs the DEPLOY overwrite warning (Task 11). */
export function listTeams(): Promise<string[]> {
  return invoke<string[]>("list_teams");
}
```

`views/Deck.tsx` (skeleton — Task 7 fills command body with `<SquadGrid/>`, Task 9 adds `<MissionControlBar/>`/`<ConfirmModal/>`, Tasks 11/12 fill compose):
```tsx
// The COMMAND DECK view root (spec P3c / DECK-F01). Full-page console like the
// HUD: it owns its own sub-bar mode toggle, hangar grid and right dock, so the
// shell hides ObjectiveHeader + RosterRail for it (App). Modes: COMMAND (issue
// live herd orders) / COMPOSE (build + DEPLOY a squad, Tasks 11/12). The default
// mode is derived from herd liveness on open (DECK-F01), then user-toggled via
// the sub-bar buttons or key "C" (handled in App). Ports gui/design/deck.html.
import { useEffect } from "react";
import { useGui } from "../store";

/** A live herd opens in COMMAND; an idle/empty herd opens in COMPOSE (DECK-F01). */
function livenessMode(arena: ReturnType<typeof useGui.getState>["arena"]): "command" | "compose" {
  return arena && arena.roster.length > 0 && arena.objective.live ? "command" : "compose";
}

export default function Deck() {
  const deckMode = useGui((s) => s.deckMode);
  const setDeckMode = useGui((s) => s.setDeckMode);

  // Derive the default mode from liveness each time the deck is opened. The
  // panel is lazily mounted (App), so this runs on every open — matching the
  // spec's "opens in Compose / opens in Command" language.
  useEffect(() => {
    setDeckMode(livenessMode(useGui.getState().arena));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="deck-full-inner">
      <div className="sub">
        <div className="modetog" role="group" aria-label="Deck mode">
          <button
            type="button"
            aria-pressed={deckMode === "command"}
            onClick={() => setDeckMode("command")}
          >
            <span className="g" aria-hidden="true">▦</span>COMMAND
          </button>
          <button
            type="button"
            aria-pressed={deckMode === "compose"}
            onClick={() => setDeckMode("compose")}
          >
            <span className="g" aria-hidden="true">＋</span>COMPOSE
          </button>
        </div>
      </div>

      {deckMode === "command" ? (
        <div className="deckbody" data-testid="deck-command">
          {/* Task 7 mounts <SquadGrid/>; Task 9 the <MissionControlBar/> + dock ledger */}
        </div>
      ) : (
        <div className="deckbody" data-testid="deck-compose">
          {/* Tasks 11/12 mount the Squad Builder + launch manifest */}
        </div>
      )}
    </div>
  );
}
```

`TopNav.tsx` — add the 4th tab after the HUD tab (port `.tab` styling, lines 75–83 of deck.html):
```tsx
        <button
          className="tab"
          id="tab-deck"
          role="tab"
          aria-selected={view === "deck"}
          aria-controls="deck"
          onClick={() => setView("deck")}
        >
          <span className="glyph">▦</span>Deck<span className="k">[4]</span>
        </button>
```

`App.tsx` — import `Deck`; treat the deck as full-page like the HUD; add key `4` + `c`/`C`; add the 4th tabpanel + footer hint:
```tsx
import Deck from "./views/Deck";
// ...inside onKey switch, after case "3":
        case "4":
          st.setView("deck");
          break;
        case "c":
        case "C":
          if (st.view === "deck") {
            st.setDeckMode(st.deckMode === "command" ? "compose" : "command");
          }
          break;
```
Chrome + panels (extend the hud-full pattern so the deck is full-page too):
```tsx
  const fullPage = view === "hud" || view === "deck";
  // ...
  <div className={view === "hud" ? "app hud-full" : view === "deck" ? "app deck-full" : "app"}>
    <TopNav />
    {!fullPage && <ObjectiveHeader />}
    <div className="body">
      {!fullPage && <RosterRail />}
      <div className="main">
        {/* ...arena / armory / hud sections unchanged... */}
        <section
          className={view === "deck" ? "view on" : "view"}
          id="deck"
          role="tabpanel"
          aria-labelledby="tab-deck"
          hidden={view !== "deck"}
        >
          {view === "deck" ? <Deck /> : null}
        </section>
      </div>
    </div>
    <footer className="foot">
      {/* ...existing hints... */}
      <span className="hint">
        <span className="kbd">4</span> Deck <span className="kbd">C</span> Compose
      </span>
      {/* ...spacer + integ... */}
    </footer>
  </div>
```

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/{store.ts,types.ts,api.ts,App.tsx,theme.css,views/Deck.tsx,components/TopNav.tsx,components/deck.test.tsx}` then `git commit -m "feat(deck): route Command Deck as view 4 with command/compose modes (DECK-F01)"`

---

### Task 7: `SquadGrid` + `BayCard` — the Command-mode bay grid (2/4/6/8, attention-first, OFF-DECK/OPEN-BAY, empty state)

**Files:**
- Create: `gui/ui/src/components/SquadGrid.tsx`
- Create: `gui/ui/src/components/BayCard.tsx`
- Modify: `gui/ui/src/views/Deck.tsx` (mount `<SquadGrid/>` in the `deck-command` body)
- Modify: `gui/ui/src/theme.css` (port deck.html `.control`/`.gridsel` 123–135, `.baygrid`/`.bay` + info/state/pip/xp 149–204, `.bay.empty`/`.bay.overflow`/`.ofc` 229–243, reduced-motion 513–524)
- Test: `gui/ui/src/components/squadgrid.test.tsx`

**Interfaces:**
- Consumes: `useGui` (`arena.roster`, `arena.loadouts`, `personas`), `personaImage` (fetch-on-mount pattern from `RosterRail.tsx`), `setDeckMode` (OPEN-BAY + empty-state route to Compose).
- Produces: `SquadGrid` (Deck-controlled grid size via `gridSize`/`onGridSize` props — NO internal size state, R6; attention-first layout + tiles + overflow list, plus optional `control`/`cards` props) and `BayCard` (one live unit; renders an optional rail via `children`). Task 8 passes `<ActionRail/>` as `BayCard` children.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/squadgrid.test.tsx`:
```tsx
import { useState } from "react";
import { render, fireEvent, screen, within } from "@testing-library/react";
import SquadGrid from "./SquadGrid";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn() }));

const seed = (roster?: Arena["roster"]) => {
  const a = arena as unknown as Arena;
  useGui.getState().applyInitial({
    workspace: "/ws",
    arena: roster ? { ...a, roster } : a,
    feed: [], selected: null,
  });
};

// SquadGrid is Deck-controlled (R6) — no internal size state. This harness owns
// gridSize/onGridSize so clicking a .gridsel button re-renders at the new size.
function Grid({ initial = 8 }: { initial?: number }) {
  const [gridSize, setGridSize] = useState(initial);
  return <SquadGrid gridSize={gridSize} onGridSize={setGridSize} />;
}

beforeEach(() => useGui.getState().reset());

test("renders one bay card per roster agent at grid >= roster (T-08)", () => {
  seed(); // fixture = 7 agents; default grid size 8 fits all
  render(<Grid />);
  expect(screen.getAllByTestId(/^bay-/).filter((el) => el.dataset.testid?.startsWith("bay-")).length).toBeGreaterThanOrEqual(7);
  // a spare cell exists → OPEN-BAY (routes to compose), NOT off-deck
  expect(screen.getByTestId("open-bay")).toBeInTheDocument();
  expect(screen.queryByTestId("off-deck")).toBeNull();
});

test("bay card pins DTO-derived tier, signature color and name (T-08, N03)", () => {
  seed();
  render(<Grid />);
  const card = screen.getByTestId("bay-orchestrator");
  expect(card.querySelector(".tier")!.getAttribute("data-tier")).toBe("APEX"); // loadouts[orchestrator].model_tier
  expect(card.querySelector(".nm")!.textContent).toContain("orchestrator");
  expect(card.getAttribute("style")).toMatch(/--nc:\s*#F59E0B/i); // AgentCard.color
});

test("grid-size selector shrinks visible bays and reveals OFF-DECK (T-08)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" })); // 2 bays: 1 card + OFF-DECK
  expect(screen.getByTestId("off-deck")).toBeInTheDocument();
  expect(screen.queryByTestId("open-bay")).toBeNull();
  // OFF-DECK is honest: it counts the hidden units by state, never dropping any
  expect(within(screen.getByTestId("off-deck")).getByText(/\+6/)).toBeInTheDocument();
});

test("attention-first ONLY on overflow: DOWN/HOLDING/unread precede healthy (T-08, N03)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" }));
  // cap = size-1 = 1 shown; researcher-1 is the only DOWN unit → it must be shown, never hidden
  expect(screen.getByTestId("bay-researcher-1")).toBeInTheDocument();
});

test("OFF-DECK opens a scrollable overflow list of EVERY hidden unit (T-08)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" }));
  fireEvent.click(screen.getByTestId("off-deck"));
  const list = screen.getByTestId("overflow-list");
  // all 6 hidden units are listed (never a "show all" that still hides units)
  expect(within(list).getAllByTestId(/^overflow-unit-/)).toHaveLength(6);
});

test("zero agents → empty state prompting Compose (T-08)", () => {
  seed([]);
  const spy = vi.spyOn(useGui.getState(), "setDeckMode");
  render(<Grid />);
  const empty = screen.getByTestId("deck-empty");
  expect(empty).toBeInTheDocument();
  fireEvent.click(within(empty).getByRole("button", { name: /compose/i }));
  expect(spy).toHaveBeenCalledWith("compose");
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/squadgrid.test.tsx`  Expected: FAIL "Cannot find module ./SquadGrid"

- [ ] **Step 3: Implement**

`components/BayCard.tsx` (port deck.html `bayCard`, lines 835–869 + `.bay` CSS 154–204; every value DTO-bound, all text truncates via ported `.nm`/`.task`/`.branch` ellipsis rules — DECK-N05):
```tsx
// One live unit in the Command-mode hangar (spec DECK-F02). Markup/CSS ported
// verbatim from gui/design/deck.html's bayCard(), but EVERY value binds to the
// real AgentCard DTO — persona from the store cache, signature color from
// `card.color`, model tier from arena.loadouts[class].model_tier (data honesty,
// DECK-N03). The action rail is injected as children (Task 8) so this stays a
// pure presenter. Text fields truncate/ellipsize per the ported .nm/.task/.branch
// rules (DECK-N05). `data-testid="bay-<id>"`.
import type { CSSProperties, ReactNode } from "react";
import { useGui } from "../store";
import type { AgentCard } from "../types";

function statepillCls(state: string): string {
  return state === "DEPLOYED" ? "sp-dep" : state === "HOLDING" ? "sp-hold" : "sp-down";
}

export default function BayCard({ card, bay, children }: { card: AgentCard; bay: number; children?: ReactNode }) {
  const persona = useGui((s) => s.personas[card.class]);
  const tier = useGui((s) => s.arena?.loadouts.find((l) => l.class === card.class)?.model_tier ?? "");
  const hold = card.state === "HOLDING";
  const down = card.state === "DOWN";
  const taskTxt = card.task ? card.task.title : down ? "offline" : "idle — awaiting task";

  return (
    <article
      className={"bay" + (hold ? " hold" : "") + (down ? " down" : "")}
      data-testid={`bay-${card.id}`}
      data-id={card.id}
      style={{ "--nc": card.color } as CSSProperties}
      tabIndex={0}
    >
      <div className="ph" aria-hidden="true">{card.emblem}</div>
      <div className="art" style={persona ? { backgroundImage: `url('${persona}')` } : undefined} />
      <div className="scrim" />
      {!down && <div className="thrust" />}
      <div className="rim" />
      <div className="baytag">BAY {String(bay).padStart(2, "0")}</div>
      <div className="emblem">{card.emblem}</div>
      <div className={`stpill ${statepillCls(card.state)}`}><span className="sd" />{card.state}</div>
      {card.unread > 0 && <div className="pip" title={`${card.unread} unread`}>{card.unread}</div>}
      <div className="info">
        {/* name truncates: ported .bay .nm keeps it one line; the id span carries a
            title so a long id stays recoverable on hover (DECK-N05/T-17) */}
        <div className="nm"><span className="nmid" title={card.id}>{card.id}</span><span className="lv">LV {card.level}</span></div>
        {/* tier via data-tier (CSS ::before) — several cards share APEX, avoids getByText collisions (CardGrid pattern) */}
        <div className="role">{card.class} <span className="tier" data-tier={tier} /></div>
        <div className={`task${card.task ? "" : " idle"}`} title={taskTxt}>
          {card.task ? <span className="tg">▸</span> : null}
          <span className="tt">{taskTxt}</span>
        </div>
        <div className="branch" title={card.branch ?? ""}>⑂ {card.branch ?? "—"}</div>
        <div className="xp"><i style={{ width: `${card.xp_pct}%` }} /></div>
      </div>
      {children /* <ActionRail/> in Task 8 */}
    </article>
  );
}
```

`components/SquadGrid.tsx` (port deck.html `renderCommand`/`overflowTile`/`openBay` 816–900 + `.control`/`.gridsel` 123–135):
```tsx
// The Command-mode bay grid (spec DECK-F02/N03). Configurable 2/4/6/8 grid.
// Attention-first ordering applies ONLY on overflow (DOWN → HOLDING → unread →
// healthy), reserving one cell for an OFF-DECK tile that counts EVERY hidden
// unit by state and opens a scrollable list of all of them (never hides a unit,
// DECK-N03). When the roster fits, the spare cell is an OPEN-BAY tile routing to
// Compose. Zero agents → an empty state prompting Compose. Ports gui/design/
// deck.html renderCommand()/overflowTile()/openBay().
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";
import BayCard from "./BayCard";
import type { AgentCard } from "../types";

const COLS: Record<number, number> = { 2: 2, 4: 2, 6: 3, 8: 4 };
const SIZES = [2, 4, 6, 8] as const;

/** Attention-first priority: DOWN(0) → HOLDING(1) → unread(2) → healthy(3). */
function priority(a: AgentCard): number {
  return a.state === "DOWN" ? 0 : a.state === "HOLDING" ? 1 : a.unread > 0 ? 2 : 3;
}

/** Split the roster for the selected grid size: full when it fits, else
 *  attention-first with the last cell reserved for the OFF-DECK tile. */
function layout(roster: AgentCard[], size: number): { shown: AgentCard[]; hidden: AgentCard[] } {
  if (size >= roster.length) return { shown: roster, hidden: [] };
  const sorted = [...roster].sort((x, y) => priority(x) - priority(y)); // stable → bay order within a tier
  const cap = size - 1;
  return { shown: sorted.slice(0, cap), hidden: sorted.slice(cap) };
}

export default function SquadGrid({ renderRail, control, cards, gridSize, onGridSize }: {
  renderRail?: (card: AgentCard) => ReactNode;
  control?: ReactNode;              // Task 9 docks <MissionControlBar/> here
  cards?: AgentCard[];              // defaults to the store roster
  gridSize: number;                 // Deck-owned (shared with Compose) — NO internal size state (R6)
  onGridSize: (n: number) => void;
}) {
  const storeRoster = useGui((s) => s.arena?.roster ?? []);
  const roster = cards ?? storeRoster;
  const setDeckMode = useGui((s) => s.setDeckMode);
  const [overflowOpen, setOverflowOpen] = useState(false);

  // Fetch any uncached class personas (RosterRail pattern); render never blocks.
  const classes = useMemo(() => [...new Set(roster.map((a) => a.class))], [roster]);
  useEffect(() => {
    for (const c of classes) if (!useGui.getState().personas[c]) void personaImage(c);
  }, [classes]);

  if (roster.length === 0) {
    return (
      <div className="deck" data-testid="deck-empty">
        <div className="ec">
          <div className="plus" aria-hidden="true">+</div>
          <div className="et">NO UNITS DEPLOYED</div>
          <button type="button" className="es" onClick={() => setDeckMode("compose")}>
            Compose a squad →
          </button>
        </div>
      </div>
    );
  }

  const { shown, hidden } = layout(roster, gridSize);

  return (
    <>
      <div className="control">
        <div className="ctitle"><span className="em" aria-hidden="true">▦</span><b>HANGAR DECK</b></div>
        <div className="gridsel">
          <span className="gl">BAYS</span>
          <div className="opts" role="group" aria-label="Grid size">
            {SIZES.map((s) => (
              <button key={s} type="button" aria-pressed={gridSize === s} onClick={() => onGridSize(s)}>{s}</button>
            ))}
          </div>
        </div>
        {control /* Task 9 docks the <MissionControlBar/> here (herd-wide orders) */}
      </div>

      <div className="deck">
        <div className="baygrid" style={{ gridTemplateColumns: `repeat(${COLS[gridSize]}, 1fr)` }}>
          {shown.map((c, i) => (
            <BayCard key={c.id} card={c} bay={i + 1}>{renderRail?.(c)}</BayCard>
          ))}
          {hidden.length > 0 ? (
            <button type="button" className="bay overflow" data-testid="off-deck"
              aria-label={`${hidden.length} units off-deck — show all`} onClick={() => setOverflowOpen(true)}>
              <div className="ofc">
                <div className="ofn">+{hidden.length}</div>
                <div className="oft">UNITS OFF-DECK</div>
                <div className="ofs">
                  {[["down", "DOWN"], ["holding", "HOLDING"], ["deployed", "DEPLOYED"]]
                    .map(([lbl, st]) => [lbl, hidden.filter((h) => h.state === st).length] as const)
                    .filter(([, n]) => n > 0)
                    .map(([lbl, n]) => `${n} ${lbl}`)
                    .join(" · ")}
                </div>
                <div className="ofhint">show all →</div>
              </div>
            </button>
          ) : (
            <button type="button" className="bay empty" data-testid="open-bay"
              aria-label="Open bay — compose a new unit" onClick={() => setDeckMode("compose")}>
              <div className="ec"><div className="plus" aria-hidden="true">+</div>
                <div className="et">OPEN BAY</div><div className="es">deploy a unit</div></div>
            </button>
          )}
        </div>
      </div>

      {overflowOpen && (
        <div className="modalscrim on" onClick={() => setOverflowOpen(false)}>
          <div className="overflow-panel" data-testid="overflow-list" role="dialog" aria-label="Off-deck units"
            onClick={(e) => e.stopPropagation()}>
            <h4>OFF-DECK UNITS <button type="button" onClick={() => setOverflowOpen(false)}>esc ✕</button></h4>
            <div className="overflow-scroll">
              {hidden.map((h) => (
                <div key={h.id} className="overflow-unit" data-testid={`overflow-unit-${h.id}`}>
                  <span className="emblem">{h.emblem}</span>
                  <span className="nm">{h.id}</span>
                  <span className={`stpill ${h.state === "DOWN" ? "sp-down" : h.state === "HOLDING" ? "sp-hold" : "sp-dep"}`}>{h.state}</span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </>
  );
}
```

Mount in `Deck.tsx` command body. `Deck.tsx` owns `gridSize` (shared by Command + Compose, R6) and passes it in:
```tsx
import { useState } from "react";
import SquadGrid from "../components/SquadGrid";
// ...inside Deck(): Deck-owned grid size (shared with the Compose branch):
  const [gridSize, setGridSize] = useState(8);
// ...command body:
        <div className="deckbody" data-testid="deck-command">
          <SquadGrid gridSize={gridSize} onGridSize={setGridSize} />
        </div>
```
Add ported CSS for `.overflow-panel`/`.overflow-scroll{max-height:70vh;overflow-y:auto}`/`.overflow-unit` (reuse `.ledger` scroll + `.bay` token idioms). `.ofs`/`.ofn`/`.ofhint` come from deck.html 240–243.

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/squadgrid.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/components/{SquadGrid,BayCard,squadgrid.test}.tsx gui/ui/src/views/Deck.tsx gui/ui/src/theme.css` then `git commit -m "feat(deck): command-mode SquadGrid + BayCard with attention-first overflow (DECK-F02)"`

---

### Task 8: `lib/actions.ts` + `ActionRail` (per-card orders, fire-then-observe) + `OrderLedger`

**Files:**
- Create: `gui/ui/src/lib/actions.ts`
- Create: `gui/ui/src/components/ActionRail.tsx`
- Create: `gui/ui/src/components/OrderLedger.tsx`
- Modify: `gui/ui/src/views/Deck.tsx` (dispatch: `renderRail` on `SquadGrid`, dock `OrderLedger`, fire-then-observe + pending)
- Modify: `gui/ui/src/theme.css` (port `.rail`/`.ab`/`.ab.rally|rearm|requeue|abort|recall`/`.cmdline` 206–227, `.ledgersec`/`.ledger`/`.lentry` 312–322, `.toast` 478–485)
- Test: `gui/ui/src/components/actionrail.test.tsx`

**Interfaces:**
- Consumes: `useGui` (`pushOrder`, `setPending`, `arena`), `herdAction` (api), `AgentCard`.
- Produces: `ActionDef`, `ACTIONS`, `VERB_WORDS`, `commandLabel`, `consequence`, `DEFAULT_NUDGE`, `LONG` (lib/actions.ts); `ActionRail` (per-card, gated) + `OrderLedger`. Tasks 9 consumes `ACTIONS`/`consequence`/`commandLabel`/`LONG`.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/actionrail.test.tsx`:
```tsx
import { render, fireEvent, screen } from "@testing-library/react";
import ActionRail from "./ActionRail";
import { ACTIONS, commandLabel } from "../lib/actions";
import type { AgentCard } from "../types";
import { expect, test, vi } from "vitest";

const base: AgentCard = {
  id: "worker-1", name: "worker-1", class: "worker", emblem: "⚔", color: "#22d3ee",
  group: "OPERATIVES", state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5,
  mission_unit: "missions", level: 9, xp_pct: 85, branch: "drover/worker-1", velocity_per_day: 0,
  contribution_pct: 0, tenure_ms: 0, task: { id: "t-c00001", title: "build persona cards", status: "claimed", lease_pct: 40 }, comms: [],
};
const rail = (card: AgentCard, on = { onOrder: vi.fn(), onReArm: vi.fn() }) => {
  render(<ActionRail card={card} onOrder={on.onOrder} onReArm={on.onReArm} />);
  return on;
};

test("RALLY carries a default nudge message + real command; onOrder gets (nudge,[id,msg]) (T-09, N03)", () => {
  const on = rail(base);
  const rally = screen.getByRole("button", { name: /rally/i });
  expect(rally).not.toBeDisabled();
  expect(rally.getAttribute("data-cmd")).toMatch(/^drover nudge worker-1 ".+"$/); // command surfaced
  fireEvent.click(rally);
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.RALLY, ["worker-1", expect.stringMatching(/.+/)]);
});

test("RALLY disabled on DOWN; ABORT hidden on DOWN (T-09)", () => {
  rail({ ...base, state: "DOWN", task: null });
  expect(screen.getByRole("button", { name: /rally/i })).toBeDisabled();
  expect(screen.queryByRole("button", { name: /abort/i })).toBeNull();
});

test("REQUEUE + ABORT require an active task (T-09)", () => {
  rail({ ...base, task: null });
  expect(screen.queryByRole("button", { name: /requeue/i })).toBeNull();
  expect(screen.queryByRole("button", { name: /abort/i })).toBeNull();
});

test("REQUEUE/ABORT/RECALL pass the right target ids (T-09, F03)", () => {
  const on = rail(base);
  fireEvent.click(screen.getByRole("button", { name: /requeue/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.REQUEUE, ["t-c00001"]);
  fireEvent.click(screen.getByRole("button", { name: /abort/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.ABORT, ["t-c00001"]);
  fireEvent.click(screen.getByRole("button", { name: /recall/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.RECALL, ["worker-1"]);
});

test("RE-ARM opens the loadout editor — never onOrder, never a respawn/confirm (T-09, F03)", () => {
  const on = rail(base);
  fireEvent.click(screen.getByRole("button", { name: /re-?arm/i }));
  expect(on.onReArm).toHaveBeenCalledWith(base);
  expect(on.onOrder).not.toHaveBeenCalled();
});

test("commandLabel renders honest drover strings for each verb", () => {
  expect(commandLabel(ACTIONS.REQUEUE, ["t-1"])).toBe("drover task requeue t-1");
  expect(commandLabel(ACTIONS.RECALL, ["worker-1"])).toBe("drover leave worker-1");
  expect(commandLabel(ACTIONS.REDIRECT, ["ship it now"])).toBe('drover goal set "ship it now"');
  expect(commandLabel(ACTIONS.FRESH_RESTART, [])).toBe("drover up --fresh");
});
```

Plus the ledger + fire-then-observe test in `gui/ui/src/components/deck.test.tsx` (T-15/N04 — extend the file from Task 6):
```tsx
import * as api from "../api";
// ...inside the existing deck.test.tsx describe/tests:
test("issuing a quick order records it in the Order Ledger with its outcome (T-15, N04)", async () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  (api.herdAction as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ok: true, code: 0, stdout: "", stderr: "" });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  // capture the roster reference BEFORE firing — fire-then-observe must not mutate it (T-16)
  const before = useGui.getState().arena!.roster;
  // RALLY the first bay card (orchestrator in fixture)
  const rally = screen.getAllByRole("button", { name: /rally/i })[0];
  fireEvent.click(rally);
  expect(api.herdAction).toHaveBeenCalledWith("nudge", expect.arrayContaining(["orchestrator"]) );
  // ledger reflects the outcome (fire-then-observe: no optimistic domain mutation)
  await screen.findByText(/RALLY/);
  expect(useGui.getState().ledger[0].ok).toBe(true);
  expect(useGui.getState().arena!.roster).toBe(before); // same reference — roster untouched (T-16)
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/actionrail.test.tsx`  Expected: FAIL "Cannot find module ../lib/actions / ./ActionRail"

- [ ] **Step 3: Implement**

`lib/actions.ts` (the single honest label→verb source — VERB_WORDS mirrors the backend `ALLOWED` prefixes for DISPLAY only; enforcement stays server-side):
```ts
// Deck action registry (spec DECK-F03/F04/F05, N03). Each gamified label maps to
// exactly ONE real drover verb key (matching the Rust `ALLOWED` runner keys) plus
// its confirm/text semantics. VERB_WORDS mirrors the backend allow-list's argv
// prefixes so the UI can SURFACE the exact command (data honesty) — the server
// still enforces the allow-list. consequence() builds the data-honest confirm copy.
import type { AgentCard, Arena } from "../types";

export interface ActionDef { key: string; label: string; irreversible: boolean; needsText: boolean; }

export const ACTIONS = {
  RALLY:         { key: "nudge",        label: "RALLY",         irreversible: false, needsText: false },
  RE_ARM:        { key: "rearm",        label: "RE-ARM",        irreversible: false, needsText: false }, // navigation → editor
  REQUEUE:       { key: "task_requeue", label: "REQUEUE",       irreversible: false, needsText: false },
  ABORT:         { key: "task_cancel",  label: "ABORT",         irreversible: true,  needsText: false },
  RECALL:        { key: "leave",        label: "RECALL",        irreversible: true,  needsText: false },
  REDIRECT:      { key: "goal_set",     label: "REDIRECT",      irreversible: false, needsText: true  },
  PROMPT:        { key: "prompt",       label: "PROMPT",        irreversible: false, needsText: true  },
  PLAN:          { key: "plan",         label: "PLAN",          irreversible: false, needsText: true  },
  CREATE:        { key: "create",       label: "CREATE",        irreversible: false, needsText: true  },
  COMPLETE:      { key: "goal_done",    label: "COMPLETE",      irreversible: true,  needsText: true  },
  FRESH_RESTART: { key: "up_fresh",     label: "FRESH RESTART", irreversible: true,  needsText: false },
  RE_ARM_NOW:    { key: "respawn",      label: "RE-ARM NOW",    irreversible: true,  needsText: false },
} satisfies Record<string, ActionDef>;

/** A short, honest default RALLY message (DECK-F03). */
export const DEFAULT_NUDGE = "check in — status?";

/** Long-running verbs supervised with a pending state (DECK-N04). */
export const LONG = new Set(["up", "up_fresh", "respawn"]);

/** verb key → drover subcommand words (mirrors the Rust ALLOWED argv prefixes). */
export const VERB_WORDS: Record<string, string[]> = {
  goal_set: ["goal", "set"], goal_done: ["goal", "done"], plan: ["plan"], create: ["create"],
  prompt: ["prompt"], nudge: ["nudge"], respawn: ["respawn"], task_requeue: ["task", "requeue"],
  task_cancel: ["task", "cancel"], leave: ["leave"], up: ["up"], up_fresh: ["up", "--fresh"],
};

/** The exact `drover …` string to surface + log (free text quoted). */
export function commandLabel(action: ActionDef, args: string[]): string {
  const words = VERB_WORDS[action.key] ?? [action.key];
  const rendered = args.map((a) => (/\s/.test(a) ? `"${a}"` : a));
  return ["drover", ...words, ...rendered].join(" ").trimEnd();
}

/** Data-honest consequence copy for an irreversible order (DECK-N03).
 *  Buckets: live = DEPLOYED+HOLDING, down = DOWN, in-flight = queued+claimed+review.
 *  `deployedTeam` is the squad name THIS deck launched (Task 12); FRESH RESTART
 *  names it when known and otherwise says "the running herd" — it NEVER fabricates
 *  a team name from the workspace path (N03, DECK-N03). */
export function consequence(action: ActionDef, arena: Arena, target?: AgentCard, deployedTeam?: string | null): string {
  const r = arena.roster;
  const live = r.filter((a) => a.state === "DEPLOYED" || a.state === "HOLDING").length;
  const down = r.filter((a) => a.state === "DOWN").length;
  const c = arena.objective.counts;
  const inflight = c.queued + c.claimed + c.review;
  switch (action.key) {
    case "task_cancel":
      return target?.task
        ? `Permanently cancels "${target.task.title}" (${target.task.id}).\nUncommitted work in ${target.branch ?? "its worktree"} is discarded.\nThis cannot be undone.`
        : "Cancels the active task permanently. This cannot be undone.";
    case "leave":
      return `Removes ${target?.id ?? "the unit"} from the herd — its pane is killed and its lease released.\nIts worktree is detached; it cannot rejoin without a redeploy.\nThis cannot be undone.`;
    case "goal_done":
      return `Marks the objective done and stops the herd.\n${inflight} tasks are still in flight (${c.queued} queued · ${c.claimed} claimed · ${c.review} review) — they will be abandoned.\nThis cannot be undone.`;
    case "up_fresh":
      return `Closes ${live} live pane${live === 1 ? "" : "s"}; ${down} down already stopped; respawns all ${r.length} units of ${deployedTeam ?? "the running herd"}.\nEvery in-flight mission is lost — this cannot be undone.`;
    case "respawn":
      return target
        ? `Respawns ${target.id} with the current ${target.class} loadout.\nThe running pane is killed; a fresh one arms with the new build.\nIn-flight work on this pane is lost.`
        : "Respawns the class with the current loadout. In-flight work is lost.";
    default:
      return "This action cannot be undone.";
  }
}
```

`components/ActionRail.tsx` (port deck.html `railButtons` 871–880 + `.rail`/`.ab` CSS 206–227; per-state gating; RE-ARM = navigation):
```tsx
// The per-card action rail (spec DECK-F03/N03). Ported from gui/design/deck.html
// railButtons(): RALLY / RE-ARM / REQUEUE / ABORT / RECALL, gated per agent-state.
// Each control SURFACES its exact drover command (data-cmd + hover cmdline). RE-ARM
// is navigation → onReArm (opens the loadout editor), never a shell-out or confirm.
// Irreversible orders (ABORT/RECALL) route through onOrder → the Deck confirm modal.
import { useState } from "react";
import { ACTIONS, DEFAULT_NUDGE, commandLabel, type ActionDef } from "../lib/actions";
import type { AgentCard } from "../types";

export default function ActionRail({ card, onOrder, onReArm }: {
  card: AgentCard;
  onOrder: (action: ActionDef, args: string[]) => void;
  onReArm: (card: AgentCard) => void;
}) {
  const down = card.state === "DOWN";
  const taskId = card.task?.id ?? null;
  const [line, setLine] = useState<string>("$ drover — hover an action");

  const btn = (action: ActionDef, args: string[], cls: string, glyph: string, opts?: { disabled?: boolean }) => {
    const cmd = commandLabel(action, args);
    return (
      <button
        type="button"
        className={`ab ${cls}`}
        data-cmd={cmd}
        disabled={opts?.disabled}
        onMouseEnter={() => setLine(`$ ${cmd}`)}
        onFocus={() => setLine(`$ ${cmd}`)}
        onClick={(e) => { e.stopPropagation(); onOrder(action, args); }}
      >
        <span className="gi" aria-hidden="true">{glyph}</span>{action.label}
      </button>
    );
  };

  return (
    <div className="rail">
      <div className="rrow">
        {btn(ACTIONS.RALLY, [card.id, DEFAULT_NUDGE], "rally", "⇈", { disabled: down })}
        <button type="button" className="ab rearm"
          onMouseEnter={() => setLine("$ open loadout editor")} onFocus={() => setLine("$ open loadout editor")}
          onClick={(e) => { e.stopPropagation(); onReArm(card); }}>
          <span className="gi" aria-hidden="true">⟳</span>RE-ARM
        </button>
        {taskId && btn(ACTIONS.REQUEUE, [taskId], "requeue", "↺")}
        {taskId && !down && btn(ACTIONS.ABORT, [taskId], "abort", "✕")}
        {btn(ACTIONS.RECALL, [card.id], "recall", "⏻")}
      </div>
      <div className="cmdline">{line}</div>
    </div>
  );
}
```

`components/OrderLedger.tsx` (port deck.html `.ledgersec`/`.ledger`/`.lentry` 312–322 + markup 619–622):
```tsx
// The session Order Ledger (spec DECK-F09): each issued order with its real
// command + fired/failed outcome, newest-first (store.ledger, no domain state).
// Ports gui/design/deck.html's .ledgersec/.ledger/.lentry.
import { useGui } from "../store";

export default function OrderLedger() {
  const ledger = useGui((s) => s.ledger);
  return (
    <div className="ledgersec">
      <h4>ORDER LEDGER <span className="r">{ledger.length} issued</span></h4>
      <div className="ledger" data-testid="order-ledger">
        {ledger.length === 0 ? (
          <div className="empty">No orders issued this session.</div>
        ) : (
          ledger.map((o, i) => (
            <div key={o.ts + "-" + i} className="lentry" style={{ ["--lc" as string]: o.ok ? "var(--ok)" : "var(--danger)" }}>
              <span className="lt">{o.label} · {o.ok ? "fired" : "failed"}</span>
              <span className="lc" title={o.command}>$ {o.command}</span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
```

Wire the dispatcher + ledger in `Deck.tsx` (fire-then-observe, pending for long verbs — DECK-N04/N07). ABORT/RECALL open the Task-9 `ConfirmModal` via a local `confirm` state (defined fully in Task 9; here `onOrder` routes irreversible → `setConfirm`):
```tsx
import { useCallback, useState } from "react";
import { herdAction } from "../api";
import { ACTIONS, LONG, commandLabel, type ActionDef } from "../lib/actions";
import ActionRail from "../components/ActionRail";
import OrderLedger from "../components/OrderLedger";
import type { AgentCard } from "../types";
// ...
  const pushOrder = useGui((s) => s.pushOrder);
  const setPending = useGui((s) => s.setPending);
  const [confirm, setConfirm] = useState<{ action: ActionDef; args: string[]; target?: AgentCard } | null>(null);
  // Single source for the loadout drawer: agentId present ⇒ agent scope, absent ⇒ class scope (Task 14 mounts <LoadoutEditor/>).
  const [editorTarget, setEditorTarget] = useState<{ cls: string; agentId?: string } | null>(null);
  // The squad name THIS deck launched (Task 12 sets it on a successful `up`); the
  // FRESH RESTART consequence names it, else says "the running herd" (R7/N03).
  const [deployedTeam, setDeployedTeam] = useState<string | null>(null);

  // Fire a verb, then rely on the watcher (no optimistic domain mutation, N04).
  const fire = useCallback(async (action: ActionDef, args: string[]) => {
    const command = commandLabel(action, args);
    const long = LONG.has(action.key);
    if (long) setPending(command);
    let ok = false;
    try { ok = (await herdAction(action.key, args)).ok; }
    catch { ok = false; }
    finally { if (long) setPending(null); }
    pushOrder({ ts: Date.now(), label: action.label, command, ok });
    // (N07) a false ok also drives a toast — see Task 9's toast wiring.
  }, [pushOrder, setPending]);

  // Per-card orders: reversible+no-text → fire; irreversible → confirm. Per-card
  // actions never need text — that path is mission-control-only (Task 9's onText).
  const onOrder = useCallback((action: ActionDef, args: string[], target?: AgentCard) => {
    if (action.irreversible) setConfirm({ action, args, target });
    else void fire(action, args);
  }, [fire]);
// ...command body (gridSize/onGridSize are Deck-owned — R6):
        <div className="deckbody" data-testid="deck-command">
          <SquadGrid gridSize={gridSize} onGridSize={setGridSize} renderRail={(c) => (
            <ActionRail card={c}
              onOrder={(a, args) => onOrder(a, args, c)}
              onReArm={(card) => setEditorTarget({ cls: card.class, agentId: card.id })} />
          )} />
          <aside className="dock"><OrderLedger /></aside>
        </div>
```

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/actionrail.test.tsx src/components/deck.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/lib/actions.ts gui/ui/src/components/{ActionRail,OrderLedger,actionrail.test}.tsx gui/ui/src/{views/Deck.tsx,components/deck.test.tsx,theme.css}` then `git commit -m "feat(deck): per-card ActionRail + OrderLedger with fire-then-observe (DECK-F03/F09)"`

---

### Task 9: `MissionControlBar` + `TextEntry` + `ConfirmModal` (herd-wide orders, honest confirm)

**Files:**
- Create: `gui/ui/src/components/MissionControlBar.tsx`
- Create: `gui/ui/src/components/TextEntry.tsx`
- Create: `gui/ui/src/components/ConfirmModal.tsx`
- Modify: `gui/ui/src/views/Deck.tsx` (dock the bar into `.control`; render `TextEntry`/`ConfirmModal`; failure toast — N07)
- Modify: `gui/ui/src/theme.css` (port `.herdbar`/`.hcmd`/`.hcmd.danger`/`.hcmd.toggle` 136–147, modal `.modalscrim`/`.modal`/`.conseq`/`.mfoot`/`.standdown`/`.authorize` 445–476, `.toast` 478–485; TextEntry reuses `.manifest textarea`/`.slot select` focus idioms 271–273/341–343)
- Test: `gui/ui/src/components/missioncontrol.test.tsx`

**Interfaces:**
- Consumes: `useGui` (`arena`, `pushOrder`, `setPending`), `herdAction`, `ACTIONS`/`consequence`/`commandLabel`/`LONG` (lib/actions.ts).
- Produces: `MissionControlBar` (REDIRECT/PROMPT/PLAN/CREATE/COMPLETE/FRESH RESTART; disabled when no herd), `TextEntry` (inline arg input), `ConfirmModal` (data-honest irreversible confirm). Tasks 11/12 reuse `TextEntry`/`ConfirmModal`; Task 13 reuses `ConfirmModal` for RE-ARM NOW.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/missioncontrol.test.tsx`:
```tsx
import { render, fireEvent, screen, within } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import * as api from "../api";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { consequence, ACTIONS } from "../lib/actions";
import { beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  saveTeam: vi.fn(async () => ""),
  saveLoadout: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: [], models: [], mcp: [], subagents: [], caps: {} })),
}));

const live = (a: Arena, isLive: boolean): Arena => ({ ...a, objective: { ...a.objective, live: isLive } });
const openDeck = (isLive = true) => {
  useGui.getState().applyInitial({ workspace: "/ws/p3a-strike", arena: live(arena as unknown as Arena, isLive), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  if (useGui.getState().deckMode !== "command") fireEvent.keyDown(window, { key: "c" });
};

beforeEach(() => { useGui.getState().reset(); vi.clearAllMocks(); });

test("REDIRECT opens a text-entry then fires goal set (T-10, F04)", async () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /redirect/i }));
  const input = screen.getByRole("textbox", { name: /goal|redirect/i });
  fireEvent.change(input, { target: { value: "ship the deck" } });
  fireEvent.click(screen.getByRole("button", { name: /^send$|^issue$|^fire$/i }));
  expect(api.herdAction).toHaveBeenCalledWith("goal_set", ["ship the deck"]);
});

test("PROMPT targets the orchestrator — no agent arg (T-10, N03)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /prompt/i }));
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "re-plan the slice" } });
  fireEvent.click(screen.getByRole("button", { name: /^send$|^issue$|^fire$/i }));
  expect(api.herdAction).toHaveBeenCalledWith("prompt", ["re-plan the slice"]);
});

test("mission-control disabled with a reason when no herd is running (T-10, F04)", () => {
  openDeck(false); // idle → but force command mode above to assert gating
  const redirect = screen.getByRole("button", { name: /redirect/i });
  expect(redirect).toBeDisabled();
  expect(redirect).toHaveAttribute("title", expect.stringMatching(/no .*herd|orchestrator/i));
});

test("COMPLETE opens a confirm modal defaulting the summary to the objective (T-10/T-11)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /complete/i }));
  const modal = screen.getByRole("alertdialog");
  // command line shows goal done "<objective>" (fixture objective text)
  expect(within(modal).getByText(/drover goal done "ship the arena hero-select"/)).toBeInTheDocument();
});

test("reversible verbs fire without a confirm; irreversible open one (T-11, F05)", () => {
  openDeck();
  // FRESH RESTART is irreversible → modal
  fireEvent.click(screen.getByRole("button", { name: /fresh restart/i }));
  expect(screen.getByRole("alertdialog")).toBeInTheDocument();
});

test("FRESH consequence counts sum correctly and names the running herd (T-11, N03)", () => {
  const a = live(arena as unknown as Arena, true);
  // fixture: DEPLOYED(2)+HOLDING(4)=6 live · DOWN=1 · 7 units. No deployedTeam is
  // injected → the consequence says "the running herd"; it NEVER fabricates a team
  // name from the workspace path (R7/N03).
  const text = consequence(ACTIONS.FRESH_RESTART, a);
  expect(text).toMatch(/6 live panes/);
  expect(text).toMatch(/1 down already stopped/);
  expect(text).toMatch(/all 7 units of the running herd/);
});

test("AUTHORIZE fires the verb; STAND DOWN cancels (T-11)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /fresh restart/i }));
  fireEvent.click(screen.getByRole("button", { name: /authorize/i }));
  expect(api.herdAction).toHaveBeenCalledWith("up_fresh", []);
});

test("a card's ABORT opens the confirm modal with the cancel consequence + real command (T-11)", () => {
  openDeck();
  // ABORT is a per-card irreversible order (a DEPLOYED card with an active task).
  fireEvent.click(screen.getAllByRole("button", { name: /abort/i })[0]);
  const modal = screen.getByRole("alertdialog");
  expect(within(modal).getByText(/cannot be undone/i)).toBeInTheDocument();
  expect(within(modal).getByText(/^drover task cancel /)).toBeInTheDocument(); // exact verb + task id
  expect(api.herdAction).not.toHaveBeenCalled();               // nothing fires until AUTHORIZE
});

test("a card's RECALL opens the confirm modal naming the unit + drover leave (T-11)", () => {
  openDeck();
  fireEvent.click(screen.getAllByRole("button", { name: /recall/i })[0]);
  const modal = screen.getByRole("alertdialog");
  expect(within(modal).getByText(/removes .* from the herd/i)).toBeInTheDocument();
  expect(within(modal).getByText(/^drover leave /)).toBeInTheDocument();
  // AUTHORIZE then fires the exact leave command
  fireEvent.click(within(modal).getByRole("button", { name: /authorize/i }));
  expect(api.herdAction).toHaveBeenCalledWith("leave", expect.arrayContaining([expect.any(String)]));
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/missioncontrol.test.tsx`  Expected: FAIL "no redirect button / no alertdialog / ConfirmModal missing"

- [ ] **Step 3: Implement**

`components/TextEntry.tsx` (inline arg input; Enter or Send submits; Esc cancels — reuses `.manifest textarea` focus idiom):
```tsx
// Inline text-entry affordance for text-taking verbs (spec DECK-F04/F05):
// REDIRECT/PROMPT/PLAN/CREATE. Prefilled default supported (unused here; Tasks 11/12
// reuse it). Submits the trimmed value; empty is allowed only when the verb
// permits it (caller decides). Esc cancels. Text truncates via CSS (DECK-N05).
import { useState } from "react";

export default function TextEntry({ label, placeholder, defaultValue = "", onSubmit, onCancel }: {
  label: string; placeholder?: string; defaultValue?: string;
  onSubmit: (text: string) => void; onCancel: () => void;
}) {
  const [text, setText] = useState(defaultValue);
  const submit = () => onSubmit(text.trim());
  return (
    <div className="textentry" role="group" aria-label={label}>
      <input
        className="teinput" type="text" aria-label={label} placeholder={placeholder} autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Enter") submit(); if (e.key === "Escape") onCancel(); }}
      />
      <button type="button" className="hcmd" onClick={submit}>SEND</button>
      <button type="button" className="hcmd" onClick={onCancel}>CANCEL</button>
    </div>
  );
}
```

`components/ConfirmModal.tsx` (port deck.html `.modal` 445–476 + markup 729–747; alertdialog, focus AUTHORIZE, Esc = STAND DOWN):
```tsx
// The irreversible-order confirm modal (spec DECK-F05/N03). Ports gui/design/
// deck.html's .modal consequence-list. Names the exact, data-honest consequence
// (built by consequence()) and shows the real drover command. STAND DOWN /
// AUTHORIZE. role=alertdialog, AUTHORIZE auto-focused, Esc stands down.
import { useEffect, useRef } from "react";
import type { ActionDef } from "../lib/actions";

export default function ConfirmModal({ action, consequence, command, onAuthorize, onClose }: {
  action: ActionDef; consequence: string; command: string;
  onAuthorize: () => void; onClose: () => void;
}) {
  const authRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { authRef.current?.focus(); }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <>
      <div className="modalscrim on" onClick={onClose} />
      <div className="modal on" role="alertdialog" aria-modal="true" aria-labelledby="mTitle">
        <div className="mtop">
          <div className="meyebrow"><span className="warnglyph" aria-hidden="true">⬢</span>IRREVERSIBLE ORDER</div>
          <div className="mtitle" id="mTitle">{action.label}</div>
        </div>
        <div className="mbody">
          <div className="conseq">
            <div className="ch"><span aria-hidden="true">⚠</span>CONSEQUENCE</div>
            <ul>{consequence.split("\n").map((l, i) => <li key={i}>{l}</li>)}</ul>
          </div>
          <div className="cmdline"><span className="p">$</span><span className="cx">{command}</span></div>
        </div>
        <div className="mfoot">
          <button type="button" className="standdown" onClick={onClose}>STAND DOWN</button>
          <button type="button" className="authorize" ref={authRef} onClick={onAuthorize}>AUTHORIZE</button>
        </div>
      </div>
    </>
  );
}
```

`components/MissionControlBar.tsx` (port deck.html `.herdbar`/`.hcmd` 136–147 + markup 593–599; gated on herd liveness):
```tsx
// The herd-wide mission-control bar (spec DECK-F04). Ports gui/design/deck.html's
// .herdbar. Each button surfaces its real drover verb. Text-taking verbs open a
// TextEntry (handled by the Deck via onText); COMPLETE/FRESH are irreversible →
// the Deck confirm modal (onOrder). Disabled with a reason when no herd is running.
import { ACTIONS, commandLabel, type ActionDef } from "../lib/actions";
import { useGui } from "../store";

export default function MissionControlBar({ onText, onOrder }: {
  onText: (action: ActionDef, defaultValue?: string) => void;   // REDIRECT/PROMPT/PLAN/CREATE
  onOrder: (action: ActionDef, args: string[]) => void;         // COMPLETE/FRESH (irreversible)
}) {
  const arena = useGui((s) => s.arena);
  const herdLive = !!arena?.objective.live && (arena?.roster.length ?? 0) > 0;
  const objective = arena?.objective.text ?? "";
  const reason = herdLive ? undefined : "No herd running — deploy or open a live workspace";

  // The command hint shows each verb's REAL drover prefix (via VERB_WORDS inside
  // commandLabel) — REDIRECT→"drover goal set", PROMPT→"drover prompt", etc. — so
  // no button reads a bare "drover" (data honesty, N03).
  const cmd = (action: ActionDef, cls: string, onClick: () => void) => (
    <button type="button" className={`hcmd ${cls}`} disabled={!herdLive} title={reason} onClick={onClick}>
      {action.label}<span className="cc">{commandLabel(action, [])}</span>
    </button>
  );

  return (
    <div className="herdbar">
      {cmd(ACTIONS.REDIRECT, "", () => onText(ACTIONS.REDIRECT))}
      {cmd(ACTIONS.PROMPT, "", () => onText(ACTIONS.PROMPT))}
      {cmd(ACTIONS.PLAN, "toggle", () => onText(ACTIONS.PLAN))}
      {cmd(ACTIONS.CREATE, "", () => onText(ACTIONS.CREATE))}
      {/* COMPLETE's summary is the CURRENT objective, non-editable by design —
          the bar passes [objective] straight to the confirm/goal-done command. */}
      {cmd(ACTIONS.COMPLETE, "danger", () => onOrder(ACTIONS.COMPLETE, [objective]))}
      {cmd(ACTIONS.FRESH_RESTART, "danger", () => onOrder(ACTIONS.FRESH_RESTART, []))}
    </div>
  );
}
```

Complete the `Deck.tsx` dispatcher (text entry + confirm + toast; COMPLETE defaults summary to objective via the args the bar passes). Add to Task 8's `Deck.tsx`:
```tsx
import MissionControlBar from "../components/MissionControlBar";
import TextEntry from "../components/TextEntry";
import ConfirmModal from "../components/ConfirmModal";
import { consequence } from "../lib/actions";
// ...
  const arena = useGui((s) => s.arena);
  const [text, setText] = useState<{ action: ActionDef; def: string } | null>(null);

  const onText = useCallback((action: ActionDef, def = "") => setText({ action, def }), []);
  // ...(onOrder from Task 8 already routes irreversible → setConfirm, non-text reversible → fire)
// ...pass the bar into SquadGrid's existing `control` prop (Task 7's .control slot):
  //   <SquadGrid gridSize={gridSize} onGridSize={setGridSize}
  //     control={<MissionControlBar onText={onText} onOrder={(a, args) => onOrder(a, args)} />}
  //     renderRail={/* Task 8 */} />
// ...after the dock, render the transient surfaces:
  {text && (
    <TextEntry
      label={text.action.label}
      placeholder={`${text.action.label.toLowerCase()}…`}
      defaultValue={text.def}
      onSubmit={(v) => { setText(null); void fire(text.action, [v]); }}
      onCancel={() => setText(null)}
    />
  )}
  {confirm && arena && (
    <ConfirmModal
      action={confirm.action}
      consequence={consequence(confirm.action, arena, confirm.target, deployedTeam)}
      command={commandLabel(confirm.action, confirm.args)}
      onAuthorize={() => { const c = confirm; setConfirm(null); void fire(c.action, c.args); }}
      onClose={() => setConfirm(null)}
    />
  )}
```
Pass `<MissionControlBar onText={onText} onOrder={onOrder} />` into `SquadGrid` via its EXISTING `control?: ReactNode` prop (Task 7 already declares it and renders it after `.gridsel`), keeping SquadGrid presentational. Failure toast (N07): extend `fire()` to also surface a toast when `!ok` (reuse the ported `.toast` markup); the ledger `failed` entry already records it.

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/missioncontrol.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/components/{MissionControlBar,TextEntry,ConfirmModal,missioncontrol.test}.tsx gui/ui/src/{views/Deck.tsx,theme.css}` then `git commit -m "feat(deck): mission-control bar + text entry + honest confirm modal (DECK-F04/F05)"`
### Task 10: ComposeSlot + role picker + custom-role fallback

Squad-Builder bay for COMPOSE mode: an empty **ADD UNIT** ghost with a role-picker
popover, or a filled slot carrying role (signature color + emblem, with the
custom-role fallback), a per-pane runtime override `<select>`, and the inherited
per-class loadout summary gated by `cli_caps`. Ports `gui/design/deck.html`
`.slot` / `.slot.filled` / `.slot.ghost` / `.rolemenu` (CSS lines **245–297**;
markup `composeGhost`/`composeFilled`/`rtSelect` lines **907–949**).

**Files:**
- Create: `gui/ui/src/lib/roles.ts`
- Create: `gui/ui/src/components/ComposeSlot.tsx`
- Create (test): `gui/ui/src/components/composeslot.test.tsx`
- Modify: `gui/ui/src/types.ts` (add `SlotDraft`)
- Modify: `gui/ui/src/theme.css` (port deck.html compose-slot CSS)

**Interfaces:**
- Consumes: `LoadoutDto` (types.ts), `OptionSources.caps` entry `{ model, mcp, subagents }` (Task 5/6), `loadoutOptions().roles`/`.runtimes`/`.caps` (Task 6 `OptionSources`).
- Produces: `lib/roles.ts` → `BUILTIN_ROLES`, `isBuiltinRole(role)`, `roleColor(role)`, `roleEmblem(role)`; `ComposeSlot` (default export) + `ComposeSlotProps`; `types.ts` → `interface SlotDraft { role:string; runtime:string|null }`.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/composeslot.test.tsx`

```tsx
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import ComposeSlot from "./ComposeSlot";
import { roleColor, roleEmblem, isBuiltinRole } from "../lib/roles";
import type { LoadoutDto } from "../types";

const claudeCaps = { model: true, mcp: true, subagents: true };
const codexCaps = { model: false, mcp: false, subagents: false };
const coder: LoadoutDto = {
  class: "coder", emblem: "λ", runtime: "claude", model: "opus", model_tier: "APEX",
  tier_pips: 3, tier_sub: "opus", doctrine: "TDD", perks: ["p"],
  gear: ["context7", "socraticode"], subagents: [], missions: 4, level: 8, xp_pct: 70,
};
const roles = ["orchestrator", "worker", "coder", "reviewer", "researcher", "security"]; // security = custom
const rts = ["claude", "codex", "gemini"];
const noop = () => {};

describe("lib/roles custom-role fallback", () => {
  it("builtins get designed emblem/color; customs are stable, distinct, never blank", () => {
    expect(isBuiltinRole("coder")).toBe(true);
    expect(isBuiltinRole("security")).toBe(false);
    expect(roleEmblem("coder")).toBe("λ");
    expect(roleEmblem("security")).toBe("◆");                 // generic emblem
    expect(roleColor("security")).toMatch(/^hsl\(/);          // hash-derived, non-blank
    expect(roleColor("security")).toBe(roleColor("security")); // deterministic
    expect(roleColor("security")).not.toBe(roleColor("payments"));
  });
});

describe("ComposeSlot", () => {
  it("empty slot shows ADD UNIT + a role picker listing every role incl. custom", () => {
    const onPick = vi.fn();
    render(<ComposeSlot bay={3} slot={null} roles={roles} runtimes={rts} caps={claudeCaps}
      onPick={onPick} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText("ADD UNIT")).toBeInTheDocument();
    expect(screen.getByText("BAY 03")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /add unit/i }));
    const menu = screen.getByRole("menu", { name: /select role/i });
    for (const r of roles) expect(within(menu).getByText(r)).toBeInTheDocument();
    expect(within(menu).getByText("◆")).toBeInTheDocument();  // custom role's emblem in the picker
    fireEvent.click(within(menu).getByText("coder"));
    expect(onPick).toHaveBeenCalledWith("coder");
  });

  it("custom-role filled slot never renders blank (emblem + 'custom role' + tier)", () => {
    render(<ComposeSlot bay={1} slot={{ role: "security", runtime: null }} roles={roles}
      runtimes={rts} caps={claudeCaps} onPick={noop} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText("security")).toBeInTheDocument();
    expect(screen.getByText("◆")).toBeInTheDocument();
    expect(screen.getByText(/custom role/i)).toBeInTheDocument();
  });

  it("filled builtin slot: runtime override select + claude-caps loadout summary", () => {
    const onRuntime = vi.fn();
    render(<ComposeSlot bay={2} slot={{ role: "coder", runtime: null }} roles={roles}
      runtimes={rts} loadout={coder} caps={claudeCaps}
      onPick={noop} onClear={noop} onRuntime={onRuntime} onEditLoadout={noop} />);
    expect(screen.getByText("coder")).toBeInTheDocument();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText(/2 gear/)).toBeInTheDocument();     // claude → gear counted
    expect(screen.getByText(/0 summons/)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/runtime override for bay 02/i), { target: { value: "codex" } });
    expect(onRuntime).toHaveBeenCalledWith("codex");            // non-claude → explicit override
  });

  it("non-claude override greys gear + summons with an honest cli_caps reason (DECK-N09)", () => {
    render(<ComposeSlot bay={4} slot={{ role: "coder", runtime: "codex" }} roles={roles}
      runtimes={rts} loadout={coder} caps={codexCaps}
      onPick={noop} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText(/gear off \(codex\)/)).toBeInTheDocument();
    expect(screen.getByText(/no summons/)).toBeInTheDocument();
  });

  it("clear + edit-loadout wire to their callbacks", () => {
    const onClear = vi.fn(), onEdit = vi.fn();
    render(<ComposeSlot bay={1} slot={{ role: "reviewer", runtime: null }} roles={roles}
      runtimes={["claude"]} loadout={{ ...coder, class: "reviewer" }} caps={claudeCaps}
      onPick={noop} onClear={onClear} onRuntime={noop} onEditLoadout={onEdit} />);
    fireEvent.click(screen.getByRole("button", { name: /clear bay 01/i }));
    expect(onClear).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /edit loadout/i }));
    expect(onEdit).toHaveBeenCalledWith("reviewer");
  });
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/composeslot.test.tsx`  Expected: FAIL "Cannot find module './ComposeSlot' / '../lib/roles'"

- [ ] **Step 3: Implement** — first `gui/ui/src/lib/roles.ts`:

```ts
// Client-side role → signature-color + emblem, with a deterministic fallback for
// CUSTOM roles (any role outside the 5 builtin) so a role is NEVER blank in the
// compose slot, role picker, or command card (DECK-F06). Builtin values mirror
// the shipped role palette (theme.css / deck.html); customs derive a stable hue
// from a hash of the role string.

export const BUILTIN_ROLES = ["orchestrator", "worker", "coder", "reviewer", "researcher"] as const;

const BUILTIN_COLOR: Record<string, string> = {
  orchestrator: "#f59e0b", worker: "#22d3ee", coder: "#60a5fa",
  reviewer: "#e879f9", researcher: "#7dd3fc",
};
const BUILTIN_EMBLEM: Record<string, string> = {
  orchestrator: "♛", worker: "⚔", coder: "λ", reviewer: "◉", researcher: "✦",
};

/** True for a role with a designed color + emblem (the 5 builtin). */
export function isBuiltinRole(role: string): boolean {
  return role in BUILTIN_COLOR;
}

/** djb2 → stable non-negative int (deterministic across runs/platforms). */
function hash(s: string): number {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return Math.abs(h);
}

/** Signature color: designed hex for builtins, a stable hash-derived HSL for
 *  any custom role — never blank, never colliding across different names. */
export function roleColor(role: string): string {
  return BUILTIN_COLOR[role] ?? `hsl(${hash(role) % 360} 70% 62%)`;
}

/** Emblem: designed glyph for builtins, generic "◆" for any custom role. */
export function roleEmblem(role: string): string {
  return BUILTIN_EMBLEM[role] ?? "◆";
}
```

then add to `gui/ui/src/types.ts`:

```ts
/** A single COMPOSE-mode draft bay. `runtime: null` = inherit the team default
 *  (claude); a non-null string is a per-pane runtime override (TeamAgent.runtime). */
export interface SlotDraft {
  role: string;
  runtime: string | null;
}
```

then `gui/ui/src/components/ComposeSlot.tsx`:

```tsx
import { useState, type CSSProperties } from "react";
import type { LoadoutDto, SlotDraft } from "../types";
import { roleColor, roleEmblem, isBuiltinRole } from "../lib/roles";

export interface ComposeSlotProps {
  bay: number;                    // 1-based bay number for the "BAY 0N" tag
  slot: SlotDraft | null;         // null = open ghost slot
  roles: string[];                // loadoutOptions().roles (builtin + custom)
  runtimes: string[];             // loadoutOptions().runtimes (installed_runtimes)
  loadout?: LoadoutDto;           // inherited class loadout (undefined for custom / no file)
  caps: { model: boolean; mcp: boolean; subagents: boolean }; // options.caps entry for the slot's effective runtime (all-false when absent)
  onPick: (role: string) => void;
  onClear: () => void;
  onRuntime: (runtime: string | null) => void; // null = inherit team default (claude)
  onEditLoadout: (role: string) => void;
}

const bayTag = (n: number) => `BAY ${String(n).padStart(2, "0")}`;

export default function ComposeSlot(props: ComposeSlotProps) {
  const { bay, slot, roles, runtimes, loadout, caps } = props;
  const [picking, setPicking] = useState(false);

  // ---- empty ghost + role-picker popover (deck.html composeGhost 907–919) ----
  if (!slot) {
    return (
      <div className={"slot ghost" + (picking ? " picking" : "")} data-slot={bay - 1}>
        <span className="sbay">{bayTag(bay)}</span>
        <button type="button" className="gc" aria-expanded={picking}
          aria-label={`Add unit to ${bayTag(bay)}`} onClick={() => setPicking((p) => !p)}>
          <div className="plus">+</div>
          <div className="gt">ADD UNIT</div>
        </button>
        <div className="rolemenu" role="menu" aria-label="Select role">
          <div className="rmh">SELECT ROLE</div>
          {roles.map((r) => (
            <button key={r} type="button" role="menuitem" data-role={r}
              style={{ "--rc": roleColor(r) } as CSSProperties}
              onClick={() => { props.onPick(r); setPicking(false); }}>
              <span className="re">{roleEmblem(r)}</span>
              <span className="rn" title={r}>{r}</span>
              <span className="rd">{isBuiltinRole(r) ? "builtin" : "custom"}</span>
            </button>
          ))}
        </div>
      </div>
    );
  }

  // ---- filled slot (deck.html composeFilled 926–948) ----
  const rt = slot.runtime;                         // null = inherit (claude default)
  const effectiveRt = rt ?? "claude";
  const override = rt !== null && rt !== "claude";
  const gearN = loadout?.gear.length ?? 0;
  const sumN = loadout?.subagents.length ?? 0;
  const gearTxt = caps.mcp ? `${gearN} gear` : `gear off (${effectiveRt})`;
  const sumTxt = caps.subagents ? `${sumN} summon${sumN === 1 ? "" : "s"}` : "no summons";
  const tier = loadout?.model_tier ?? "—";
  const rtOptions = runtimes.includes("claude") ? runtimes : ["claude", ...runtimes];

  return (
    <div className="slot filled" data-slot={bay - 1}
      style={{ "--nc": roleColor(slot.role) } as CSSProperties}>
      <span className="lockring2" />
      <div className="sbay">{bayTag(bay)} · <span style={{ color: "var(--ok)" }}>LOCKED</span></div>
      <button className="srm" type="button" title="clear bay"
        aria-label={`clear ${bayTag(bay)}`} onClick={props.onClear}>✕</button>
      <div className="srole">
        <span className="em" style={{ background: roleColor(slot.role) } as CSSProperties}>
          {roleEmblem(slot.role)}
        </span>
        <div>
          <div className="rn" title={slot.role}>{slot.role}</div>
          <div className="rc">{isBuiltinRole(slot.role) ? "builtin role" : "custom role"} · {tier}</div>
        </div>
      </div>
      <div className="sfield">
        <label className="fl" htmlFor={`rt-bay${bay}`}>Runtime override</label>
        <select className="rtsel" id={`rt-bay${bay}`} value={rt ?? "claude"}
          aria-label={`Runtime override for ${bayTag(bay)}`}
          onChange={(e) => props.onRuntime(e.target.value === "claude" ? null : e.target.value)}>
          {rtOptions.map((r) => (
            <option key={r} value={r}>{r === "claude" ? "claude (default)" : r}</option>
          ))}
        </select>
      </div>
      <div className="lsum">
        <span className={`tier tier-${tier}`}>{tier}</span>
        <span className="lc" title={loadout?.model ?? "—"}>◆ {loadout?.model ?? "—"}</span>
        <span className={"lc" + (override && !caps.mcp ? " warn" : "")}>⚙ {gearTxt}</span>
        <span className={"lc" + (override && !caps.subagents ? " warn" : "")}>✦ {sumTxt}</span>
      </div>
      <button className="editld" type="button" data-edit={slot.role}
        onClick={() => props.onEditLoadout(slot.role)}>EDIT LOADOUT ▸ RE-ARM</button>
    </div>
  );
}
```

then **port CSS** into `gui/ui/src/theme.css`: append deck.html lines **245–297** verbatim (`.slot`, `.slot.filled`, `.slot.filled.locking`+`slotlock`/`ring2` keyframes, `.slot.ghost`, `.slot .srole`/`.sfield`/`select`/`.lsum`/`.srm`/`.editld`/`.tier`, `.tier-APEX/ELITE/SCOUT`, `.rolemenu`+`menuIn`). The `.rn`/`.lc` classes already carry `overflow:hidden;text-overflow:ellipsis` where present; keep the `title=` attributes above so truncated role/model text stays discoverable (DECK-N05). Reuse existing theme.css tokens (`--nc`, `--amber`, `--ok`, `--warn`, `--faint`) — do not redefine them.

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/composeslot.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/lib/roles.ts gui/ui/src/components/ComposeSlot.tsx gui/ui/src/components/composeslot.test.tsx gui/ui/src/types.ts gui/ui/src/theme.css && git commit -m "feat(deck): compose slot + role picker with deterministic custom-role fallback (DECK-F06/N09)"`

---

### Task 11: Launch manifest — squad name, objective, PLAN/CREATE toggle, summary

Add the COMPOSE surface to `Deck.tsx`: a grid of `ComposeSlot`s over the same
`gridSize` the command grid uses, plus the right-dock **LAUNCH MANIFEST** — a
squad **NAME** input (proposed non-colliding default + **OVERWRITE** warning when
the name matches an existing team), an **OBJECTIVE** input, a **PLAN/CREATE**
toggle, and a summary (units queued · open bays · runtime overrides · target
team). Ports `gui/design/deck.html` `.manifest`/`.mfield`/`.planmode`/`.squadsum`
(CSS **337–369**; markup **630–653**, `updateManifest` **950–955**).

**Files:**
- Modify: `gui/ui/src/views/Deck.tsx` (add the `ComposeBranch` compose state + branch; `Deck.tsx` is created in Task 6, its command state/`gridSize`/`editorTarget`/`deployedTeam` in Tasks 7/8)
- Create (test): `gui/ui/src/components/deck.test.tsx`
- Modify: `gui/ui/src/theme.css` (port deck.html manifest CSS)

**Interfaces:**
- Consumes: `ComposeSlot` + `SlotDraft` (Task 10); `useGui` state `deckMode`/`arena` + action `setDeckMode` (Task 6 store); `loadoutOptions()` + `OptionSources` incl. `caps` (Task 5/6); `listTeams()` (Task 5/6); `roleColor` (Task 10).
- Produces: exported helpers `proposeName(existing:string[]):string` and `specsFromSlots(slots:(SlotDraft|null)[]):AgentSpecJs[]` from `Deck.tsx` (Task 12 + T-13 reuse); the compose JSX consumed by Task 12's DEPLOY handler.

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/deck.test.tsx`

```tsx
import { beforeEach, describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, within, waitFor } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Deck from "../views/Deck";
import { proposeName, specsFromSlots } from "../views/Deck";

const arena = arenaFixture as unknown as Arena;

vi.mock("../api", () => ({
  personaImage: vi.fn(async () => null),
  loadoutOptions: vi.fn(async () => ({
    roles: ["orchestrator", "worker", "coder", "reviewer", "researcher"],
    runtimes: ["claude", "codex", "gemini"], models: ["opus", "sonnet", "haiku"],
    mcp: ["exa"], subagents: ["code-reviewer"],
    caps: {
      claude: { model: true, mcp: true, subagents: true },
      codex: { model: true, mcp: false, subagents: false },
      gemini: { model: true, mcp: false, subagents: false },
    },
  })),
  listTeams: vi.fn(async () => ["dev", "duo"]),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/squad.yaml"),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));

async function mountCompose() {
  useGui.getState().reset();
  // idle herd (empty roster) → compose is the default surface
  useGui.getState().applyInitial({ workspace: "/ws", arena: { ...arena, roster: [] }, feed: [], selected: null });
  useGui.getState().setView("deck");
  useGui.getState().setDeckMode("compose");
  render(<Deck />);
  await screen.findByLabelText(/objective/i); // options loaded
}

describe("Deck helpers", () => {
  it("proposeName returns the first non-colliding squad-N", () => {
    expect(proposeName([])).toBe("squad");
    expect(proposeName(["squad"])).toBe("squad-2");
    expect(proposeName(["squad", "squad-2"])).toBe("squad-3");
  });
  it("specsFromSlots numbers duplicate roles and keeps singletons bare (teams.rs convention)", () => {
    const specs = specsFromSlots([
      { role: "orchestrator", runtime: null }, { role: "worker", runtime: "codex" },
      { role: "worker", runtime: null }, null,
    ]);
    expect(specs).toEqual([
      { id: "orchestrator", role: "orchestrator", runtime: null },
      { id: "worker-1", role: "worker", runtime: "codex" },
      { id: "worker-2", role: "worker", runtime: null },
    ]);
  });
});

describe("Deck compose — launch manifest (DECK-F07 partial, T-13 partial)", () => {
  beforeEach(() => useGui.getState().reset());

  it("proposes a non-colliding default name and warns on overwrite", async () => {
    await mountCompose();
    const name = screen.getByLabelText(/squad name/i) as HTMLInputElement;
    expect(name.value).toBe("squad");                       // "dev"/"duo" free → default "squad"
    expect(screen.queryByTestId("mf-overwrite")).toBeNull();
    expect(screen.getByTestId("mf-team")).toHaveTextContent("squad");
    fireEvent.change(name, { target: { value: "dev" } });   // existing team
    expect(screen.getByTestId("mf-overwrite")).toBeInTheDocument();
    expect(screen.getByTestId("mf-team")).toHaveTextContent("dev");
    fireEvent.change(name, { target: { value: "squad" } }); // free again
    expect(screen.queryByTestId("mf-overwrite")).toBeNull();
  });

  it("summary counts units/open/overrides live as bays fill", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" })); // deterministic 4 bays (shared gridsel)
    const ghosts = () => screen.getAllByText("ADD UNIT");
    expect(screen.getByTestId("mf-units")).toHaveTextContent("0");
    // fill bay 1 → coder, bay 2 → worker(codex override)
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("coder"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    const rt = await screen.findByLabelText(/runtime override for bay 02/i);
    fireEvent.change(rt, { target: { value: "codex" } });
    expect(screen.getByTestId("mf-units")).toHaveTextContent("2");
    expect(screen.getByTestId("mf-open")).toHaveTextContent(String(ghosts().length)); // open == remaining ghosts
    await waitFor(() => expect(screen.getByTestId("mf-over")).toHaveTextContent("1")); // one non-claude override
  });

  it("PLAN/CREATE toggle flips and defaults to CREATE", async () => {
    await mountCompose();
    const plan = screen.getByRole("button", { name: "PLAN" });
    const create = screen.getByRole("button", { name: "CREATE" });
    expect(create).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(plan);
    expect(plan).toHaveAttribute("aria-pressed", "true");
    expect(create).toHaveAttribute("aria-pressed", "false");
  });
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: FAIL "proposeName/specsFromSlots is not exported / no launch manifest fields"

- [ ] **Step 3: Implement** — add to `gui/ui/src/views/Deck.tsx` (module-level helpers + the compose state/branch; integrate into the existing `deckMode === "compose"` render from the Task 6 skeleton):

```tsx
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useGui } from "../store";
import ComposeSlot from "../components/ComposeSlot";
import { loadoutOptions, listTeams } from "../api";
import type { SlotDraft, OptionSources, AgentSpecJs, LoadoutDto } from "../types";

/** First "squad" / "squad-N" not already taken (avoids an accidental overwrite). */
export function proposeName(existing: string[]): string {
  if (!existing.includes("squad")) return "squad";
  for (let i = 2; i < 1000; i++) if (!existing.includes(`squad-${i}`)) return `squad-${i}`;
  return `squad-${Date.now()}`;
}

/** Compose draft → AgentSpecJs list. Singleton roles stay bare ("orchestrator"),
 *  duplicates are numbered ("worker-1","worker-2") — matches teams.rs ids. */
export function specsFromSlots(slots: (SlotDraft | null)[]): AgentSpecJs[] {
  const filled = slots.filter((s): s is SlotDraft => s !== null);
  const total: Record<string, number> = {};
  for (const s of filled) total[s.role] = (total[s.role] ?? 0) + 1;
  const seen: Record<string, number> = {};
  return filled.map((s) => {
    let id = s.role;
    if (total[s.role] > 1) { seen[s.role] = (seen[s.role] ?? 0) + 1; id = `${s.role}-${seen[s.role]}`; }
    return { id, role: s.role, runtime: s.runtime };
  });
}

// --- inside the Deck() component (compose branch) ---
// gridSize + onGridSize are the SAME Deck-owned state the command grid uses (R6),
// passed down so the compose .gridsel shares it. onEditLoadout opens the Deck's
// loadout drawer in CLASS scope (Deck wires it to setEditorTarget({ cls })). The
// compose draft + manifest fields are local to this branch.
function ComposeBranch({ gridSize, onGridSize, onEditLoadout, onDeployed }: {
  gridSize: number;
  onGridSize: (n: number) => void;
  onEditLoadout: (cls: string) => void;
  onDeployed: (team: string) => void; // records the launched squad name in Deck's deployedTeam (R7)
}) {
  const arena = useGui((s) => s.arena);
  const [slots, setSlots] = useState<(SlotDraft | null)[]>(() => Array(8).fill(null));
  const [opts, setOpts] = useState<OptionSources | null>(null);
  const [teams, setTeams] = useState<string[]>([]);
  const [squadName, setSquadName] = useState("");
  const [objective, setObjective] = useState("");
  const [planMode, setPlanMode] = useState<"plan" | "create">("create");

  // Caps come from the ONE OptionSources.caps map (no separate cli_caps call, N09).
  const NO_CAPS = { model: false, mcp: false, subagents: false };

  useEffect(() => {
    let live = true;
    void (async () => {
      const [o, t] = await Promise.all([loadoutOptions(), listTeams()]);
      if (!live) return;
      setOpts(o); setTeams(t);
      setSquadName((n) => n || proposeName(t));
    })();
    return () => { live = false; };
  }, []);

  const visible = slots.slice(0, gridSize);
  const filled = visible.filter((s): s is SlotDraft => s !== null);
  const units = filled.length;
  const openBays = gridSize - units;
  const overrides = filled.filter((s) => s.runtime !== null && s.runtime !== "claude").length;
  const nameExists = teams.includes(squadName.trim());
  const loadoutFor = (role: string): LoadoutDto | undefined =>
    arena?.loadouts.find((l) => l.class === role);

  const pick = (i: number, role: string) =>
    setSlots((s) => s.map((x, k) => (k === i ? { role, runtime: null } : x)));
  const clear = (i: number) => setSlots((s) => s.map((x, k) => (k === i ? null : x)));
  const setRt = (i: number, rt: string | null) =>
    setSlots((s) => s.map((x, k) => (k === i && x ? { ...x, runtime: rt } : x)));

  const SIZES = [2, 4, 6, 8] as const;

  return (
    <div className="body">
      <div className="hangar">
        {/* The compose .control reuses the Deck-owned gridSize/onGridSize (R6) —
            the SAME 2/4/6/8 .gridsel the command grid uses. */}
        <div className="control">
          <div className="ctitle"><span className="em" aria-hidden="true">＋</span><b>SQUAD BUILDER</b></div>
          <div className="gridsel">
            <span className="gl">BAYS</span>
            <div className="opts" role="group" aria-label="Grid size">
              {SIZES.map((s) => (
                <button key={s} type="button" aria-pressed={gridSize === s} onClick={() => onGridSize(s)}>{s}</button>
              ))}
            </div>
          </div>
        </div>
        <div className="deck"><div className="baygrid"
          style={{ gridTemplateColumns: `repeat(${({ 2: 2, 4: 2, 6: 3, 8: 4 } as Record<number, number>)[gridSize] ?? 4},1fr)` }}>
          {visible.map((s, i) => (
            <ComposeSlot key={i} bay={i + 1} slot={s}
              roles={opts?.roles ?? []} runtimes={opts?.runtimes ?? []}
              loadout={s ? loadoutFor(s.role) : undefined}
              caps={opts?.caps[s?.runtime ?? "claude"] ?? NO_CAPS}
              onPick={(r) => pick(i, r)} onClear={() => clear(i)}
              onRuntime={(rt) => setRt(i, rt)}
              onEditLoadout={(role) => onEditLoadout(role)} />
          ))}
        </div></div>
      </div>

      <aside className="dock">
        <div className="manifest" style={{ display: "flex" } as CSSProperties}>
          <div className="dockhead"><span className="h">LAUNCH MANIFEST</span>
            <span className="line" /><span className="idx">{units} QUEUED</span></div>
          <div className="mfield">
            <label className="fl" htmlFor="mfName">Squad name</label>
            <input id="mfName" aria-label="Squad name" className="rtsel" value={squadName}
              onChange={(e) => setSquadName(e.target.value)} style={{ width: "100%" } as CSSProperties} />
            {nameExists && (
              <div data-testid="mf-overwrite" className="applybanner" role="alert">
                <span className="b">⚠ OVERWRITE</span> — a team named
                “{squadName.trim()}” exists; DEPLOY will replace its file.
              </div>
            )}
          </div>
          <div className="mfield">
            <label className="fl" htmlFor="mfObj">Objective</label>
            <textarea id="mfObj" aria-label="Objective" value={objective}
              onChange={(e) => setObjective(e.target.value)} />
          </div>
          <div className="mfield">
            <label className="fl">Launch mode</label>
            <div className="planmode" role="group" aria-label="Launch mode">
              <button type="button" className="plan" aria-pressed={planMode === "plan"}
                onClick={() => setPlanMode("plan")}>PLAN</button>
              <button type="button" className="create" aria-pressed={planMode === "create"}
                onClick={() => setPlanMode("create")}>CREATE</button>
            </div>
          </div>
          <div className="mfield">
            <label className="fl">Squad</label>
            <div className="squadsum">
              <div className="row"><span className="k">Units queued</span>
                <span className="v" data-testid="mf-units">{units}</span></div>
              <div className="row"><span className="k">Open bays</span>
                <span className="v" data-testid="mf-open">{openBays}</span></div>
              <div className="row"><span className="k">Runtime overrides</span>
                <span className="v" data-testid="mf-over">{overrides}</span></div>
              <div className="row"><span className="k">Target team</span>
                <span className="v" data-testid="mf-team" title={squadName.trim()}>{squadName.trim() || "—"}</span></div>
            </div>
          </div>
          {/* DEPLOY button + handler wired in Task 12 */}
        </div>
      </aside>
    </div>
  );
}
```

Wire `<ComposeBranch gridSize={gridSize} onGridSize={setGridSize} onEditLoadout={(cls) => setEditorTarget({ cls })} onDeployed={setDeployedTeam} />`
into `Deck.tsx`'s existing `deckMode === "compose"` branch (Task 6 skeleton) — `gridSize`/`setGridSize`,
`setEditorTarget`, and `setDeployedTeam` are the Deck-owned state from Task 7/8 (R5/R6/R7). Then **port CSS** into `theme.css`:
append deck.html lines **337–369** (`.manifest`, `.mfield`, `textarea`,
`.planmode`+pressed states, `.squadsum`, `.deploybtn`, `.readback`). The squad-name
`<input>` reuses the `.rtsel` skin; keep `title=`/ellipsis on `mf-team` for DECK-N05.

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/views/Deck.tsx gui/ui/src/components/deck.test.tsx gui/ui/src/theme.css && git commit -m "feat(deck): compose launch manifest — name/overwrite/objective/mode/summary (DECK-F07)"`

---

### Task 12: DEPLOY orchestration (save_team → up → plan/create)

Wire the **DEPLOY SQUAD** button: (1) if the name exists, confirm the overwrite;
(2) `saveTeam(name, specs)` (in-proc writer); (3) `herdAction("up",["--team",name])`;
(4) `herdAction(planMode==="plan"?"plan":"create",[objective])`. Each step
`pushOrder`s to the Order Ledger; the first failure stops the chain and names the
failed step (DECK-N07). `setPending` during the long `up`; the flip to Command
mode is **watcher-driven** — a `useEffect` on the roster length, NOT the child's
exit (DECK-N04). Ports the DEPLOY button + launch sequence from
`gui/design/deck.html` (`.deploybtn` **354–366**, handler **1107–1121**).

**Files:**
- Modify: `gui/ui/src/views/Deck.tsx` (add the deploy handler + button + flip effect)
- Modify: `gui/ui/src/components/deck.test.tsx` (add DEPLOY describe block)

**Interfaces:**
- Consumes: `saveTeam`/`herdAction` (Task 6 api), `specsFromSlots` (Task 11), store actions `pushOrder`/`setPending`/`setDeckMode` + type `Order`/`ActionOutcome` (Task 6), Deck-owned `deployedTeam` setter (Task 8, R7), `arena.roster` (store).
- Produces: the completed DEPLOY flow (DECK-F07); Order Ledger entries per step (DECK-F09 multi-step); watcher-driven Command-mode transition (T-16).

- [ ] **Step 1: Write the failing test** — append to `gui/ui/src/components/deck.test.tsx`

```tsx
import * as api from "../api";
import type { Arena as ArenaT } from "../types";

async function fillTwoAndName() {
  await mountCompose();
  fireEvent.click(screen.getByRole("button", { name: "4" }));
  fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
  fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
  fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "ship the deck" } });
}

describe("Deck compose — DEPLOY orchestration (DECK-F07/N04/N07, T-13/T-16)", () => {
  beforeEach(() => { useGui.getState().reset(); vi.clearAllMocks(); });

  it("runs save_team → up --team → create, ledgering each step", async () => {
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]));
    expect(api.saveTeam).toHaveBeenCalledWith("squad", [
      { id: "orchestrator", role: "orchestrator", runtime: null },
      { id: "worker", role: "worker", runtime: null },
    ]);
    expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]);
    const ledger = useGui.getState().ledger;
    expect(ledger.length).toBeGreaterThanOrEqual(3);          // save + up + create
    expect(ledger.every((o) => o.ok)).toBe(true);
  });

  it("stops at the failed step and names it (up fails → create never runs)", async () => {
    (api.herdAction as ReturnType<typeof vi.fn>).mockImplementation(
      async (verb: string) => verb === "up"
        ? { ok: false, code: 1, stdout: "", stderr: "no host" }
        : { ok: true, code: 0, stdout: "", stderr: "" });
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(useGui.getState().pending).toBeNull()); // cleared on failure
    expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]);
    expect(api.herdAction).not.toHaveBeenCalledWith("create", expect.anything());
    const led = useGui.getState().ledger;
    expect(led.some((o) => /up/i.test(o.label) && !o.ok)).toBe(true);
  });

  it("confirms before overwriting an existing team file", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.change(screen.getByLabelText(/squad name/i), { target: { value: "dev" } });
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    expect(confirmSpy).toHaveBeenCalled();
    expect(api.saveTeam).not.toHaveBeenCalled();               // declined → no write
    confirmSpy.mockRestore();
  });

  it("flips to Command mode when the watcher shows agents (not on child exit)", async () => {
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]));
    expect(useGui.getState().view === "deck").toBe(true);
    // still compose until the watcher observes a roster
    useGui.getState().applySnapshot({ ...arena, roster: arena.roster } as ArenaT); // roster now non-empty
    await waitFor(() => expect(useGui.getState().deckMode).toBe("command"));
  });
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: FAIL "no DEPLOY button / saveTeam never called / no mode flip"

- [ ] **Step 3: Implement** — extend `ComposeBranch` in `gui/ui/src/views/Deck.tsx`:

```tsx
import { saveTeam, herdAction } from "../api";
import type { Order } from "../types";

// ...inside ComposeBranch, alongside the other hooks:
const pushOrder = useGui((s) => s.pushOrder);
const setPending = useGui((s) => s.setPending);
const setDeckMode = useGui((s) => s.setDeckMode);
const rosterLen = useGui((s) => s.arena?.roster.length ?? 0);
const deployingRef = useRef(false);

// Watcher-driven Command-mode flip: when agents appear during a deploy, flip —
// decoupled from the `up` child's exit (DECK-N04/T-16).
useEffect(() => {
  if (deployingRef.current && rosterLen > 0) {
    setDeckMode("command");
    deployingRef.current = false;
  }
}, [rosterLen, setDeckMode]);

const order = (label: string, command: string, ok: boolean): Order =>
  ({ ts: Date.now(), label, command, ok });

async function deploy(): Promise<void> {
  const specs = specsFromSlots(slots.slice(0, gridSize));
  if (specs.length === 0) return;
  const name = squadName.trim();
  const goal = objective.trim();
  // (1) overwrite guard — window.confirm is the executable fallback; Task 9's
  //     <ConfirmModal> may later replace it for visual parity (behavior identical).
  if (teams.includes(name) &&
      !window.confirm(`Team "${name}" already exists — overwrite its file?`)) return;

  deployingRef.current = true;
  setPending(`Deploying ${name} …`);
  try {
    // (2) write the team file (in-proc crate writer, no DB handle)
    try {
      await saveTeam(name, specs);
      pushOrder(order(`SAVE TEAM ${name}`, `teams::save_team ${name}`, true));
    } catch (e) {
      pushOrder(order(`SAVE TEAM ${name}`, String(e), false));
      throw new Error(`SAVE TEAM: ${e}`);
    }
    // (3) launch the herd (long verb — may block for tens of seconds)
    const up = await herdAction("up", ["--team", name]);
    pushOrder(order(`UP ${name}`, `drover up --team ${name}`, up.ok));
    if (!up.ok) throw new Error(`UP: ${up.stderr || `exit ${up.code}`}`);
    onDeployed(name); // record the launched squad name — Deck names it in the FRESH RESTART consequence (R7/N03)
    // (4) set the goal in the chosen mode (plan/create)
    const verb = planMode === "plan" ? "plan" : "create";
    const brief = await herdAction(verb, [goal]);
    pushOrder(order(`${verb.toUpperCase()} GOAL`, `drover ${verb} "${goal}"`, brief.ok));
    if (!brief.ok) throw new Error(`${verb.toUpperCase()}: ${brief.stderr || `exit ${brief.code}`}`);
  } catch (e) {
    deployingRef.current = false;
    console.error(`DEPLOY failed at ${e}`); // Task 9's toast surfaces this too (DECK-N07)
  } finally {
    setPending(null); // pending clears when the chain settles; the flip is watcher-driven
  }
}
```

and render the button at the bottom of the `.manifest` block (replacing the Task-11
comment):

```tsx
<button className="deploybtn" type="button" disabled={units === 0}
  aria-label={`DEPLOY ${units} units as ${squadName.trim() || "squad"}`}
  onClick={() => void deploy()}>
  DEPLOY SQUAD
  <span className="cc">teams::save_team · drover up --team {squadName.trim() || "…"} · {planMode}</span>
</button>
```

then **port CSS** into `theme.css`: append deck.html `.deploybtn`+`sweepcta` (already
in the 337–369 range from Task 11 if not yet added) and the launch-sequence block
lines **478–500** (`.toastwrap`/`.toast`, `.launch`, `.edgeflash`) plus the
reduced-motion additions **513–524**. Guard the optional launch flourish behind
`reduceMotion` from `lib/motion.ts` (the functional chain above runs unconditionally).

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/deck.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/views/Deck.tsx gui/ui/src/components/deck.test.tsx gui/ui/src/theme.css && git commit -m "feat(deck): DEPLOY orchestration save_team→up→plan/create with ledger + watcher-driven flip (DECK-F07/N04/N07)"`

---

### Task 13: `LoadoutEditor` — the shared six-field RE-ARM surface (cli_caps-gated, atomic save, guarded RE-ARM NOW)

**Files:**
- Create: `gui/ui/src/components/LoadoutEditor.tsx`
- Test: `gui/ui/src/components/loadout-editor.test.tsx`
- Modify: `gui/ui/src/theme.css` (port the deck.html LOADOUT-DRAWER CSS)

**Interfaces:**
- Consumes: `loadoutOptions()`, `saveLoadout(spec)`, `herdAction(verb,args)` (api.ts, Task 6); `OptionSources` **incl. `caps`** (types.ts, Task 5/6), `LoadoutSpecJs`, `Order` (types.ts); `useGui` + `pushOrder` + `arena.loadouts` (store.ts, Task 6); `ACTIONS.RE_ARM_NOW` + `ActionDef` (lib/actions.ts, Task 8); `ConfirmModal` (Task 9) — controlled, props `{ action: ActionDef; consequence: string; command: string; onAuthorize: () => void; onClose: () => void }`.
- Produces: `LoadoutEditor` (default export) + `interface LoadoutEditorProps { class: string; scope: "class"|"agent"; agentId?: string; onClose?: () => void }` — consumed by Task 14 (Armory + Deck card RE-ARM).

> **Seam note:** RE-ARM NOW's consequence is *target-specific* ("respawns coder-1" / "every live coder"), which the arena-level `consequence(action, arena)` from lib/actions.ts cannot name. LoadoutEditor therefore builds its own consequence string and hands it to the **same** `ConfirmModal` via its `consequence` prop — satisfying T-11's "same confirm modal" for RE-ARM NOW without changing `consequence()`'s signature (that helper stays the producer for the herd-wide/task actions).

- [ ] **Step 1: Write the failing test** — `gui/ui/src/components/loadout-editor.test.tsx`. Mock the api + isolate `ConfirmModal` (its DOM is Task 9's concern; here we test LoadoutEditor's gating/save/respawn logic):
```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import * as api from "../api";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
}));
// Isolate LoadoutEditor from the (Task 9) ConfirmModal internals.
vi.mock("./ConfirmModal", () => ({
  default: ({ command, onAuthorize }: { command: string; onAuthorize: () => void }) => (
    <div role="alertdialog">
      <span data-testid="cmd">{command}</span>
      <button onClick={onAuthorize}>AUTHORIZE</button>
    </div>
  ),
}));

const OPTS = {
  roles: ["orchestrator", "worker", "coder", "reviewer", "researcher"],
  runtimes: ["claude", "droid"],
  models: ["opus", "sonnet", "haiku"],
  mcp: ["exa", "context7", "socraticode", "lean-ctx"],
  subagents: ["code-architect", "code-reviewer", "web-researcher"],
  caps: {
    claude: { model: true, mcp: true, subagents: true },
    droid: { model: false, mcp: false, subagents: false },
  },
};
const arena = arenaFixture as unknown as Arena;

describe("LoadoutEditor", () => {
  beforeEach(() => {
    (api.loadoutOptions as unknown as ReturnType<typeof vi.fn>).mockResolvedValue(OPTS);
    (api.saveLoadout as unknown as ReturnType<typeof vi.fn>).mockClear();
    (api.herdAction as unknown as ReturnType<typeof vi.fn>).mockClear();
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
  });

  it("states its CLASS scope, seeds the six fields, and saves atomically with an apply-on-next-spawn banner", async () => {
    render(<LoadoutEditor class="coder" scope="class" />);
    expect(screen.getByText(/editing the coder class — affects all coders/i)).toBeInTheDocument();
    await screen.findByText("claude");                       // runtime cycler current, options loaded
    expect(screen.getByLabelText("Doctrine")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "SAVE" }));
    await screen.findByText(/SAVED — applies on next spawn/i);
    expect(api.saveLoadout).toHaveBeenCalledTimes(1);        // ATOMIC — one call
    expect((api.saveLoadout as unknown as ReturnType<typeof vi.fn>).mock.calls[0][0].class).toBe("coder");
  });

  it("reads cli_caps (not a re-encoded table): droid greys gear+subagents and disables model, each with a reason", async () => {
    render(<LoadoutEditor class="coder" scope="class" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByLabelText("Next runtime"));  // claude → droid
    expect(await screen.findByText("droid")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /APEX/ })).toBeDisabled();      // model_flag None
    expect(screen.getByText(/no --model flag/i)).toBeInTheDocument();
    expect(screen.getByText(/has no MCP support/i)).toBeInTheDocument();       // gear reason
    expect(screen.getByText(/cannot spawn subagents/i)).toBeInTheDocument();   // subagents reason
  });

  it("guards RE-ARM NOW behind a confirm, then fires drover respawn for the scope", async () => {
    const { unmount } = render(<LoadoutEditor class="coder" scope="class" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByRole("button", { name: /RE-ARM NOW/ }));
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(screen.getByTestId("cmd").textContent).toBe("drover respawn --class coder");
    fireEvent.click(screen.getByRole("button", { name: "AUTHORIZE" }));
    await vi.waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("respawn", ["--class", "coder"]));
    unmount();

    (api.herdAction as unknown as ReturnType<typeof vi.fn>).mockClear();
    render(<LoadoutEditor class="coder" scope="agent" agentId="coder-1" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByRole("button", { name: /RE-ARM NOW/ }));
    fireEvent.click(screen.getByRole("button", { name: "AUTHORIZE" }));
    await vi.waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("respawn", ["coder-1"]));
  });
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/loadout-editor.test.tsx`  Expected: FAIL "Cannot find module './LoadoutEditor'"

- [ ] **Step 3: Implement** — `gui/ui/src/components/LoadoutEditor.tsx`. **PORT** deck.html's *LOADOUT DRAWER (ARMORY BAY · RE-FIT)* — markup lines 668-727, CSS lines 371-443, behavior lines 1041-1105: the `.dh` header + `.applybanner` + one `.dsec` per field (`.cycler` runtime, `.tiergauge`/`.tierbtn` model, `.doctedit`, three `.chipwrap`/`.chip`/`.chipadd`), `.gatemsg` + `.dsec.gated` for the cli_caps greys, and the `.df` footer (`.rearmnow` + STAGE→SAVE ghost). Model gating is the honesty upgrade over the mockup (deck.html never gated the tier gauge).
```tsx
// The shared LOADOUT EDITOR ("RE-ARM" surface, DECK-F08) — the six real loadout
// fields (runtime · model · doctrine · perks · gear · subagents) with live
// cli_caps gating (N09), an ATOMIC in-proc save (loadout::save, apply-on-next-
// spawn) and a guarded RE-ARM NOW (drover respawn). Mounted inline in the Armory
// (scope="class") and inside a Deck-card drawer (scope="agent"). PORTS deck.html
// §"LOADOUT DRAWER (ARMORY BAY · RE-FIT)": .dh/.applybanner/.dsec/.cycler/
// .tiergauge/.doctedit/.chipwrap/.chip/.chipadd/.gatemsg/.df/.rearmnow classes.

import { useEffect, useState } from "react";
import { useGui } from "../store";
import { loadoutOptions, saveLoadout, herdAction } from "../api";
import type { OptionSources, LoadoutSpecJs } from "../types";
import { ACTIONS } from "../lib/actions";
import ConfirmModal from "./ConfirmModal";

// Cosmetic model→tier labels for the gauge (matches snapshot::model_tier /
// deck.html MODEL_TIER); the preset list itself comes from the backend.
const TIER: Record<string, { label: string; pips: number }> = {
  opus: { label: "APEX", pips: 3 },
  sonnet: { label: "ELITE", pips: 2 },
  haiku: { label: "SCOUT", pips: 1 },
};

export interface LoadoutEditorProps {
  class: string;               // loadout::save is ALWAYS per-class (D5)
  scope: "class" | "agent";    // who RE-ARM NOW targets
  agentId?: string;            // required when scope==="agent"
  onClose?: () => void;        // present ⇒ render the esc✕ close (Deck drawer)
}

export default function LoadoutEditor({ class: cls, scope, agentId, onClose }: LoadoutEditorProps) {
  const arena = useGui((s) => s.arena);
  const pushOrder = useGui((s) => s.pushOrder);
  const seed = arena?.loadouts.find((l) => l.class === cls);

  const [opts, setOpts] = useState<OptionSources | null>(null);
  const [runtime, setRuntime] = useState(seed?.runtime ?? "claude");
  const [model, setModel] = useState<string | null>(seed?.model ?? null);
  const [doctrine, setDoctrine] = useState(seed?.doctrine ?? "");
  const [perks, setPerks] = useState<string[]>(seed?.perks ?? []);
  const [gear, setGear] = useState<string[]>(seed?.gear ?? []);
  const [subagents, setSubagents] = useState<string[]>(seed?.subagents ?? []);
  const [newPerk, setNewPerk] = useState("");
  const [saved, setSaved] = useState(false);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => { void loadoutOptions().then(setOpts); }, []);
  const dirty = () => setSaved(false);

  const runtimes = opts?.runtimes.length ? opts.runtimes : [runtime];
  const cap = opts?.caps[runtime];                 // undefined until options load
  const modelOff = !!cap && !cap.model;            // droid: cli_caps model_flag None
  const gearOff = !!cap && !cap.mcp;               // non-claude: no --mcp-config
  const subOff = !!cap && !cap.subagents;          // non-claude: no --agents
  const cycle = (dir: number) => {
    const i = Math.max(0, runtimes.indexOf(runtime));
    setRuntime(runtimes[(i + dir + runtimes.length) % runtimes.length]);
    dirty();
  };

  const scopeTitle = `editing the ${cls} class — affects all ${cls}s`;
  const respawnCmd = scope === "agent" ? `drover respawn ${agentId}` : `drover respawn --class ${cls}`;
  const respawnConseq = scope === "agent"
    ? `Respawns ${agentId} with the ${cls} loadout — its pane is killed and a fresh one arms with the current build. In-flight work on this pane is lost.`
    : `Respawns every live ${cls} with the ${cls} loadout — each pane is killed and re-armed. In-flight work on those panes is lost.`;

  const onSave = async () => {
    const spec: LoadoutSpecJs = {
      class: cls, runtime, model, doctrine: doctrine.trim() || null, perks, gear, subagents,
    };
    try {
      await saveLoadout(spec);                     // ONE atomic in-proc loadout::save
      setSaved(true);
      pushOrder({ ts: Date.now(), label: `STAGE · ${cls}`, command: `loadout save ${cls}`, ok: true });
    } catch {
      pushOrder({ ts: Date.now(), label: `STAGE · ${cls}`, command: `loadout save ${cls}`, ok: false });
    }
  };
  const doRespawn = async () => {
    setConfirming(false);
    const args = scope === "agent" ? [agentId as string] : ["--class", cls];
    const label = `RE-ARM NOW · ${scope === "agent" ? agentId : cls}`;
    try {
      const r = await herdAction("respawn", args);
      pushOrder({ ts: Date.now(), label, command: respawnCmd, ok: r.ok });
    } catch {
      pushOrder({ ts: Date.now(), label, command: respawnCmd, ok: false });
    }
    onClose?.();
  };

  return (
    <section className="loadout-editor" aria-label={`Loadout editor — ${cls} class`}>
      <div className="dh">
        <div className="who">
          <div className="eyebrow">ARMORY BAY · RE-FIT</div>
          <div className="n">{(scope === "agent" ? agentId ?? cls : cls).toUpperCase()}</div>
          <div className="cls scope-note" title={scopeTitle}>{scopeTitle}</div>
        </div>
        {onClose && (
          <button className="close" type="button" onClick={onClose} aria-label="Close loadout editor">esc ✕</button>
        )}
      </div>

      <div className="db">
        {saved && (
          <div className="applybanner" role="status">
            <span className="b">⚡ SAVED — applies on next spawn</span> — the running pane keeps its current build until re-armed.
          </div>
        )}

        {/* Runtime — deck.html .cycler */}
        <div className="dsec">
          <div className="dlab"><span className="t">Runtime</span><span className="line" /></div>
          <div className="cycler">
            <button className="arw" type="button" aria-label="Previous runtime" onClick={() => cycle(-1)}>‹</button>
            <div className="cur">
              <div className="rt" title={runtime}>{runtime}</div>
              <div className="cap">{cap ? (cap.mcp ? "MCP gear + subagents supported" : "no MCP / no subagents (cli_caps)") : "…"}</div>
            </div>
            <button className="arw" type="button" aria-label="Next runtime" onClick={() => cycle(1)}>›</button>
          </div>
        </div>

        {/* Model tier — deck.html .tiergauge; gated when cli_caps model_flag is None */}
        <div className={"dsec" + (modelOff ? " gated" : "")}>
          <div className="dlab"><span className="t">Model tier</span><span className="line" />{modelOff && <span className="gated">CLI default</span>}</div>
          <div className="tiergauge" role="group" aria-label="Model tier">
            {(opts?.models ?? ["opus", "sonnet", "haiku"]).map((m) => {
              const t = TIER[m] ?? { label: m.toUpperCase(), pips: 1 };
              return (
                <button key={m} type="button" className="tierbtn" data-t={t.label}
                  aria-pressed={model === m} disabled={modelOff}
                  onClick={() => { setModel(m); dirty(); }}>
                  <div className="tn">{t.label}</div>
                  <div className="tm" title={m}>{m}</div>
                  <div className="tpips">{Array.from({ length: t.pips }).map((_, i) => <i key={i} />)}</div>
                </button>
              );
            })}
          </div>
          {modelOff && (
            <div className="gatemsg"><span>⚠</span><span>{runtime} exposes no --model flag (cli_caps) — model stays the CLI default.</span></div>
          )}
        </div>

        {/* Doctrine — deck.html .doctedit */}
        <div className="dsec">
          <div className="dlab"><span className="t">Doctrine</span><span className="line" /></div>
          <textarea className="doctedit" aria-label="Doctrine" value={doctrine}
            onChange={(e) => { setDoctrine(e.target.value); dirty(); }} />
        </div>

        {/* Perks — free-text chips (all truncate: DECK-N05) */}
        <div className="dsec">
          <div className="dlab"><span className="t">Perks</span><span className="line" /></div>
          <div className="chipwrap">
            {perks.map((p, i) => (
              <span className="chip" key={i} title={p}>
                <span className="di">◈</span><span className="chiptext">{p}</span>
                <button className="x" type="button" aria-label={`remove perk ${p}`}
                  onClick={() => { setPerks(perks.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <form onSubmit={(e) => { e.preventDefault(); const v = newPerk.trim(); if (v) { setPerks([...perks, v]); setNewPerk(""); dirty(); } }}>
              <input className="perkadd" aria-label="Add perk" placeholder="+ perk"
                value={newPerk} onChange={(e) => setNewPerk(e.target.value)} />
            </form>
          </div>
        </div>

        {/* Gear · MCP — deck.html #secGear; claude-only via cli_caps.mcp */}
        <div className={"dsec" + (gearOff ? " gated" : "")} id="secGear">
          <div className="dlab"><span className="t">Gear · MCP servers</span><span className="line" />{gearOff && <span className="gated">claude only</span>}</div>
          <div className="chipwrap">
            {gear.map((g, i) => (
              <span className="chip gear" key={i} title={g}>
                <span className="di">▪</span><span className="chiptext">{g}</span>
                <button className="x" type="button" aria-label={`remove gear ${g}`}
                  onClick={() => { setGear(gear.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <ChipAdd label="+ GEAR" disabled={gearOff}
              options={(opts?.mcp ?? []).filter((m) => !gear.includes(m))}
              onPick={(v) => { setGear([...gear, v]); dirty(); }} />
          </div>
          {gearOff && <div className="gatemsg"><span>⚠</span><span>{runtime} has no MCP support — gear applies on claude only.</span></div>}
        </div>

        {/* Subagents · summons — deck.html #secSum; claude-only via cli_caps.subagents */}
        <div className={"dsec" + (subOff ? " gated" : "")} id="secSum">
          <div className="dlab"><span className="t">Subagents · summons</span><span className="line" />{subOff && <span className="gated">claude only</span>}</div>
          <div className="chipwrap">
            {subagents.map((s, i) => (
              <span className="chip summon" key={i} title={s}>
                <span className="di">✦</span><span className="chiptext">{s}</span>
                <button className="x" type="button" aria-label={`remove subagent ${s}`}
                  onClick={() => { setSubagents(subagents.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <ChipAdd label="+ SUMMON" disabled={subOff}
              options={(opts?.subagents ?? []).filter((s) => !subagents.includes(s))}
              onPick={(v) => { setSubagents([...subagents, v]); dirty(); }} />
          </div>
          {subOff && <div className="gatemsg"><span>⚠</span><span>{runtime} cannot spawn subagents — summons apply on claude only.</span></div>}
        </div>
      </div>

      {/* Footer — deck.html .df */}
      <div className="df">
        <button className="rearmnow" type="button" onClick={() => setConfirming(true)}>
          RE-ARM NOW<span className="cc">{respawnCmd}</span>
        </button>
        <button className="ghost" type="button" onClick={onSave}>SAVE</button>
      </div>

      {confirming && (
        <ConfirmModal action={ACTIONS.RE_ARM_NOW} consequence={respawnConseq}
          command={respawnCmd} onAuthorize={doRespawn} onClose={() => setConfirming(false)} />
      )}
    </section>
  );
}

// A gear/summon adder: a native <select> styled as deck.html's .chipadd. Greyed
// (claude-only) or when the pool is exhausted; picking appends and self-resets.
function ChipAdd({ label, options, disabled, onPick }: {
  label: string; options: string[]; disabled: boolean; onPick: (v: string) => void;
}) {
  const empty = options.length === 0;
  return (
    <select className="chipadd" aria-label={label.replace("+", "add").trim()} value=""
      disabled={disabled || empty}
      onChange={(e) => { if (e.target.value) onPick(e.target.value); }}>
      <option value="">{disabled ? `${label} (claude only)` : empty ? "none left" : label}</option>
      {options.map((o) => <option key={o} value={o}>{o}</option>)}
    </select>
  );
}
```
Then append to `gui/ui/src/theme.css` the ported deck.html blocks (lines 371-443), scoped under `.loadout-editor` (the outer fixed `.drawer` + `.scrim-dim` from deck.html are added in Task 14 for the Deck-card variant only). Add three small real-editor extras beyond the mockup (every text node truncates — DECK-N05):
```css
.loadout-editor{display:flex;flex-direction:column;min-height:0}
.loadout-editor .db{flex:1;overflow-y:auto;padding:16px 18px 18px}
.loadout-editor .scope-note{max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.loadout-editor .chip .chiptext{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:130px}
.loadout-editor .rearmnow .cc{overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:100%}
.loadout-editor .perkadd,.loadout-editor select.chipadd{padding:5px 9px;font:inherit;font-size:11px;color:var(--ink2);
  background:rgba(8,12,20,.6);border:1px dashed color-mix(in srgb,var(--accent) 50%,transparent);max-width:150px}
.loadout-editor select.chipadd:disabled,.loadout-editor .tierbtn:disabled{opacity:.32;cursor:not-allowed;filter:grayscale(.6)}
```

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/loadout-editor.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/components/LoadoutEditor.tsx gui/ui/src/components/loadout-editor.test.tsx gui/ui/src/theme.css && git commit -m "feat(deck): shared LoadoutEditor — six cli_caps-gated fields, atomic save, guarded RE-ARM NOW"`

---

### Task 14: Mount `LoadoutEditor` live in the Armory + wire the Deck card RE-ARM rail to the same editor

**Files:**
- Modify: `gui/ui/src/views/Armory.tsx` (swap the ghosted `ReArmCTA` for the live editor)
- Modify: `gui/ui/src/components/armory.test.tsx` (the old ghosted-CTA assertion must become the live editor)
- Modify: `gui/ui/src/views/Deck.tsx` (render the `<LoadoutEditor>` drawer off the Deck-owned `editorTarget`; the RE-ARM handler is ALREADY threaded via the Task-8 `renderRail` closure)
- Test: `gui/ui/src/components/deck-rearm.test.tsx`

**Interfaces:**
- Consumes: `LoadoutEditor` + `LoadoutEditorProps` (Task 13); `SquadGrid` (Task 7, keeps `renderRail?`/`control?`/`cards?` + `gridSize`/`onGridSize`), `BayCard` (Task 7, keeps `{ card, bay, children }`), `ActionRail` (Task 8, keeps `{ card, onOrder, onReArm }`); Deck-owned `editorTarget`/`setEditorTarget` (Task 8); `AgentCard` (types.ts); F03 requires the RE-ARM rail control to be *reversible navigation, not a verb*.
- Produces: the Deck loadout drawer (deck.html `.scrim-dim` + `.drawer.on`) rendered off `editorTarget` — scope `"agent"` when `agentId` is present, else `"class"`; the Armory's live class-scoped `<LoadoutEditor>`. NO new props on `SquadGrid`/`BayCard`/`ActionRail` — the RE-ARM handler flows through the EXISTING `renderRail` closure, which sets `editorTarget`.

- [ ] **Step 1: Write the failing test** — replace armory.test.tsx's "ghosted re-arm CTA" case, and add the Deck-rearm wiring test. In `armory.test.tsx`, delete the `it("renders the engine roster and a ghosted re-arm CTA", …)` block's re-arm assertion (`getByRole("button",{name:/re-arm/i})` + `aria-disabled`) and replace with a live-editor assertion; extend the api mock with the new commands:
```tsx
// armory.test.tsx — top: extend the existing api mock (Task-13 shape)
vi.mock("../api", () => ({
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));

it("mounts the live class-scoped LoadoutEditor (no ghosted CTA)", () => {
  render(<Armory />);                                   // beforeEach selects coder-1
  expect(screen.getByText(/editing the coder class — affects all coders/i)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "SAVE" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /re-arm · next respawn/i })).toBeNull(); // ghost gone
});
```
Then the Deck wiring test — `gui/ui/src/components/deck-rearm.test.tsx`:
```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Deck from "../views/Deck";

vi.mock("../api", () => ({
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: ["orchestrator","worker","coder","reviewer","researcher"],
    runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  listTeams: vi.fn(async () => ["dev"]),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/x.yaml"),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));
const arena = arenaFixture as unknown as Arena;

describe("Deck card RE-ARM → shared editor", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    useGui.getState().setView("deck");
    useGui.getState().setDeckMode("command");
  });

  it("opens the agent-scoped LoadoutEditor drawer without a confirm (F03 navigation)", async () => {
    render(<Deck />);
    // the first live coder card's RE-ARM rail control (label maps to ACTIONS RE-ARM)
    const rearm = screen.getAllByRole("button", { name: /^RE-ARM(?! NOW)/i })[0];
    fireEvent.click(rearm);
    expect(await screen.findByRole("region", { name: /loadout editor — coder class/i })).toBeInTheDocument();
    // agent scope ⇒ RE-ARM NOW would target the single agent, not --class
    expect(screen.getByRole("button", { name: /RE-ARM NOW drover respawn coder-1/i })).toBeInTheDocument();
    // opening the editor is reversible navigation — no confirm modal fired
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("compose EDIT LOADOUT ▸ RE-ARM opens the CLASS-scoped editor (R5, F03 navigation)", async () => {
    useGui.getState().setDeckMode("compose");
    render(<Deck />);
    // fill bay 1 with a coder via that slot's role picker
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("coder"));
    // open the shared editor from the filled slot's EDIT LOADOUT ▸ RE-ARM button
    fireEvent.click(screen.getByRole("button", { name: /edit loadout/i }));
    const editor = await screen.findByRole("region", { name: /loadout editor — coder class/i });
    expect(editor).toBeInTheDocument();
    // class scope ⇒ RE-ARM NOW targets --class coder, never a single agent
    expect(screen.getByRole("button", { name: /RE-ARM NOW drover respawn --class coder/i })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
});
```

- [ ] **Step 2: Run test to verify it fails** — Run: `cd gui/ui && npx vitest run src/components/armory.test.tsx src/components/deck-rearm.test.tsx`  Expected: FAIL "editing the coder class … not found" / "Deck has no onReArm wiring"

- [ ] **Step 3: Implement** — Armory swap:
```tsx
// gui/ui/src/views/Armory.tsx — replace the ReArmCTA import + <ReArmCTA /> usage
import LoadoutEditor from "../components/LoadoutEditor";
// …in the .sheet, where <ReArmCTA /> was:
<LoadoutEditor class={agent.class} scope="class" />
```
Deck drawer, off the Deck-owned `editorTarget` (Task 8 already declares `editorTarget`/`setEditorTarget` and threads the RE-ARM handler through the `renderRail` closure — `onReArm={(card) => setEditorTarget({ cls: card.class, agentId: card.id })}` — so `SquadGrid`/`BayCard`/`ActionRail` need NO new props here). Task 14 only adds the drawer that renders `<LoadoutEditor>` off `editorTarget` (port deck.html `.scrim-dim`/`.drawer` outer chrome, lines 372-378 + 668-670):
```tsx
// gui/ui/src/views/Deck.tsx — at the Deck root (renders for both modes):
import LoadoutEditor from "../components/LoadoutEditor";
// editorTarget: { cls: string; agentId?: string } | null  (Deck-owned, from Task 8)
{editorTarget && (
  <>
    <div className="scrim-dim on" onClick={() => setEditorTarget(null)} aria-hidden="true" />
    <aside className="drawer on" aria-label="Loadout editor drawer">
      <LoadoutEditor
        class={editorTarget.cls}
        scope={editorTarget.agentId ? "agent" : "class"}
        agentId={editorTarget.agentId}
        onClose={() => setEditorTarget(null)} />
    </aside>
  </>
)}
```
The command-card RE-ARM rail (Task 8's `renderRail`) supplies `agentId`, so the drawer opens in `"agent"` scope; the compose slot's EDIT LOADOUT ▸ RE-ARM (Task 10/11) sets `{ cls: role }` with no `agentId`, so the SAME drawer opens in `"class"` scope. Opening the drawer is reversible navigation — no confirm modal fires (F03).

- [ ] **Step 4: Run test to verify it passes** — Run: `cd gui/ui && npx vitest run src/components/armory.test.tsx src/components/deck-rearm.test.tsx`  Expected: PASS

- [ ] **Step 5: Commit** — `git add gui/ui/src/views/Armory.tsx gui/ui/src/views/Deck.tsx gui/ui/src/components/armory.test.tsx gui/ui/src/components/deck-rearm.test.tsx gui/ui/src/theme.css && git commit -m "feat(deck): mount live LoadoutEditor in Armory + wire card RE-ARM to the shared editor drawer"`

---

### Task 15: Finish — text-fit sweep (T-17), a11y + reduced-motion (T-18), joined gate, live smoke (T-20), v0.7.0 bump

**Files:**
- Test: `gui/ui/src/components/textfit.test.tsx`, `gui/ui/src/components/a11y.test.tsx`
- Modify: `Cargo.toml`, `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json` (→ `0.7.0`); `CHANGELOG.md`; `README.md`
- Verify: `gui/ui/src/theme.css` (the `@media (prefers-reduced-motion:reduce)` block ported from deck.html lines 513-524 covers the deck surfaces)

**Interfaces:**
- Consumes: every component from Tasks 1-14. Produces: a GREEN `./gate.sh` + a shipped v0.7.0.

- [ ] **Step 1: Write the failing tests** — text-fit (T-17): pathologically long strings on every editable surface must truncate — assert the ellipsizing class + a `title` carrying the full text (jsdom can't measure width, so the *contract* — truncation class present + full text recoverable on hover — is what we pin; the visual sweep in Step 4 confirms the pixels). `gui/ui/src/components/textfit.test.tsx`:
```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import BayCard from "./BayCard";
import ComposeSlot from "./ComposeSlot";
import ActionRail from "./ActionRail";
import ConfirmModal from "./ConfirmModal";
import { ACTIONS } from "../lib/actions";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  saveLoadout: vi.fn(async () => {}), herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}),
}));

const LONG = "an-extraordinarily-long-standing-directive-that-would-blow-out-any-fixed-width-chip-box-by-a-mile";
const arena = arenaFixture as unknown as Arena;
const longCard: AgentCard = {
  id: LONG, name: LONG, class: "coder", emblem: "λ", color: "#60a5fa", group: "OPERATIVES",
  state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5, mission_unit: "missions",
  level: 9, xp_pct: 85, branch: LONG, velocity_per_day: 0, contribution_pct: 0, tenure_ms: 0,
  task: { id: "t-1", title: LONG, status: "claimed", lease_pct: 40 }, comms: [],
};

describe("text-fit (DECK-N05/T-17)", () => {
  beforeEach(() => {
    useGui.getState().reset();
    // seed a coder loadout carrying a monstrous perk/gear/subagent
    const a = structuredClone(arena);
    const lo = a.loadouts.find((l) => l.class === "coder")!;
    lo.perks = [LONG]; lo.gear = [LONG]; lo.subagents = [LONG]; lo.doctrine = LONG;
    useGui.getState().applyInitial({ workspace: "/ws", arena: a, feed: [], selected: null });
  });

  it("LoadoutEditor: every long chip truncates and keeps the full value in title", () => {
    render(<LoadoutEditor class="coder" scope="agent" agentId="coder-1" />);
    // full value recoverable on hover, inner span carries the ellipsis class
    const chips = screen.getAllByTitle(LONG);
    expect(chips.length).toBeGreaterThanOrEqual(3);           // perk + gear + subagent
    for (const c of chips) expect(c.querySelector(".chiptext")).not.toBeNull();
    // the RE-ARM NOW command line + scope note ellipsize
    expect(document.querySelector(".loadout-editor .rearmnow .cc")).not.toBeNull();
    expect(document.querySelector(".loadout-editor .scope-note")).not.toBeNull();
  });

  it("BayCard: name + task + branch are title-recoverable and carry the ellipsis contract", () => {
    render(<BayCard card={longCard} bay={1} />);
    // name id → title on the .nmid span; task title + branch → title on their rows
    expect(document.querySelector(`.bay .nm .nmid[title="${LONG}"]`)).not.toBeNull();
    expect(document.querySelector(`.bay .task[title="${LONG}"]`)).not.toBeNull();
    expect(document.querySelector(`.bay .branch[title="${LONG}"]`)).not.toBeNull();
  });

  it("ComposeSlot: a long CUSTOM role never renders blank and stays title-recoverable", () => {
    render(<ComposeSlot bay={1} slot={{ role: LONG, runtime: null }} roles={[LONG]} runtimes={["claude"]}
      caps={{ model: true, mcp: true, subagents: true }}
      onPick={() => {}} onClear={() => {}} onRuntime={() => {}} onEditLoadout={() => {}} />);
    expect(screen.getByTitle(LONG)).toBeInTheDocument();       // .rn title=role
    expect(screen.getByText(/custom role/i)).toBeInTheDocument();
  });

  it("ActionRail: the surfaced cmdline exists for a pathologically long id", () => {
    render(<ActionRail card={longCard} onOrder={() => {}} onReArm={() => {}} />);
    expect(document.querySelector(".rail .cmdline")).not.toBeNull();
  });

  it("ConfirmModal: the command line .cx truncates a long command", () => {
    render(<ConfirmModal action={ACTIONS.RECALL} consequence={"line one\nline two"}
      command={`drover leave ${LONG}`} onAuthorize={() => {}} onClose={() => {}} />);
    expect(document.querySelector(".modal .cmdline .cx")).not.toBeNull();
    expect(screen.getByText(`drover leave ${LONG}`)).toBeInTheDocument(); // full command recoverable
  });
});
```
a11y (T-18): every control has an accessible name; the tier group + runtime arrows are labeled; on a non-reduced-motion assumption jsdom still renders the labeled DOM. `gui/ui/src/components/a11y.test.tsx`:
```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import ActionRail from "./ActionRail";
import ConfirmModal from "./ConfirmModal";
import { ACTIONS } from "../lib/actions";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude","droid"], models: ["opus","sonnet","haiku"],
    mcp: ["exa"], subagents: ["code-architect"], caps: { claude:{model:true,mcp:true,subagents:true}, droid:{model:false,mcp:false,subagents:false} } })),
  saveLoadout: vi.fn(async () => {}), herdAction: vi.fn(async () => ({ ok:true, code:0, stdout:"", stderr:"" })),
  personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}),
}));
const arena = arenaFixture as unknown as Arena;
const card: AgentCard = {
  id: "coder-1", name: "coder-1", class: "coder", emblem: "λ", color: "#60a5fa", group: "OPERATIVES",
  state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5, mission_unit: "missions",
  level: 9, xp_pct: 85, branch: "drover/coder-1", velocity_per_day: 0, contribution_pct: 0, tenure_ms: 0,
  task: { id: "t-1", title: "build", status: "claimed", lease_pct: 40 }, comms: [],
};

describe("a11y (DECK-N08/T-18)", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace:"/ws", arena, feed:[], selected:null });
    // Reduced motion (DECK-N08) is honored purely via the deck.html
    // `@media (prefers-reduced-motion:reduce)` CSS — jsdom does NOT evaluate media
    // queries, so the reduced-motion pixels are verified in the Step-4 visual smoke,
    // not here. Stub matchMedia so any reduceMotion() probe (lib/motion.ts) is safe.
    vi.stubGlobal("matchMedia", (q: string) => ({
      matches: false, media: q, onchange: null,
      addEventListener: () => {}, removeEventListener: () => {},
      addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
    }));
  });

  it("labels every editor control", async () => {
    render(<LoadoutEditor class="coder" scope="class" onClose={() => {}} />);
    await screen.findByText("claude");
    expect(screen.getByRole("region", { name: /loadout editor — coder class/i })).toBeInTheDocument();
    expect(screen.getByLabelText("Previous runtime")).toBeInTheDocument();
    expect(screen.getByLabelText("Next runtime")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Model tier" })).toBeInTheDocument();
    expect(screen.getByLabelText("Doctrine")).toBeInTheDocument();
    expect(screen.getByLabelText("Add perk")).toBeInTheDocument();
    expect(screen.getByLabelText("Close loadout editor")).toBeInTheDocument();
  });

  it("ActionRail: every per-card control has an accessible name", () => {
    render(<ActionRail card={card} onOrder={() => {}} onReArm={() => {}} />);
    for (const name of [/rally/i, /re-?arm/i, /requeue/i, /abort/i, /recall/i]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
  });

  it("ConfirmModal: alertdialog is labeled, controls named, AUTHORIZE takes visible focus", () => {
    render(<ConfirmModal action={ACTIONS.RECALL} consequence={"removes the unit"}
      command={"drover leave coder-1"} onAuthorize={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("alertdialog", { name: /recall/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /stand down/i })).toBeInTheDocument();
    // visible keyboard focus lands on AUTHORIZE (auto-focused on mount)
    expect(screen.getByRole("button", { name: /authorize/i })).toHaveFocus();
  });
});
```

- [ ] **Step 2: Run tests to verify they fail** — Run: `cd gui/ui && npx vitest run src/components/textfit.test.tsx src/components/a11y.test.tsx`  Expected: FAIL "`.chiptext` null / getByLabelText('Add perk') not found" until the Task-13 markup + Task-15 CSS extras land (they do; if a Task 7-10 surface — BayCard task/branch (Task 7), ComposeSlot role (Task 10), ActionRail cmdline (Task 8), ConfirmModal `.cx` (Task 9) — lacks the deck.html ellipsis class, add it now).

- [ ] **Step 3: Implement** —
  1. **Text-fit sweep:** grep the ported surfaces and confirm each long-text node carries the deck.html truncation contract (`white-space:nowrap;overflow:hidden;text-overflow:ellipsis`) — the classes to verify: `.obj .otitle`, `.bay .nm`/`.bay .nm .nmid` (the title-bearing id span, Task 7)/`.bay .task`/`.bay .branch`, `.slot .rn`, `.rail .cmdline`, `.lentry .lc`, `.modal .cmdline .cx`, plus Task-13's `.chiptext`/`.scope-note`/`.rearmnow .cc`. Add the class to any surface missing it (source of truth: deck.html lines 103, 190, 193, 225, 321, 468).
  2. **Reduced-motion:** confirm the deck.html `@media (prefers-reduced-motion:reduce)` block (lines 513-524) is present in `theme.css` for the deck surfaces (freeze `.bay .thrust`/`.coldember`/launch rings/`.deploybtn::after`; force `.bay,.slot{opacity:1;transform:none}`); add it if an earlier task (7-12) omitted it.
  3. **Version bump → 0.7.0:** `Cargo.toml` (drover crate — it gains `respawn`), `gui/src-tauri/Cargo.toml`, `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json`.
  4. **CHANGELOG.md** — prepend:
```markdown
## [0.7.0] — 2026-07-19 — P3c Command Deck (compose · command · re-arm)

- drover-gui: new **Command Deck** view (key `4`) — the GUI now *acts*. Two modes:
  **Compose** (build a 2/4/6/8 squad, name it, set an objective + PLAN/CREATE, and DEPLOY a
  real herd) and **Command** (a live agent-card grid with per-unit action rails + a
  herd-wide mission-control bar). Every gamified label maps 1:1 to a real `drover` verb and
  surfaces it; a session **Order Ledger** records each issued order + outcome.
- **Write pathway** (spec D3): reads stay in-proc (25ms watcher, unchanged); herd/DB writes
  **shell out** to an allow-listed supervisor-verb runner (`herd_action`, argv array, no
  shell); config authoring (`teams::save_team`, `loadout::save`) uses the crate's own
  writers in-proc — no writable DB handle is ever opened in the observer (N01).
- **Loadout editor** (RE-ARM): the six real fields (runtime · model · doctrine · perks ·
  gear · subagents) with live `cli_caps` gating — gear/subagents greyed off-claude, the
  model control disabled for runtimes with no `--model` flag (e.g. droid) — an atomic
  in-proc save (apply-on-next-spawn) and a guarded **RE-ARM NOW**. Reachable from the Armory
  (class scope, replaces the old ghosted CTA) and a Deck card (agent scope).
- **drover CLI (additive):** new `drover respawn <agent>` / `drover respawn --class <class>`
  (public wrapper over `Herder::respawn`); **behavior change** — `drover up --fresh` now
  prefers `META_TEAM` (the roster that actually launched) over `config.team` when no
  `--team` is given, so a fresh restart restarts the *running* herd.
- Absolute data honesty preserved: consequence readouts are arithmetically correct
  (live = DEPLOYED+HOLDING, down = DOWN, in-flight = queued+claimed+review); FRESH RESTART
  names the team the deck deployed when known, else "the running herd" — never a fabricated
  name. All text truncates/ellipsizes (N05); reduced-motion + a11y honored.
```
  5. **README.md** — add the Command Deck to the GUI feature list + note the new `drover respawn` verb and the `up --fresh` META_TEAM preference.

- [ ] **Step 4: Run the joined gate + live smoke** — Run: `./gate.sh`  Expected: `GATE GREEN` (cargo test/clippy/fmt for both crates + vitest + vite build). Then the **live in-browser smoke** (T-20 — layout/text-fit/async that jsdom can't see) in a scratch workspace:
  - `mkdir -p /tmp/deck-smoke && (cd /tmp/deck-smoke && git init -q && drover init)` then `cd gui && npm run tauri dev` pointed at `/tmp/deck-smoke`.
  - **Compose→DEPLOY (dry check):** open deck on the idle workspace → defaults to Compose; fill a 2-bay squad (orchestrator + coder), accept the proposed name, type an objective, confirm the launch manifest reads honest counts. (Full DEPLOY optional — it spawns real panes; at minimum verify the manifest + readback command string.)
  - **Quick action fires real drover:** with a herd up, click RALLY → confirm `drover nudge …` runs (Order Ledger entry `fired`, no confirm) and the card reflects it next watcher tick (fire-then-observe, N04).
  - **Confirm modal:** click RECALL → confirm modal names the exact consequence + real command; STAND DOWN cancels, AUTHORIZE fires.
  - **Loadout gating:** open RE-ARM, cycle runtime to `droid` → model tier disabled + reason, gear/subagents greyed + reasons; cycle back to claude → controls live. SAVE → "⚡ SAVED — applies on next spawn".
  - **Pending state:** trigger RE-ARM NOW / DEPLOY → the long-verb pending/progress state shows and the mode transition is driven by the watcher observing agents, not the child exit (N04).
  - **Text-fit at 1440×900 and narrower:** resize the window; verify no overflow/clipping on long objective/task/branch/agent/custom-role names in cards, slots, rails, and the modal.

- [ ] **Step 5: Commit** — `git add -A && git commit -m "chore(release): P3c Command Deck v0.7.0 — text-fit + a11y sweep, gate green, CHANGELOG + README"` then tag per the shipped convention: `git tag v0.7.0`.

---

## Deviations from the spec

- **DECK-N06/T-05 — `drover` bin resolution:** the bundled-sidecar resolution tier is deferred to backlog for v0.7.0 — resolution is **configured-path → PATH → typed error**; the sidecar tier is a packaging follow-up. `resolve_bin` and its `resolve_bin_prefers_configured_then_path_then_errors` test pin exactly these two tiers plus the typed error.
- **DECK spec T-19 — golden-fixture DTO update — OBSOLETED:** Reconciliation #6 makes **no DTO change** (`AgentCardDto.color` is the signature; tier comes from `arena.loadouts`), so there are no new tier/signature DTO fields and **no golden-fixture change is needed**. T-19 is dropped.
