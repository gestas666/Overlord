> **Status:** Approved-for-planning · **Date:** 2026-07-19 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `docs/superpowers/specs/2026-07-19-p3b-flow-graph-hud-design.md` (P3b HUD, shipped v0.6.0 @ `6f91504`)
> **Successor:** P3d (audio announcer + persona polish) → P4 (herdr ecosystem)
> **Visual source of truth:** `gui/design/deck.html` (Albert-approved animated mockup — the Command Deck, both modes + action rails + confirm modals + loadout editor). Where the mockup's *command-label strings* disagree with §4/§10 (it was authored before this code-grounded review), the **spec is authoritative on behavior/commands and the mockup on visual design**; the mockup's command labels get a follow-up honesty pass (§13).

# P3c — Command Deck — Design

## 1. Context

P3a/P3b shipped a **read-only, gamified** three-view Tauri app over one drover workspace: the **Arena**
(hero-select), the **Armory** (loadout character-sheet), and the **HUD** (live flow-graph command console).
The live pipeline is settled and one-directional: `watcher.rs` polls `PRAGMA data_version` @25ms (1s
failsafe), reloads the `Snapshot` read-model, and pushes a fully-derived `ArenaDto` on the `snapshot` IPC
channel plus a tail of `FeedItemDto` on `events`. The webview is a dumb renderer; every displayed value is
pinned to real data by Rust tests. The store is opened `Store::open_read_only` (`PRAGMA query_only=ON`);
there is **no write path into the domain DB** — the only existing "write" is a GUI-local `prefs.json`
(`set_selected_hero`). The IPC surface is exactly four commands (`list_recents`, `open_workspace`,
`persona_image`, `set_selected_hero`), all read-only against `.drover/herd.db`.

P3c makes the GUI **act**. It adds the **Command Deck** — the fourth view (tab 4 / key `4`) and the surface
the original P3 vision called "2/4/6/8 pane grids + pane→role→loadout wiring + herd actions." The deck has
two modes: **Compose** (build a squad in a configurable grid, assign roles + loadouts, and **DEPLOY** it as
a running herd) and **Command** (issue live herd actions on a running herd). P3c also settles the
architectural decision deliberately deferred to this slice: **how the GUI performs a write** (§3 D3).

The whole GUI already frames drover in action-RPG terms (real product vocabulary): agents are
classes/heroes; a loadout is the build you **equip** (runtime · model · doctrine · perks · gear · subagents);
agents **deploy**, **respawn**, run in **isolated worktrees**; the Overlord is the sole integrator. The deck
keeps that language — gamified action labels that map **1:1** to real `drover` verbs (or, for config
authoring, to the crate's own writers — §3 D3).

Grounding for this slice: `docs/research/p3-gui-context-map-2026-07-18.md`, plus a four-reader grounding pass
over the current GUI IPC surface, the full `drover` CLI verb set, the loadout/team/armory wiring, and the
action-pathway realities — and a three-lens adversarial review of the first draft of this spec against real
source (which corrected the write-pathway shape, the CLI verb set, and several spec↔mockup disagreements).

## 2. Goals & non-goals

**Goals (priority order):**
1. A fourth **Command Deck** view (tab 4 / key `4`) with a **configurable 2/4/6/8 grid** and two modes
   (Compose / Command), consistent with the shipped Arena/Armory/HUD chrome.
2. **Compose mode** — build a squad by filling bay slots with a role + optional per-pane runtime + the
   inherited per-class loadout, name it, set an OBJECTIVE + PLAN/CREATE mode, and **DEPLOY** a real herd.
3. **Command mode** — a live grid of agent cards, each with an action rail, plus a herd-wide mission-control
   bar; every action maps 1:1 to a real `drover` verb.
4. A live **loadout editor** (the "RE-ARM" surface, also reachable from the Armory) — the six editable
   fields with `cli_caps` gating and apply-on-next-spawn semantics.
5. A **write pathway** (§3 D3) that inherits every drover invariant with zero drift and never opens a
   writable DB handle in the observer process.
6. **Absolute data honesty** (carried from P3a/P3b): every displayed value derives from real data; gamified
   labels are cosmetic aliases and surface the underlying command.

**Non-goals (YAGNI — deferred or out of scope):**
- **Embedded terminals / PTY hosting.** A pane is an agent **card**; herdr owns the real terminals. No
  xterm.js, no third `PaneHost`. Raw-output "attach" is a future herdr handoff, not this slice.
- **Agent-identity and integration verbs.** The GUI never runs `send` (as an agent), `receive`, or
  `task claim/done/pass/fail`. Those are session-token-gated agent operations and code-integration decisions
  reserved to the orchestrator (worktree-isolation + sole-integrator doctrine). The deck drives only the
  token-free **supervisor** verb set (§3 D9).
- **Multi-workspace mission control.** One workspace at a time (P3a decision, unchanged).
- **Audio announcer / persona voice.** P3d.
- **New review/approval gates.** drover herds run to completion by doctrine; the deck adds no gates.
- **General team/loadout-file text editing.** The deck writes team & loadout files via the compose/loadout
  surfaces; hand-editing arbitrary YAML in the GUI is out of scope.

**Delivery sequencing (for the plan, not a scope change):** this slice is large (three layers). The
implementation plan **should** phase it with explicit review checkpoints — (A) drover-crate foundation
(`respawn` verb, `up --fresh` roster fix, `teams::save_team`, pub respawn wrapper) + the Tauri write pathway
(runner + binary resolver + config writers + option-source read helpers) → (B) Command mode → (C)
Compose/DEPLOY → (D) the shared loadout editor — rather than one unbroken pass.

## 3. Locked decisions (Albert-approved — do NOT relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| **D1** | **Full command deck**: compose → DEPLOY → command live. The GUI becomes a real launcher + controller, not a viewer. | Realizes the original P3 vision; maps cleanly onto the established MOBA pre-game→in-game loop. |
| **D2** | A pane = an **agent card**; herdr owns the terminals. No embedded PTYs / no third `PaneHost`. | Keeps the GUI a pure DB observer + actor; avoids duplicating herdr (context map #7). |
| **D3** | **Hybrid write pathway, precisely:** reads stay **in-proc** (the 25ms `data_version` watcher can't be a subprocess). **Herd/DB-affecting writes shell out** to `drover <verb>` (nudge, goal set/done, plan, create, prompt, task requeue, task cancel, leave, respawn, up, up --fresh). **Config-file authoring** (team files, loadout files) uses the crate's **own writers in-proc** (`teams::save_team`, `loadout::save`) — these touch **no DB**, so N01 (never open a writable DB handle) holds, and they are the *same* functions the CLI uses (zero drift, validation inherited). | Shelling herd actions inherits all DB invariants + CLI validation with zero drift and keeps the observer from opening a writable DB handle. Forcing config authoring through the CLI instead would collide with the existing `team <name>` verb and require fragile multi-command loadout diffs; calling the canonical crate writers in-proc is atomic, validated, and drift-free. In-proc *DB* writes remain rejected (would re-introduce a writable/migrating handle). |
| **D4** | **DEPLOY = write a named team file + launch it**: write the composed squad to `.drover/teams/<name>.yaml` via `teams::save_team` (in-proc), then shell `drover up --team <name>`, then shell `drover plan "<objective>"` or `drover create "<objective>"` per the toggle. | Reuses all of `up` (worktrees, briefing, host); composed squads persist as reusable, CLI-usable named teams; `plan`/`create` set the goal + brief the orchestrator in the chosen mode (there is no `up --plan-mode` flag). |
| **D5** | **Loadout editing = per-class, apply-on-next-spawn** (baseline, in-proc `loadout::save`) **plus** a guarded **RE-ARM NOW** powered by a **new `drover respawn`** verb (per-agent or `--class`). | Matches drover doctrine (armory is apply-on-next-spawn). drover has no manual restart today (respawn is automatic-only, private `Herder::respawn`); the new verb doubles as the general "restart a stuck agent"/"re-arm a class" commander action and is reusable from the CLI. |
| **D6** | **Confirm only irreversible actions.** Text-taking actions open a small text-entry affordance, then fire; irreversible ones open a confirm modal naming the exact consequence + real command; DEPLOY is gated by the launch-manifest review (not a modal). | Game-feel: quick actions are instant; "forfeit" asks first. Confirm-everything nags; confirm-nothing risks a one-misclick herd nuke. |
| **D7** | The Command Deck is a **new 4th view** (key `4`); the **Armory (view 2) gains the loadout editor** (its ghosted `ReArmCTA` goes live). Arena and HUD are otherwise untouched. | The configurable 2/4/6/8 compose+command grid is genuinely distinct from the HUD's auto-laid flow-graph; a clean, templated nav seam. |
| **D8** | **drover-crate changes (additive, also useful from the CLI):** (1) a new **`drover respawn <agent>` / `drover respawn --class <class>`** verb; (2) **`drover up --fresh` prefers `META_TEAM`** (the roster that actually launched) over `config.team` when no `--team` is given, so fresh-restart restarts the *running* herd; (3) expose a **`teams::save_team`** crate writer and a **public respawn wrapper** on `Herder`. **No `task create --json`** (dropped — see below) and **no `team save`/`loadout apply` CLI verbs** (config authoring is in-proc, D3). | Small, backward-compatible, code-grounded. `task create` is session-token-gated and never issued by the GUI (tasks are created by the orchestrator via `prompt`/`plan`/`create`), so `--json` had no GUI consumer. Config-file CLI verbs are unnecessary and would collide with `team <name>`. |
| **D9** | The GUI's **shell-out allow-list** is exactly the token-free supervisor verbs: `goal set`, `goal done`, `plan`, `create`, `prompt`, `nudge`, `respawn`, `task requeue`, `task cancel`, `leave`, `up`, `up --fresh`. **Never** `send`/`receive`/`task claim/done/pass/fail` (session-token-gated agent-identity + integration ops). Config authoring (`teams::save_team`, `loadout::save`) is in-proc and outside the shell-out allow-list. | The human-through-GUI is the drover/supervisor (`SUPERVISOR_ID="drover"`), not an agent. Keeps the single-owner token clean and doctrine intact. (`goal done` was missing from the first draft — corrected here.) |
| **D10** | **Version → v0.7.0.** Requirement prefix → **`DECK-`** (F## functional / N## non-functional). | P3a v0.5.0 → P3b v0.6.0 → P3c v0.7.0; per-slice prefix like `HUD-`. |
| **D11** | **All text always fits its box** — graceful truncation/ellipsis, zero overflow, zero clipping — at 1440×900 and when the window degrades narrower. | Albert's explicit approval condition; overflowing text is a top AI-UI slop tell. |

## 4. Requirements

Each is testable and traced to a `T-##` in §11.

### Functional

- **DECK-F01** — The app **shall** render a fourth view, **Command Deck**, selectable by TopNav tab 4 and key
  `4`, with two modes (**Command**, **Compose**) toggled by an in-view control and key `C`. The **default
  mode depends on herd liveness**: an idle/empty herd opens in **Compose**; a live herd opens in **Command**.
- **DECK-F02** — In **Command** mode the deck **shall** render a **2/4/6/8 grid** of agent cards derived from
  the `ArenaDto` roster (persona art via `persona_image`; class emblem + signature color; name; level + XP;
  **model tier** APEX/ELITE/SCOUT; state DEPLOYED/HOLDING/DOWN; unread pip; active task; branch). A grid-size
  selector **shall** set the visible-bay count. When the roster **overflows** the selected size, ordering
  **shall** be **attention-first** (DOWN/HOLDING/unread before healthy) and one bay cell **shall** be an
  **OFF-DECK** tile summarizing the hidden units; when the roster **fits**, cards render in bay order and the
  spare cell **shall** be an **OPEN-BAY** tile routing to Compose. If the roster exceeds the max grid (8),
  the OFF-DECK tile **shall** open a scrollable overflow list (never a "show all" that still hides units).
  With **zero agents**, Command mode **shall** render an empty-state prompting Compose.
- **DECK-F03** — Each Command-mode card **shall** expose an **action rail** whose controls map to real
  actions and display the underlying command, **gated per agent-state**:
  - **RALLY** → `nudge <agent> "<message>"` (a default nudge message; disabled for DOWN units) — reversible.
  - **RE-ARM** → *opens the loadout editor* for the agent's class (reversible navigation; **not** a respawn).
  - **REQUEUE** → `task requeue <task_id>` — enabled only with an applicable active task — reversible.
  - **ABORT** → `task cancel <task_id>` — enabled only with an active task, hidden for DOWN — irreversible.
  - **RECALL** → `leave <agent>` — irreversible.
- **DECK-F04** — A herd-wide **mission-control bar** **shall** provide, each with an explicit **text-entry
  affordance** (inline input or mini-dialog) for its argument:
  - **REDIRECT** → `goal set "<text>"`; **PROMPT** → `prompt "<text>"` (always targets the orchestrator — no
    agent arg); the **PLAN/CREATE** toggle → `plan "<goal>"` / `create "<goal>"`; **COMPLETE** →
    `goal done "<summary>"` (default summary = the current objective).
  Mission-control actions **shall** be disabled with a reason when **no orchestrator/herd is running**.
- **DECK-F05** — **Reversible** actions (RALLY, REQUEUE, REDIRECT, PROMPT, PLAN/CREATE) fire after their
  (possibly empty) text entry with no confirm. **Irreversible** actions (ABORT, RECALL, COMPLETE,
  FRESH RESTART, RE-ARM NOW) **shall** open a confirm modal that names the exact, data-honest consequence and
  shows the real command, with STAND DOWN / AUTHORIZE. **DEPLOY** is gated by the launch-manifest review
  (§DECK-F07), not a confirm modal.
- **DECK-F06** — In **Compose** mode the deck **shall** render a Squad Builder: a 2/4/6/8 grid of fillable
  bay slots (empty = angular dashed "ADD UNIT" frame). Each filled slot **shall** carry a **role** (from
  `roles::list_roles` — 5 builtin + any custom), an optional **per-pane runtime override**
  (`TeamAgent.runtime`), and a summary of the **inherited per-class loadout** reflecting live `cli_caps`
  gating (e.g. "gear off (codex) · no summons"). **Custom roles** (outside the 5 builtin) **shall** render
  with a deterministic fallback (hash-derived signature color + a generic emblem) everywhere a role is shown
  (slot, picker, command card), so a custom role is never blank.
- **DECK-F07** — Compose mode **shall** provide a **squad NAME** input (with a proposed default), an
  **OBJECTIVE** input, and a **PLAN/CREATE** mode toggle, plus a **launch manifest** summarizing the squad
  (units queued · open bays · runtime overrides · target team name). **DEPLOY** **shall**: (1) if
  `.drover/teams/<name>.yaml` already exists, warn/confirm the overwrite; (2) write the composed squad via
  `teams::save_team` (in-proc); (3) shell `drover up --team <name>`; (4) shell `drover plan "<objective>"`
  or `drover create "<objective>"` per the toggle. Each step's failure **shall** be surfaced and named
  (partial-failure: a written team file persists and DEPLOY may be retried).
- **DECK-F08** — A **loadout editor** ("RE-ARM" surface), reachable from a card and from the Armory,
  **shall** edit the six real loadout fields — **runtime, model, doctrine, perks, gear, subagents** — with
  option sources matching the TUI armory (`installed_runtimes`, `MODEL_PRESETS`, `roles::list_roles`,
  `available_mcp_servers`, `available_subagents`). It **shall** apply `cli_caps` gating: **gear** and
  **subagents** greyed with a reason on non-claude runtimes, and the **model-tier** control disabled with a
  reason when `cli_caps(runtime).model_flag` is `None` (e.g. `droid`). Save **shall** persist the whole
  loadout atomically via `loadout::save` to `.drover/loadouts/<class>.yml` (an immediate file write), with an
  honest **"⚡ SAVED — applies on next spawn"** confirmation. The editor **shall** state its **class scope**
  explicitly (editing a class affects all agents of that class), and offer a guarded **RE-ARM NOW** →
  `respawn <agent>` (from an agent card) or `respawn --class <class>` (from a class/compose context).
- **DECK-F09** — Command mode **shall** keep a session **Order Ledger** recording each issued order
  (timestamp, verb, target, real command, and success/failure outcome), including multi-step orders (DEPLOY).
- **DECK-F10** — drover **shall** gain, usable independently of the GUI: (1) `drover respawn <agent>` and
  `drover respawn --class <class>` (archive the target's registration(s) + spawn fresh pane(s) armed with the
  current loadout, via a public wrapper over `Herder::respawn` using `observer_host` + a store role lookup);
  (2) `drover up --fresh` **prefers `META_TEAM`** over `config.team` when no `--team` is given.

### Non-functional

- **DECK-N01** — Reads **must** stay in-proc (watcher pipeline unchanged). Herd/DB-affecting **writes must**
  shell out to `drover`; **config-file authoring** (team/loadout) **must** use the crate's own writers
  in-proc. The GUI process **must not** open a writable or schema-migrating **DB** handle (`Store::open`).
- **DECK-N02** — The GUI **must not** perform any session-token-gated agent verb (`send`/`receive`/
  `task claim/done/pass/fail`). Worktree isolation and orchestrator-sole-integrator **must** remain intact —
  the deck never integrates code or touches a worktree.
- **DECK-N03** — Data honesty is absolute: every displayed value **must** derive from real data; a gamified
  label **must** map to exactly one real command and surface it. Consequence readouts **must** be arithmetically
  correct against defined buckets: **live = DEPLOYED + HOLDING**, **down = DOWN**; **in-flight tasks =
  queued + claimed + review**. The FRESH RESTART modal **must** name the exact team being respawned and
  phrase down units honestly ("closes N live panes; M down already stopped; respawns all K units of `<team>`").
- **DECK-N04** — Quick verbs (nudge, goal set/done, prompt, plan, create, task requeue/cancel, leave) are
  **fire-then-observe**: after a successful shell-out the UI **must** rely on the live watcher to reflect the
  result (no optimistic domain mutation in the store). **Long-running writes** (`up`, DEPLOY, `respawn`) —
  which can block for tens of seconds to minutes (per-agent rejoin/ready waits) — **must** be supervised
  asynchronously with a pending/progress state; the Command-mode transition **must** be driven by the watcher
  observing agents appear, decoupled from the child's exit, whose result is still captured for the Order
  Ledger.
- **DECK-N05** — **All text must fit its container** — graceful truncation/ellipsis, no overflow, no
  clipping — at 1440×900 and when the window degrades narrower (D11).
- **DECK-N06** — The GUI **must** locate the `drover` binary robustly (configured path → PATH → bundled
  sidecar) and, if it cannot, **must** surface a clear, actionable error rather than failing silently.
- **DECK-N07** — Write failures **must** be surfaced honestly: a nonzero exit / stderr from `drover`
  **must** produce a user-visible error (toast + Order-Ledger failure entry); in-proc config-writer errors
  **must** likewise surface. No silent no-ops.
- **DECK-N08** — The deck **must** honor `prefers-reduced-motion` and meet the shipped accessibility floor
  (visible keyboard focus, WCAG-AA text contrast, labeled form controls).
- **DECK-N09** — `cli_caps` gating (compose slot summary + loadout editor) **must** read `loadout::cli_caps`
  rather than re-encoding the table, and **must** grey non-applicable options with a reason (MCP gear +
  subagents claude-only; model control off when `model_flag` is `None`), never silently drop them.

## 5. Use cases (black-box)

1. **Compose & deploy a squad.** Operator opens the deck on an idle herd → defaults to **Compose**. Picks a
   4-bay grid, fills bays with orchestrator + 2 workers + reviewer, overrides worker-2's runtime to `codex`
   (slot summary shows "gear off · no summons"), names the squad (proposed default accepted), types an
   OBJECTIVE, leaves mode CREATE, DEPLOYs. The deck writes `.drover/teams/<name>.yaml`, shells
   `drover up --team <name>`, then `drover create "<objective>"`; a pending state shows launch progress; the
   watcher observes agents appear and the deck flips to Command mode.
2. **Rally a stalled worker.** worker-2 is HOLDING. Operator clicks RALLY → `drover nudge worker-2 "<default>"`;
   the Order Ledger records it; the card returns to DEPLOYED next tick. No confirm.
3. **Abort a task.** Operator clicks ABORT on coder-1's active task → confirm "ABORT cancels task `<id>`
   permanently" → AUTHORIZE → `drover task cancel <id>`; the board reflects it next tick.
4. **Re-arm a class and restart an agent.** RE-ARM on reviewer-1's card opens the loadout editor (titled
   "reviewer class — affects all reviewers"); operator adds an MCP gear (allowed — claude), removes a perk,
   SAVEs (in-proc `loadout::save`; banner "applies on next spawn"). Operator clicks **RE-ARM NOW** → confirm
   "restarts reviewer-1 (may interrupt in-flight work)" → `drover respawn reviewer-1`.
5. **Fresh restart.** FRESH RESTART → modal "Closes N live panes (M down already stopped) and respawns all K
   units of `<team>` — cannot be undone" → AUTHORIZE → `drover up --fresh` (respawns the running roster via
   META_TEAM).
6. **Redirect the mission.** REDIRECT opens a text input; operator types a new goal → `drover goal set "…"`.
7. **Binary missing / herd down.** With `drover` unresolved, any action surfaces "Couldn't find the `drover`
   CLI — set its path in settings or add it to PATH" and writes no partial state. With no orchestrator
   running, mission-control verbs are disabled with a reason.

## 6. Architecture & data flow

Reads unchanged. Writes split by target: **herd/DB actions shell out**; **config files write in-proc**.

```
        ┌──────────────────────── drover-gui process (observer) ──────────────────────────┐
 READ   │  watcher.rs (RO conn, query_only) ─25ms data_version─▶ Snapshot ─▶ ArenaDto ┐    │
 (in-   │       └─▶ FeedItemDto tail ─────────────── emit "snapshot"/"events" ────────┼─▶  │ webview
 proc)  │                                                     (unchanged pipeline)     │    │ (Deck UI)
        │                                                                              │    │
 WRITE  │  herd/DB action ─ invoke("herd_action",{verb,args}) ─▶ #[command]            │    │
 (shell │       resolve drover bin (N06) ─▶ spawn `drover <verb> …` (argv array, N-safe)│   │
 -out)  │       quick verb: await, parse ok/err ─▶ Ledger+toast (fire-then-observe)    │    │
        │       up/deploy/respawn: async supervise + progress; exit ─▶ Ledger (N04/N07)│    │
        │                                                                              │    │
 CONFIG │  team/loadout write ─ invoke("save_team"/"save_loadout") ─▶ #[command]       │    │
 (in-   │       teams::save_team / loadout::save  (crate writers, NO DB handle)        │    │
 proc)  │       ok/err ─▶ Ledger+toast                                                 │    │
        │  option sources ─ list_roles / installed_runtimes / MODEL_PRESETS /          │    │
        │       available_mcp_servers / available_subagents  (pub crate reads)         │    │
        └──────────────────────────────────────────────────────────────────────────────────┘
                    │ herd actions write rows / provision worktrees / spawn panes
                    ▼
             .drover/herd.db ──(next data_version tick)──▶ reflected in READ path
             .drover/teams/*.yaml · .drover/loadouts/*.yml ──(read at next spawn/compose)
```

- **New backend (`gui/src-tauri`):** `herd_action(verb, args)` (allow-listed supervisor-verb runner, argv
  array, async for long verbs), `deploy_squad(name, roster, objective, mode)` (in-proc `save_team` → shell
  `up --team` → shell `plan`/`create`), `save_team`/`save_loadout` (in-proc crate writers), and read helpers
  wrapping the pub option-source fns. A `drover` binary resolver. `watcher.rs`/`dto.rs`/`appstate.rs`
  unchanged except any additive option-source/DTO field (tier + signature color — §7).
- **New CLI (drover crate):** `respawn <agent> | --class <class>`; `up --fresh` META_TEAM preference; pub
  `teams::save_team` + a public respawn wrapper over `Herder::respawn` (§12).
- **Frontend (`gui/ui`):** `views/Deck.tsx` + `SquadGrid`/`BayCard`/`ComposeSlot`/`ActionRail`/
  `MissionControlBar`/`TextEntry`/`ConfirmModal`/`OrderLedger`/`LoadoutEditor`, `lib/actions.ts` (label→verb
  map), additive `api.ts` wrappers + store state (deck mode/selection/ledger/pending). The store gains **no**
  domain-mutation reducers (N04).

## 7. Data mapping

| UI element | Source |
|---|---|
| Command card | `AgentCardDto` (state/level/xp/missions/branch/active-task/unread) + `persona_image`; **model tier** from the class loadout model (via `LoadoutDto`); **signature color** per-class from role palette, with per-agent variation for same-class agents (hash of id) — both added to the DTO/mapping so the webview stays logic-free |
| Compose slot | `TeamAgent { id, role, runtime }` (composed client-side; role from `list_roles`, custom-role fallback per F06) |
| Slot summary + editor gating | `LoadoutDto`/`Loadout` fields + `cli_caps(runtime)` (N09) |
| Loadout option sources | `installed_runtimes`, `MODEL_PRESETS`, `list_roles`, `available_mcp_servers` (`~/.claude.json`), `available_subagents` |
| DEPLOY | in-proc `teams::save_team(name, roster)` → shell `up --team <name>` → shell `plan`/`create "<objective>"` |
| Action rail / mission bar | label → real verb (D9 set) + arg (agent id / task id / text) |
| FRESH RESTART consequence | live=DEPLOYED+HOLDING, down=DOWN, team=running roster name (META_TEAM); is_alive for "closes N" |
| Order Ledger | client-side session record of issued writes + outcome |

## 8. Config & security

- **No new secrets.** The deck drives supervisor verbs requiring no session token; it never registers as an
  agent and never holds the single-owner token.
- **Binary resolution (N06):** configured GUI-prefs path → PATH → bundled sidecar; validated before use.
- **Argument safety:** `drover` is spawned with an **argv array** (no shell string interpolation); free text
  (objective, prompt, goal, summary, perks) is passed as discrete args.
- **Scope containment:** the runner accepts only the D9 allow-listed verbs; it cannot be coerced into
  `send`/`claim/done/pass/fail` or arbitrary subcommands (T-04).
- **Config writers** run in-proc against `.drover/teams|loadouts` only; they open **no** DB handle (N01).

## 9. Durability & failure modes

- **Fire-then-observe (N04):** the durable state is `.drover/herd.db`, written by the child `drover` process
  under its own `ImmediateTx` invariants; the GUI never optimistically mutates. Missed/slow ticks self-heal
  within the 1s failsafe.
- **Long-running writes (N04):** `up`/DEPLOY/`respawn` block for tens of seconds–minutes (per-agent
  ready/rejoin waits, herd.rs); the GUI supervises them async with a pending state, flips modes on watcher
  observation, and records the eventual exit in the Ledger.
- **DEPLOY partial failure (F07):** team-file write, `up`, and `plan`/`create` fail independently; the error
  names the failed step. A written team file persists (recoverable — retry DEPLOY or launch from CLI).
- **RE-ARM NOW / respawn:** confirm-gated because it archives the registration and restarts the pane —
  in-flight uncommitted pane work may be lost; the modal says so.
- **FRESH RESTART honesty (N03):** the modal names the exact team (META_TEAM) and distinguishes live panes
  (closed) from already-down units (not "killed").
- **Binary missing / config-write error (N06/N07):** every action becomes a no-op with a clear error; the
  read path keeps working, so the GUI degrades to read-only rather than breaking.
- **Redundant dash pane:** `drover up` spawns a `drover dash` TUI pane unless one is alive; a GUI-driven
  DEPLOY therefore spawns a TUI dashboard the operator didn't ask for. **v0.7.0 accepts this** (harmless;
  closable); a `up --no-dash` suppress flag is backlog (§13).

## 10. CLI surface (new/changed — additive, backward-compatible)

- **`drover respawn <agent>`** and **`drover respawn --class <class>`** — archive the target agent's (or all
  live agents of the class's) registration and spawn fresh pane(s) armed with the current loadout. Built on a
  public wrapper over `Herder::respawn` (private today), constructing a `Herder` with `observer_host(workspace)`
  and looking up each agent's role from the store (`get_agent`) since only the id/class is supplied. Errors on
  unknown agent/class or when no pane host is available. `--class` respawns each matching live agent and
  reports per-agent success/failure (partial-failure tolerant).
- **`drover up --fresh`** — when **no `--team`** is given, prefer **`META_TEAM`** (the roster that actually
  launched, from `meta`) over `config.team`, so a fresh restart relaunches the *running* herd, not the
  configured default.
- **No new config-authoring CLI verbs** (D3): `teams::save_team` and `loadout::save` are invoked in-proc by
  the GUI backend. `teams::save_team` validates each role by membership in `roles::list_roles(workspace)`
  (after `canonical_role` normalization — `canonical_role` only remaps aliases and never rejects) and
  populates per-pane `Runtime.args` sensibly (empty for non-claude overrides; not claude's
  `--dangerously-skip-permissions`).
- **Dropped:** `task create --json` (the GUI never creates tasks — they arise via the orchestrator through
  `prompt`/`plan`/`create`; and `task create` is session-token-gated, forbidden to the GUI by N02).

## 11. Testing strategy & traceability

Frontend TDD runner = Vitest; Rust for the new verbs/writers; final joined gate = `./gate.sh`
(cargo test + clippy `-D warnings` + fmt + Vitest + `vite build`) + a live in-browser smoke.

| Test | Kind | Covers |
|---|---|---|
| T-01 `teams::save_team` round-trips a composed roster; **rejects a role not in `list_roles`**; non-claude override gets non-claude args | unit (rust) | DECK-F07, D3, D8, §10 |
| T-02 `respawn <agent>` archives + respawns via the public wrapper (role looked up, host via `observer_host`); `respawn --class` handles each live agent + partial failure; errors on unknown target | unit (rust) | DECK-F08, F10, D5 |
| T-03 `up --fresh` with no `--team` selects `META_TEAM` (running roster), not `config.team` | unit (rust) | DECK-F10, N03, D8 |
| T-04 the shell-out runner allow-list **includes `goal done`** and **rejects** agent verbs (`send`/`claim`/`done`/`pass`/`fail`) | unit (rust) | DECK-N02, D9 |
| T-05 binary resolver: configured → PATH → sidecar; missing → typed error | unit (rust) | DECK-N06 |
| T-06 herd_action surfaces nonzero-exit/stderr as an error; in-proc config-writer error surfaces too | unit (rust) | DECK-N07 |
| T-07 Deck routes as view 4 (tab + key `4`); mode toggle + key `C`; **default mode follows herd liveness** | vitest | DECK-F01 |
| T-08 Command grid at 2/4/6/8; attention-first **only on overflow**; OFF-DECK tile consumes one cell; OPEN-BAY tile when it fits; roster>8 scrollable overflow; empty-state at zero agents | vitest | DECK-F02, N03 |
| T-09 action rail maps each control to the correct command; RALLY carries a default message + disabled on DOWN; ABORT hidden on DOWN; REQUEUE/ABORT gated on active task; **RE-ARM opens the editor (no respawn/confirm)** | vitest | DECK-F03, F05, N03 |
| T-10 mission-control: each verb opens a text-entry then fires the right command; PROMPT targets orchestrator (no agent arg); COMPLETE defaults summary to the objective; disabled when no orchestrator | vitest | DECK-F04, N03 |
| T-11 irreversible actions (ABORT/RECALL/COMPLETE/FRESH/**RE-ARM NOW**) open a confirm modal; reversible fire without one; **FRESH consequence counts sum correctly** (live=DEPLOYED+HOLDING, down=DOWN) and name the team | vitest | DECK-F05, N03, N04 |
| T-12 compose slot: role from `list_roles`; runtime override; loadout summary with cli_caps gating; **custom-role fallback** color+emblem renders | vitest | DECK-F06, N09 |
| T-13 DEPLOY: squad-name field + proposed default + **overwrite warning**; manifest summary; issues in-proc save_team → `up --team` → `plan`/`create`; per-step failure named | vitest | DECK-F07, N07 |
| T-14 loadout editor: 6 fields + option sources; gear/subagents greyed off-claude; **model control disabled for droid** (`model_flag None`); atomic in-proc save + apply-banner; **class-scope stated** | vitest | DECK-F08, N09 |
| T-15 Order Ledger records issued orders + outcome, including multi-step DEPLOY | vitest | DECK-F09 |
| T-16 no domain-mutation reducer in the store; quick-verb results arrive via snapshot; long-verb pending state present | vitest | DECK-N01, N04 |
| T-17 text-fit: long objective/task/branch/agent/custom-role names truncate/ellipsize in cards, slots, rails, modal | vitest | DECK-N05, D11 |
| T-18 reduced-motion path + a11y (focus, labeled controls) | vitest | DECK-N08 |
| T-19 golden fixture extended for the tier/signature-color DTO fields; `golden_fixture_is_current` green | unit (rust) | DECK-N03, §7 |
| T-20 live in-browser smoke: compose→DEPLOY (test workspace), a quick action fires real `drover`, confirm modal, loadout gating, long-verb pending state — layout/text-fit jsdom can't see | smoke | DECK-F01–F09, N04, N05 |

## 12. Module layout

**drover crate (additive):**
- `src/teams.rs` — add `pub fn save_team(workspace, &TeamConfig)` (writer; validates roles via
  `list_roles` membership; sensible per-pane `Runtime.args`). No `save_team` exists today.
- `src/herd.rs` — add a **public** respawn wrapper over the private `Herder::respawn` (herd.rs:505; takes
  `agent_id` **and** `role`, needs `self.host`); the wrapper builds a `Herder` via `observer_host(workspace)`
  and resolves each agent's role from the store. Make `up --fresh` prefer `META_TEAM` when no `--team`.
- `src/main.rs` — add the `respawn <agent> | --class <class>` subcommand; wire `up --fresh` roster
  preference. (No `team save`/`loadout apply`/`task create --json` changes.)

**gui/src-tauri (additive):**
- `src/main.rs` — `herd_action` (allow-listed, async for long verbs), `deploy_squad`, `save_team`,
  `save_loadout` (in-proc crate writers), option-source read helpers, a `drover` binary resolver; register in
  `invoke_handler`. `watcher.rs`/`appstate.rs` unchanged; `dto.rs` gains tier + signature-color fields (§7).

**gui/ui (additive):**
- `src/views/Deck.tsx`; `src/components/{SquadGrid,BayCard,ComposeSlot,ActionRail,MissionControlBar,TextEntry,ConfirmModal,OrderLedger,LoadoutEditor}.tsx`;
  `src/lib/actions.ts`; additive `api.ts` wrappers + store state (deck mode/selection/ledger/pending).
- `src/App.tsx`/`components/TopNav.tsx`/`store.ts` — one-line view-4 wiring; Armory mounts the shared
  `LoadoutEditor`.

## 13. Open risks

- **Long-running `up`/`respawn`** dominate DEPLOY/re-arm latency (per-agent ready/rejoin waits, herd.rs);
  mitigated by N04's async supervision + pending UI. The plan must verify `up` under the **herdr** host
  returns/streams progress acceptably (it provisions worktrees + spawns panes).
- **`respawn` on a healthy agent/class** restarts working panes; mitigated by confirm-gating + honest
  "may interrupt in-flight work" copy. The wrapper reuses the supervisor's respawn path to avoid a 2nd code path.
- **`up --fresh` roster preference** changes existing behavior (config.team → META_TEAM when no `--team`);
  this is a correctness fix (fresh-restart should restart the *running* herd) but is a behavior change to a
  shipped verb — call it out in the CHANGELOG and cover with T-03.
- **Redundant `drover dash` pane on DEPLOY** (§9) — accepted for v0.7.0; `up --no-dash` is backlog.
- **Custom roles** (the exact class of bug that blocked P3b) — F06 fallback + T-12 pin it; the mockup must be
  updated to show a custom role in its follow-up honesty pass.
- **Mockup command-label honesty pass (follow-up):** `gui/design/deck.html` currently shows a few infeasible
  command strings (`goal set --mode …`, `prompt orchestrator`, a joined `&&` DEPLOY readback) and lacks a
  squad-name field, custom-role rendering, and the droid model-gating state. Its **visual design is
  approved**; these command-string + affordance touch-ups are a small follow-up so the visual source of truth
  matches §4/§10. (Non-blocking for planning.)
- **cli_caps drift** — the compose summary and editor read `loadout::cli_caps` directly (N09), never a copy.
