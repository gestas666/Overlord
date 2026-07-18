# Loadout Subagents — Design Spec

> **Status:** Approved-for-planning · **Date:** 2026-07-18 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** P1 Core & Taxonomy (loadout system, v0.2.0) + P2 Observability (v0.3.0).
> **Frame:** equip each agent class with a chosen set of Claude Code subagents, with sensible role-respecting defaults and full parity with the existing `gear`/`perks` mechanics.

## 1. Context

drover launches AI CLI agents (mostly `claude`) into terminal panes. Each **class**
(role) carries a **loadout** — per-class gear stored one YAML per class in
`.drover/loadouts/<class>.yml` and edited from the CLI (`drover loadout …`) or the
dash **armory** (press `a`). A `Loadout` today carries: `class`, `emblem`,
`runtime`, `model`, `doctrine`, `perks` (standing directives delivered in the join
briefing), and `gear` (MCP server names from `~/.claude.json`, materialized into a
per-class `--mcp-config` file at spawn by `Loadout::arm`).

**Claude Code subagents** are specialized agents defined as `.claude/agents/*.md`
files (YAML frontmatter — `name`, `description`, optional `tools`/`model`/… — plus a
Markdown body that is the agent's system prompt). A running `claude` CLI can
dispatch them via its Task/Agent tool.

**The key enabling mechanism (verified against Claude Code docs, 2026-07-18):**
the `claude` CLI accepts a `--agents '<json>'` launch flag that injects subagent
definitions **inline, for that session only, at the highest discovery precedence,
and never writes them to disk.** The JSON shape mirrors the file frontmatter with
the body carried as `prompt`:

```bash
claude --agents '{"code-architect":{"description":"…","prompt":"<body>","tools":["Read","Grep","Glob"],"model":"opus"}}'
```

This is decisive: it lets drover equip a spawned agent with exactly the chosen
subagents **without dropping files into the agent's git worktree** — preserving the
P1 isolation invariant (writing agents must never see stray files in their tree).

**Through-line:** subagents are a new *kind of gear*. The loadout machinery already
knows how to (a) hold a selectable list, (b) resolve it against an external source,
(c) decorate the spawn command, (d) brief the agent, and (e) edit it from CLI +
armory. This spec adds a `subagents` list that reuses every one of those seams.

## 2. Goals & non-goals

### Goals
1. **Equip a class with subagents** — a `subagents:` list on each loadout, wired
   into the `claude` spawn via `--agents` JSON.
2. **Role-respecting defaults** — builtin classes ship with sensible defaults that
   do not duplicate another herd role.
3. **Both sources, mergeable** — select from the user's own library
   (`~/.claude/agents/` + project `.claude/agents/`) *and* a small drover-bundled
   default set, with deterministic precedence.
4. **Full parity with `gear`** — CLI verbs (`loadout subagent-add/-rm/subagents`)
   **and** the dash armory row, plus a join-briefing line.

### Non-goals (YAGNI)
- **Non-claude runtimes.** `--agents` is a Claude Code flag; other CLIs skip with a
  warning, exactly as MCP gear is claude-only today.
- **Per-agent-instance overrides.** Subagents are per *class*, like the rest of the
  loadout. (An individual agent inherits its class loadout.)
- **Authoring/editing subagent definitions inside drover.** drover *references and
  wires* subagents; you author `.md` files in your library or drover ships bundled
  ones. No in-app subagent editor.
- **An allowlist beyond selection.** The selected list IS the allowlist; Claude Code
  has no separate per-session subagent allowlist to model.
- **Nested drover herds.** "Subagent" here means a Claude Code subagent, not a
  drover child agent on the SQLite bus.

## 3. Locked decisions (Albert-approved — do not relitigate)
1. **Subagent = Claude Code `.claude/agents/*.md` definition**, wired at spawn like
   MCP gear.
2. **Delivery via `claude --agents '<json>'`** (session-only inline JSON), NOT by
   writing files into `.claude/agents/`. This is what keeps the isolation invariant.
3. **Both sources, merged**, resolved by precedence
   **project `.claude/agents/` > user `~/.claude/agents/` > drover-bundled** (a
   name in a higher source wins; drover-bundled is the pure fallback/default set,
   overridable by name).
4. **Per-class defaults are role-respecting** (do not duplicate a herd role):
   - `orchestrator → [code-architect]` (planning/architecture aid)
   - `researcher → [web-researcher]` (docs/web search)
   - `worker → []`, `coder → []`, `reviewer → []`
   All defaults are editable per class.
5. **claude-only**, with a graceful skip-with-warning on other runtimes (mirrors MCP
   gear).
6. **Full parity with gear now** — config field + CLI verbs + dash armory row in
   this deliverable (not deferred).

## 4. Data model

Add one field to `Loadout` (`src/loadout.rs`), mirroring `gear`:

```rust
/// Claude Code subagent names (from the merged library) wired in at spawn
/// via `claude --agents`. Empty = none.
#[serde(default)]
pub subagents: Vec<String>,
```

- `#[serde(default)]` ⇒ **backward compatible**: existing loadout YAML without a
  `subagents:` key loads as empty.
- `Loadout::new(class)` returns the **role-respecting default** for that class
  (see §6), so a freshly-seeded loadout is correct out of the box.

## 5. Sources & resolution

Two new functions in `src/loadout.rs`, mirroring `available_mcp_servers` /
`write_mcp_config`:

- `available_subagents(workspace) -> Vec<String>` — union of subagent **names**
  discovered from, in precedence order:
  1. project `<workspace>/.claude/agents/*.md`
  2. user `~/.claude/agents/*.md`
  3. drover-bundled `assets/subagents/*.md`

  Names deduped (keeping the highest-precedence source), sorted for display. The
  "name" is the frontmatter `name`, falling back to the file stem.

- `resolve_subagent(workspace, name) -> Option<SubagentDef>` — returns the
  definition from the **highest-precedence** source that defines `name`, parsed from
  its `.md` (frontmatter + body). `None` if no source defines it.

`SubagentDef` is a thin parsed form:

```rust
pub struct SubagentDef {
    pub name: String,          // frontmatter `name` or file stem
    pub frontmatter: serde_yaml::Mapping, // description, tools, model, … (verbatim)
    pub body: String,          // the Markdown system prompt
}
```

**Bundled set location:** `drover/assets/subagents/*.md`, resolved relative to the
drover binary/repo the same way `assets/personas/` is today.

## 6. Per-class defaults

`Loadout::new(class)` seeds the role-respecting default (all editable afterwards):

| class | default `subagents` |
|---|---|
| orchestrator | `["code-architect"]` |
| researcher | `["web-researcher"]` |
| worker | `[]` |
| coder | `[]` |
| reviewer | `[]` |
| (other/custom) | `[]` |

`init_defaults` writes these into the seeded `.drover/loadouts/<class>.yml` files.

**Rationale:** worker/coder/reviewer *are* the herd's doers/reviewer; giving them a
`code-reviewer`/`test-runner` subagent would duplicate and undermine the dedicated
reviewer agent. orchestrator (plans, integrates) and researcher (gathers) get
**read-only helpers** that aid without overlapping a role.

## 7. Bundled subagents (the shipped defaults)

Two `.md` files under `drover/assets/subagents/`, authored read-only so they can
never write to an agent's tree:

- **`code-architect.md`** — designs/plans within existing patterns.
  `tools: Read, Grep, Glob` (no Write/Edit/Bash). `model: opus`.
- **`web-researcher.md`** — fetches docs / searches the web and summarizes.
  `tools: WebFetch, WebSearch, Read`. `model: sonnet`.

(Exact prompt bodies authored in the implementation; each is a focused,
single-purpose system prompt.)

## 8. Spawn wiring (`arm`, claude-only)

Extend `CliCaps` with `subagents: bool` (true **only** for `claude`, exactly like
`mcp`). In `Loadout::arm(base, mcp_dir, workspace)`:

- If `self.subagents` is non-empty **and** `caps.subagents`:
  1. For each name, `resolve_subagent(workspace, name)`.
  2. Convert each resolved def → a `--agents` JSON entry:
     `{ <name>: { "prompt": <body>, …frontmatter minus `name`… } }`, normalizing
     `tools` (a comma-separated string *or* a YAML list) to a JSON array.
  3. Collect into one JSON object and append `"--agents"`, `<json>` to `runtime.args`.
  4. **Unknown names** (resolve → None): drop from the payload and push a warning.
  5. If, after resolution, the payload is empty: inject nothing.
- If `self.subagents` is non-empty but `!caps.subagents` (non-claude runtime): inject
  nothing, push a warning (mirrors the MCP-gear "claude only" warning).

`arm`'s signature gains `workspace: &Path` (needed to resolve project/bundled
sources); callers already have the workspace.

**Arg transport:** `arm` appends the JSON as a single `Vec<String>` element. The
host spawn path must pass argv **without shell re-parsing** (or escape it). The
plan MUST verify `host::spawn_agent` transports a multi-word/JSON arg intact and
add a test; if the host builds a shell string, escape the arg there.

## 9. Join briefing

`Loadout::briefing()` gains a subagents line when equipped (mirrors the gear line):

```
Subagents — specialists you can dispatch for sub-tasks: code-architect, web-researcher
```

So the agent is aware of what it can delegate to. The briefing already fires only
when perks/gear/subagents are non-empty.

## 10. CLI verbs (`LoadoutCommand`, mirroring gear)

```
drover loadout subagent-add <class> <name>   # equip a subagent
drover loadout subagent-rm  <class> <name>   # unequip
drover loadout subagents                     # list names available to equip
```

`drover loadout show <class>` adds a **Subagents** section (like Perks/Gear).
`drover loadout list` one-line summary adds a `subs N` count. `subagent-add`
validates the name is in `available_subagents` (warn if not, but still allow, so a
not-yet-created name can be pre-equipped — matches gear's permissive add).

## 11. Dash armory (full parity)

In `src/tui/armory.rs`: add `Row::Subagent(usize)` and `Row::AddSubagent` to the
row model (rendered between Gear and the perk/gear add rows, following the existing
layout), plus an `add_subagent(&mut self)` that cycles `available_subagents` not yet
equipped (mirrors `add_gear`). Removing a `Subagent(i)` row unequips it. The palette
loadout summary line (`src/tui/palette.rs`) adds a `subs {}` count next to
`perks`/`gear`.

## 12. Requirements (tagged)

**Functional**
- **SUB-F01** `Loadout.subagents: Vec<String>` with `#[serde(default)]`, serialized in the loadout YAML.
- **SUB-F02** `available_subagents(workspace)` unions project + user + bundled subagent names, deduped (highest-precedence source kept), sorted.
- **SUB-F03** `resolve_subagent(workspace, name)` returns the def from the highest-precedence source (project > user > bundled), or None.
- **SUB-F04** `Loadout::new`/`init_defaults` seed role-respecting per-class defaults (orchestrator→code-architect, researcher→web-researcher, others empty).
- **SUB-F05** `arm` builds `--agents <json>` for the claude runtime from resolved defs (frontmatter→entry, body→`prompt`, `tools` normalized to an array).
- **SUB-F06** Unknown selected names are dropped from the payload with a warning; a non-claude runtime skips injection with a warning.
- **SUB-F07** `briefing()` includes a "Subagents — …" line listing equipped subagents.
- **SUB-F08** CLI: `loadout subagent-add`, `loadout subagent-rm`, `loadout subagents`; `loadout show`/`list` display subagents.
- **SUB-F09** Dash armory: Subagent + AddSubagent rows (add/cycle/remove); palette summary shows a `subs` count.
- **SUB-F10** Bundled `assets/subagents/code-architect.md` and `web-researcher.md` ship, read-only-toolset.
- **SUB-F11** `CliCaps.subagents: bool`, true only for `claude`.

**Non-functional**
- **SUB-N01** claude-only; other runtimes never get a `--agents` flag (skip + warn).
- **SUB-N02** No writes to any agent's working tree / `.claude/agents/` — delivery is inline `--agents` JSON only (isolation invariant preserved).
- **SUB-N03** Unknown/unresolvable names never break a spawn (warn + skip, like MCP gear).
- **SUB-N04** Backward compatible: a loadout YAML without `subagents` loads as empty; existing loadouts unaffected.
- **SUB-N05** The generated `--agents` value is valid JSON and faithfully carries frontmatter fields (`description`, `prompt`, `tools`, `model`, plus any others passed through).
- **SUB-N06** The `--agents` JSON arg survives the host spawn path intact (argv, not shell-reparsed; escaped if necessary) — verified by test.

## 13. Test matrix

- **T-01** default-off / backward compat: YAML without `subagents` → empty; `MainConfig`/loadout round-trips unchanged (SUB-F01, SUB-N04).
- **T-02** `available_subagents` merges the three sources and de-dups by precedence (SUB-F02, SUB-F03).
- **T-03** `resolve_subagent` returns the project def over user over bundled for a shared name (SUB-F03).
- **T-04** per-class defaults exactly match §6 (SUB-F04).
- **T-05** `arm` on claude with two resolved subagents appends `--agents` whose JSON has both names, each with `prompt` = body and normalized `tools` (SUB-F05).
- **T-06** `arm` on a non-claude runtime with subagents set injects no `--agents` and warns (SUB-F06, SUB-N01).
- **T-07** `arm` with an unknown name drops it + warns; a fully-unknown list injects nothing (SUB-F06, SUB-N03).
- **T-08** `briefing()` lists equipped subagents; empty when none (SUB-F07).
- **T-09** CLI `subagent-add`/`subagent-rm` round-trip mutates the YAML; `subagents` lists availability (SUB-F08).
- **T-10** `CliCaps.subagents` is true for claude, false for the rest of KNOWN_RUNTIMES (SUB-F11).
- **T-11** bundled `.md` files parse and convert to valid `--agents` JSON entries (SUB-F10, SUB-N05).
- **T-12** the `--agents` JSON arg passes through `host::spawn_agent`'s arg transport intact (SUB-N06).
- **T-13** armory add/remove of a Subagent row mutates the edited loadout (SUB-F09) — where the armory is unit-testable; otherwise a targeted `rows()`/`add_subagent` test.

## 14. Traceability

Every SUB-Fxx/SUB-Nxx maps to at least one T-xx above. §4–§11 each realize a
contiguous slice of requirements: §4 SUB-F01/N04; §5 SUB-F02/F03; §6 SUB-F04; §7
SUB-F10; §8 SUB-F05/F06/F11/N01/N02/N06; §9 SUB-F07; §10 SUB-F08; §11 SUB-F09.

## 15. Risks & open items (to settle in the plan)

- **Arg transport (SUB-N06):** confirm how `host::spawn_agent` (herdr + tmux paths)
  passes `runtime.args` — argv vs. a shell string. A JSON arg with quotes/braces/
  spaces must not be re-split or shell-interpolated. This is the single highest-risk
  implementation detail; the plan front-loads a test for it.
- **`tools` normalization:** frontmatter `tools` may be a comma-separated string or a
  YAML list; normalize to a JSON array. Pass through unrecognized frontmatter fields
  verbatim (forward compatibility with new Claude Code fields).
- **Bundled asset resolution:** locate `assets/subagents/` the same way
  `assets/personas/` is located today (relative to the binary/repo) — reuse that
  helper, don't invent a second lookup.
- **Trust:** a user's own subagent may carry broad `tools`/`permissionMode`; drover
  passes frontmatter through faithfully (same trust model as their MCP gear). Not a
  new risk; noted for awareness.
- **cmd_loadout complexity:** `cmd_loadout` is already a complexity hotspot (cc 71);
  add the three subagent verbs as small handlers and, if it grows unwieldy, factor
  the add/rm pattern shared with gear into a helper.
