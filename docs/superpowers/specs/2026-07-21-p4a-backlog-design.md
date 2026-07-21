> **Status:** Approved-for-planning · **Date:** 2026-07-21 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `docs/superpowers/specs/2026-07-20-p3d-vox-announcer-design.md` (P3d VOX announcer, shipped v0.8.0 @ `3e65713`)
> **Successor:** P4b — the compiler (plan ingestion, clarification round, dependency graph, parallel scheduling, risk tiers, gated mode)
> **Grounding:** a code-grounded pass over the real feed pathway — `src/herd.rs` (`tick`, `set_goal_and_brief`, `brief_orchestrator`, `send_prompt_directive`, `momentum_pass`, `UpOptions`), `src/main.rs` (`cmd_clean`, `goal done`, `cmd_pending`, the `fs2` lock pattern @ `main.rs:954`), `src/store.rs` (schema, `send_message`, `pending_messages`, `require_active_agent`, meta helpers), `src/config.rs` (`MainConfig` stanzas), `src/teams.rs` / `src/loadout.rs` (the in-proc config-writer precedent), `src/init.rs` (workspace layout + `.gitignore`), `src/util.rs` (`short_task_id`).

# P4a — Backlog & Feed Pathway — Design

## 1. Context

P1–P3d built a herd that can be composed, deployed, watched, commanded and heard. What it cannot do
is **remember what you want done**. A mission's objective is a single string in `meta` (`store.goal()`),
typed at deploy time by `drover plan|create <goal>`, and it dies with the herd — `drover clean` deletes
`herd.db` outright (`main.rs:1720-1726`). Every piece of work Albert wants from the herd has to be
present in his head, and re-typed, at the exact moment the herd is free to take it.

P4's stated purpose, drawn out in the 2026-07-21 brainstorm, is to close that gap: **work that outlives
a mission.** Albert's own framing of the destination is larger than this slice — he hands the
orchestrator *a plan of any rigor*, the orchestrator *asks what it needs to*, then *synthesizes the plan
into an execution format that exploits parallel agents and tasks as far as the work genuinely allows,
without quality or reliability diminishing*. That compiler is **P4b**. This slice builds the thing the
compiler needs to stand on, and ships a real, usable loop on its own.

Two facts from the source shape the design more than any invention could:

1. **`drover clean` deletes `herd.db`.** Anything durable must live beside `teams/`, `loadouts/`,
   `roles/` and `drover.yml` as a file, not in the database.
2. **The feed pathway already exists.** The orchestrator already closes an objective out with
   `drover goal done "<summary>"`, which stamps `goal_done_at` and `goal_summary` into `meta`
   (`main.rs:1273-1274`); the herder tick already watches for exactly that condition
   (`herd.rs:331-361`); and `set_goal_and_brief()` (`herd.rs:79-86`) already sets a goal, clears the
   done markers, and briefs the orchestrator in one call. "Pull the next item" is therefore **one
   existing function invoked from one new place** — not a second scheduler, not a new dispatch path,
   and not a single change to how tasks are created or claimed.

Albert's two governing constraints are recorded verbatim because they killed an earlier reading of this
design: *"the backlog feeds the herd **through the orchestrator**"*, and *"what i meant by steering is
only to the orchestrator so he adjust or fix whatever."* Together they are one doctrine — **the
orchestrator is the operator's single interface to the herd, inbound and outbound.** No design in P4
may route the operator past him to an individual agent.

## 2. Goals & non-goals

**Goals (priority order):**

1. A **persistent, ordered backlog** of work items that outlives any single mission and survives
   `drover clean`.
2. An **automatic feed**: when the herd settles the active item, the next pending item is briefed to the
   orchestrator with no human action — so the herd is never idle merely because Albert is asleep.
3. **Selectable steering**: `auto` and `manual` modes, chosen per project and overridable per run,
   resolved at exactly **one seam** so P4b's gated mode lands as a third arm rather than a rewrite.
4. A **bidirectional human↔orchestrator channel**: the orchestrator gains the ability to ask the operator
   a question and receive a threaded answer. The outbound half is the pull-forward that makes P4b's
   clarification round a use of existing plumbing instead of a rewiring of every dispatch path.
5. **Zero behaviour change for a workspace that has no backlog** — absent file means today's drover,
   exactly.

**Non-goals (YAGNI — deferred, with the slice that owns them):**

- **The compiler** — plan ingestion at varying rigor, synthesis into an execution format. **P4b.**
  P4a briefs an item's body as the goal, unchanged, and lets the orchestrator decompose it exactly as it
  decomposes a typed goal today.
- **Task dependency edges and parallel scheduling.** **P4b.** The `tasks` table is untouched by this slice.
- **Risk-tiered verification depth.** **P4b.** No item carries a tier and nothing gates on one.
- **The `gated` steering mode.** **P4b** — there is nothing worth gating until the compiler produces a
  plan to approve.
- **Any GUI or deck surface.** **P4c.** P4a is CLI + the existing event feed. `gui/` is not modified.
- **The `architect` role and in-drover plan authoring.** Explicitly deferred by Albert to a later slice.
- **Cross-workspace or shared backlogs.** One backlog per drover workspace.
- **Scheduling by time.** No cron, no "run this at 4am". Items advance on completion, not on a clock.
- **Item priorities.** Order in the file *is* the priority; `backlog move` is how you change it.

## 3. Locked decisions (Albert-approved — do NOT relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| **D1** | **The backlog is a file — `.drover/backlog.yml` — never a table in `herd.db`.** | `drover clean` removes `herd.db`, `-wal` and `-shm` unconditionally (`main.rs:1721`). A backlog in the DB would evaporate at exactly the moment the operator tidies up, which is the opposite of "outlives a mission". Config files under `.drover/` already survive `clean` and already carry authored intent (`teams/`, `loadouts/`, `roles/`, `drover.yml`). The file is also hand-editable, and a file is what P3c's in-proc config-writer pathway (`teams::save_team`, `loadout::save`) already knows how to write — so P4c's GUI can edit the backlog **without** the observer ever opening a writable DB handle, preserving `DECK-N01`/`VOX-N01`. |
| **D2** | **An item is `id · title · body · mode · status · created_by · created_at` (+ `result`/`completed_at` on completion).** `body` is the plan text at whatever rigor the operator brought; `mode` is the existing `plan`/`create` goal mode. **No dependencies, no risk tier, no assignee.** | Those three fields are the compiler's output, not the operator's input. Adding them now would mean either fabricating values or carrying dead fields — the P3d `Persona::voice` mistake, which cost a deletion task one slice later. `ensure_column`-style additive growth has been cheap three slices running (P3b/P3c/P3d), so per Albert's standing rule they defer. |
| **D2a** | **The title becomes the goal; the body becomes the brief.** Starting an item sets `store.goal` to the item's **`title`** and delivers the **`body`** as an extra block in the orchestrator's briefing message — never as the goal string. | `goal` is a **display field**, not merely a prompt: it renders into a single-line TUI `Paragraph` (`tui/mod.rs:447-470`) and into the GUI objective bar (`dto.rs:524`), which carries Albert's standing "all text always fits its box" condition (`DECK-D11`, `VOX-D10`). A several-hundred-line plan body written into `goal` would clip the dash, break the objective bar, and be re-sent verbatim on every re-brief (`up`, respawn). Splitting keeps the display honest at any body length and costs one optional parameter on `set_goal_and_brief`. |
| **D3** | **The advance trigger is the orchestrator's own `drover goal done`.** When the active item's goal is stamped `goal_done_at`, the item is recorded done — with `goal_summary` as its `result` — and the next pending item is started via the **existing** `herd::set_goal_and_brief`. | It is the only completion signal drover already has, the orchestrator already emits it, the tick already prods for it when work settles (`herd.rs:331-361`), and `set_goal_and_brief` already clears the done markers and re-briefs in one call. It also satisfies Albert's "through the orchestrator" constraint literally: the herd advances because the orchestrator declared the work finished, not because a timer fired. |
| **D4** | **Two steering modes — `auto` (default) and `manual` — resolved as `meta["backlog_mode"]` → `config.backlog.mode` → `"auto"`, evaluated fresh every tick.** `manual` advances only on an explicit `drover backlog next`. | Albert chose auto-feed as his default but required the stricter mode be *selectable per project or per ad-hoc run*, because some work "may produce mockups to check or just need more overview". Meta-over-config gives a per-run override that dies with the herd (correct: `clean` drops it), matching the established `META_TEAM` precedent. Re-reading per tick means `drover backlog mode` takes effect without a restart. |
| **D5** | **The backlog never hijacks a goal it did not set.** If a goal is live and not `done`, and no backlog item is `active`, the pass is a no-op. | `drover plan|create` typed by hand must keep working untouched. A backlog that stomped a hand-set objective the moment it was typed would be a bug of exactly the class Albert's steering constraint exists to prevent. |
| **D6** | **The human is an addressable party, and this comes forward into P4a.** New message kind `question`; `drover ask "<text>"` sends agent→supervisor; `drover inbox` lists unanswered questions; `drover reply <id> "<text>"` answers, threaded through the existing `messages.reply_to` column and marking the question read. | Half already exists — `SUPERVISOR_ID = "drover"` is a genuinely registered agent (`herd.rs:18,26-38`) and `drover prompt` already carries steering *to* the orchestrator (`herd.rs:92-108`). What is missing is the return path: the orchestrator has no way to ask anything and no place for an answer to land. This is the one deferral candidate that failed Albert's "+EV and a nightmare to retrofit" test — P4b's clarification round would otherwise have to rewire every dispatch path P4a just built. The Q&A *experience* still defers; only addressability comes forward. |
| **D7** | **An asked question is logged as an event (`question_asked`), and an answer as `question_answered`.** | The `events` table is already the GUI's chronicle feed (`FeedItemDto`) and already the telemetry export stream. Logging the event means a question is visible in the shipped HUD with **zero** GUI work in this slice, and is available to VOX and the deck when P4c wires them. A question nobody can see is worse than no question channel at all. |
| **D8** | **Agents may add backlog items — but an item whose `created_by` is not the operator lands `held`, never `pending`.** The verb is the same verb; only the arriving status differs. Creation is logged either way. Promotion is an explicit `drover backlog resume <id>`. | Restricting `backlog add` outright is not implementable today: drover has **no operator-vs-agent identity**. `drover send` takes `--from` as a plain argument (`main.rs:383-390`), and session tokens (`session.rs`) identify agents on selected verbs only — the operator has no identity at all, acting simply as `SUPERVISOR_ID`. So "operator-only" would mean inventing an identity mechanism, while allowing costs nothing. Landing agent-added items `held` gets the value without the hazard: the *research → produce a plan* loop still captures the plan as a real item, but a herd can never start work it wrote for itself while Albert is away. This is the direct application of his steering constraint, and it retires the runaway-self-feeding risk rather than merely documenting it. |
| **D8a** | **`created_by` is self-declared and NOT verified.** `backlog add --as <agent>` records the caller's claim; with no flag the item is attributed to the operator (`drover`) and therefore lands `pending`. | Stated explicitly so no later slice mistakes provenance for authentication. It follows directly from the absent identity mechanism in D8, and it means D8's `held` rule is an **honest default, not a security boundary** — an agent that omits `--as` is recorded as the operator and its item will auto-start. The orchestrator's brief (BACK-F15) instructs agents to pass `--as`; enforcing it needs the identity work D8 declines, and belongs with P4b's gated mode if it ever matters. |
| **D9** | **Writes are serialized by a lockfile and committed by atomic rename.** Read-modify-write happens under `.drover/locks/backlog.lock` (`std::fs` `create_new`, with a stale timeout); the file itself is written to a temp path and renamed. | Two writers genuinely exist — the herder tick (long-lived) and short-lived CLI verbs. A lost update would silently drop queued work, which is the single worst failure this feature can have. drover already locks this way for the herd loop (`main.rs:954-959`), but through `fs2`, which is **`cli`-feature-gated** (`Cargo.toml`: `cli = ["dep:clap", "dep:fs2"]`); `backlog.rs` is lib code called from `herd.rs`, so it must compile with no features at all. `create_new` is std, needs no dependency, and satisfies BACK-N08. |
| **D10** | **Version → v0.9.0. Requirement prefix → `BACK-`** (F## functional / N## non-functional). | P3a v0.5.0 → P3b v0.6.0 → P3c v0.7.0 → P3d v0.8.0 → P4a v0.9.0; per-slice prefix like `HUD-`/`DECK-`/`VOX-`. |

## 4. Requirements

Each is testable and traced to a `T-##` in §11.

### Functional

- **BACK-F01** — drover **shall** persist an ordered backlog at `.drover/backlog.yml` containing a schema
  `version`, an optional project `mode`, and an ordered list of items. The file **shall** survive
  `drover clean`.
- **BACK-F02** — Each item **shall** carry: `id` (unique, `b-` + 6 base36 chars, generated like
  `util::short_task_id`), `title`, `body`, `mode` (`plan`|`create`, default `plan`), `status`
  (`pending`|`active`|`done`|`held`), `created_by` (agent id, or `drover` for the operator), and
  `created_at`. On completion it **shall** additionally carry `completed_at` and `result`.
- **BACK-F03** — `drover backlog add "<title>"` **shall** append an item. The body **shall** come from
  `--body <text>`, `--file <path>`, or stdin when neither is given; an empty body **shall** default to the
  title. `--mode plan|create` **shall** set the item's goal mode. `--as <agent>` **shall** set
  `created_by`, defaulting to `drover` (the operator). An item whose `created_by` is **not** `drover`
  **shall** arrive with status `held`, not `pending` (D8); an operator item **shall** arrive `pending`.
- **BACK-F04** — `drover backlog list [--json] [--all]` **shall** print the ordered backlog with id,
  status, mode, title and creator. Without `--all` it **shall** omit `done` items. `--json` **shall** emit
  **one JSON object per line**, matching the existing `task list --json` convention (`main.rs:1168-1171`
  prints `serde_json::to_string(task)` per row — JSONL, *not* a wrapping array).
- **BACK-F05** — `drover backlog show <id>` **shall** print one item in full, including the complete body
  and, when done, its `result`.
- **BACK-F06** — `drover backlog rm <id>`, `backlog move <id> <position>`, `backlog hold <id>` and
  `backlog resume <id>` **shall** mutate order and status. `rm` and `hold` **shall** refuse to act on the
  `active` item, directing the operator to `drover goal done` or `drover backlog next` instead.
- **BACK-F07** — `drover backlog status` **shall** report the effective mode, its source (`run override`,
  `project config`, or `default`), the active item if any, and counts by status.
- **BACK-F08** — `drover backlog mode <auto|manual>` **shall** set `meta["backlog_mode"]` for the running
  herd; `--project` **shall** instead write `config.backlog.mode` to `.drover/drover.yml`.
- **BACK-F09** — The herder tick **shall** run a **backlog pass** that, in `auto` mode: (a) if an item is
  `active` and `meta["goal_done_at"]` is set, marks that item `done` with `completed_at` and `result` =
  `meta["goal_summary"]`, and logs `backlog_item_done`; then (b) if no item is `active` **and no goal is
  live-and-unfinished** (a goal exists whose `goal_done_at` is unset — the D5 / BACK-N03 guard), starts the
  first `pending` item — marking it `active`, logging `backlog_item_start`, and calling
  `herd::set_goal_and_brief(store, workspace, &item.title, &item.mode, Some(&item.body))`, so the **title**
  becomes the goal and the **body** is briefed (D2a). A goal that is set **and** already stamped
  `goal_done_at` does **not** block a start: that is a finished hand-set objective, and taking the next
  item is the intended behaviour. `held` items **shall** be skipped — only `pending` items start.
- **BACK-F10** — `drover backlog next` **shall** perform exactly the same settle-then-start sequence as
  BACK-F09, once, regardless of mode — and **shall** report which item it started, or that there was
  nothing to start.
- **BACK-F11** — `drover up` **shall** resume an interrupted mission: if an item is `active` and the store
  has no goal set, `up` **shall** set the goal to that item's **title** and its mode **in the same place it
  already handles `opts.goal`** (`herd.rs:809-814`), and stage 6 **shall** brief with that item's **body**
  as the detail (BACK-F16) — **no second brief, no new brief path**. An explicit `up --goal` **shall** win
  over the resume; the resume **shall not** start a `pending` item.
- **BACK-F16** — `herd::brief_orchestrator` and `herd::set_goal_and_brief` **shall** each take an added
  `detail: Option<&str>` parameter. When `Some`, the brief **shall** carry the detail as a clearly labelled
  plan block after the existing goal/team/mode lines; when `None`, the composed brief **shall** be
  **byte-identical to today's** — so `drover plan`, `drover create` and the TUI palette arms, which all
  pass `None`, change behaviour not at all.
- **BACK-F12** — `drover ask "<question>"` **shall** send a message of kind `question` from the calling
  agent to `SUPERVISOR_ID`, registering the supervisor first if needed, and **shall** log a
  `question_asked` event naming the asker.
- **BACK-F13** — `drover inbox [--json]` **shall** list unread messages addressed to `SUPERVISOR_ID`,
  newest last, showing message id, sender, age and full content.
- **BACK-F14** — `drover reply <message_id> "<text>"` **shall** send the text from `SUPERVISOR_ID` to the
  original sender with `reply_to` set to that message id, mark the question read, and log
  `question_answered`. It **shall** refuse an id that is not an unread message addressed to the supervisor.
- **BACK-F15** — The orchestrator's brief (`herd::brief_orchestrator`) **shall** gain one line telling it
  to use `drover ask` when genuinely blocked on something only the operator can decide, one line naming
  the backlog item when the goal came from one, and one line instructing agents to pass `--as <agent>`
  when adding backlog items (D8a).

### Non-functional

- **BACK-N01** — **The file is the single source of truth.** The backlog **shall not** be mirrored into
  `herd.db`. No backlog state may be reconstructed from the database.
- **BACK-N02** — **A workspace with no `backlog.yml` behaves exactly as drover does today.** An absent
  file **shall** be read as an empty backlog, the backlog pass **shall** be a no-op, and no existing test
  may change behaviour.
- **BACK-N03** — **The backlog never hijacks a goal it did not set** (D5): with a live, not-done goal and
  no `active` item, the pass **shall** do nothing.
- **BACK-N04** — **The tick never fails because of the backlog.** Any error in the backlog pass — missing
  file, malformed YAML, lock contention, unwritable directory — **shall** degrade to a returned action
  string and a logged event; the tick **shall** continue and **shall not** panic.
- **BACK-N05** — **Writes are crash-safe and race-safe** (D9): serialized by lockfile, committed by atomic
  rename. A killed writer **shall** leave either the previous file or the new one, never a truncated one.
- **BACK-N06** — **Malformed hand edits fail loudly.** A `backlog.yml` that does not parse **shall** produce
  an error naming the file and the parse location, and **shall not** be overwritten, silently repaired, or
  partially dropped.
- **BACK-N07** — **Mode is resolved at exactly one place** — a single `effective_mode` function — and read
  fresh on every tick, so a mode change needs no restart and P4b's `gated` arm has exactly one call site to
  extend.
- **BACK-N08** — **No new dependencies.** `serde`, `serde_yaml`, `anyhow` and the standard library are
  sufficient; the lean build (`--no-default-features --features cli,tui`) **shall** still link.
- **BACK-N09** — **`drover clean` leaves the backlog untouched**, including an `active` item, which
  `drover up` then resumes (BACK-F11).
- **BACK-N10** — **Item ids are unique within a file.** Loading a file with duplicate ids **shall** be an
  error (BACK-N06), not a silent last-wins.

## 5. Use cases (black-box)

**UC-1 — Queue work and walk away.** Albert runs `drover backlog add` three times, each with a plan file.
The herd is running in `auto` mode with no goal. On the next tick the first item goes active and the
orchestrator is briefed. When the orchestrator runs `drover goal done "…"`, the item is recorded with that
summary and the second item starts. Albert returns to `drover backlog list` showing two done with their
result summaries and one active.

**UC-2 — Deliberate, one at a time.** For a project whose work "produces mockups to check", Albert sets
`drover backlog mode manual --project`. Items never start on their own; each `drover backlog next` settles
the active item and starts exactly one more.

**UC-3 — Steering mid-item.** An active item is going the wrong way. Albert runs
`drover prompt "stop widening the API — fix the failing gate first"`. The existing directive path
(`herd.rs:92-108`) reaches the orchestrator, who adjusts. The backlog is untouched: the item is still
active, and it advances when the orchestrator says it is done.

**UC-4 — The orchestrator asks.** Mid-item the orchestrator hits a decision only Albert can make and runs
`drover ask "ship the migration behind a flag, or block release on it?"`. A `question_asked` event appears
in the chronicle. Albert runs `drover inbox`, sees the question, and answers with
`drover reply 412 "behind a flag"`. The orchestrator receives it as a threaded message on its next
`drover receive`.

**UC-5 — Research that produces the next plan.** An item reads *research the compiler approaches and come
back with a plan*. The orchestrator does the work and runs
`drover backlog add "Compiler: dependency extraction" --file plan.md --as orchestrator-1`. Because
`created_by` is not the operator, the item lands **`held`** (D8) — captured and visible, but it will not
start itself. Albert reads it with `backlog show`, then `drover backlog resume b-…` to queue it for real.

**UC-6 — Tidy up and resume.** Albert runs `drover clean` (herd DB gone, worktrees pruned) and then
`drover up`. `backlog.yml` is intact; the previously `active` item is re-briefed to the fresh
orchestrator, and the queue behind it is unchanged.

## 6. Architecture & data flow

```
 operator / agent CLI                    .drover/backlog.yml  (source of truth, D1)
 ────────────────────                    ──────────────────────────────────────────
 drover backlog add ─────┐                    ▲            │
 drover backlog move ────┤   backlog::load    │            │  backlog::save
 drover backlog next ────┤   ──────────────────┘            └──────────────►
 drover backlog mode ────┘        (lockfile + atomic rename, D9/BACK-N05)
                                         │
                                         │
 Herder::tick (herd.rs)                  ▼
   1 expired leases                 backlog_pass()
   2 stale agents / respawn          ├─ effective_mode(store, workspace)  ← one seam (N07)
   3 all-settled → prod orchestrator │    meta["backlog_mode"] → config.backlog.mode → "auto"
   4 momentum_pass                   ├─ settle: goal_done_at set → item.done, result = goal_summary
 → 5 backlog_pass          NEW       └─ start:  next PENDING (held skipped)
                                                → set_goal_and_brief(title, mode, Some(body))
                                                                        │
                                                                        ▼
                                                herd::set_goal_and_brief (EXISTING + detail param)
                                                  store.set_goal(TITLE) / set_goal_mode
                                                  clears goal_done_at + goal_summary
                                                  brief_orchestrator(detail = BODY) → messages(system)
                                                                        │
                                                                        ▼
                                                                  ORCHESTRATOR
                                                          decomposes into tasks exactly as today
                                                          … drover goal done "<summary>"  ──┐
                                                                                           │
                                          (next tick sees goal_done_at) ◄──────────────────┘

 human ↔ orchestrator channel (D6)
   drover ask "<q>"    → messages(kind=question, to=drover)  + events(question_asked)
   drover inbox        → unread messages where to_agent = drover
   drover reply <id>   → messages(to=asker, reply_to=<id>)   + events(question_answered)
                         + mark <id> read
```

**Placement.** A new `src/backlog.rs` owns the file model, load/save, and the pure ordering/status
transitions. `herd.rs` gains `backlog_pass` (step 5 of `tick`) plus `effective_mode`, the `detail`
parameter on `brief_orchestrator`/`set_goal_and_brief` (BACK-F16), and the `up` resume branch — calling
into `backlog.rs` the same way `momentum_pass` calls into `store`. `main.rs` gains the `backlog`
subcommand group and the three channel verbs. `config.rs` gains a `BacklogConfig` stanza. `store.rs`
gains `KIND_QUESTION` and a `questions_for_supervisor()` query. **`tasks`, task claiming, leases,
review and the whole `gui/` crate are untouched.**

**Why the pass is step 5.** It must run after the settle-detection in step 3, so a herd that finished
its tasks in the same tick has already been prodded to close the goal out; and after `momentum_pass`, so
an item is never advanced on a tick that also diagnosed a bottleneck in the item being abandoned.

## 7. File format

`.drover/backlog.yml`:

```yaml
version: 1
mode: auto            # optional; project default. Omitted = fall through to drover.yml, then "auto".
items:
  - id: b-7fk2xq
    title: Compiler — dependency extraction
    mode: plan
    status: done
    created_by: drover
    created_at: 1753000000000
    completed_at: 1753003600000
    result: Extracted deps for 14 tasks; 3 groups run in parallel.
    body: |
      Read docs/… and produce …
  - id: b-a91m4c
    title: Research herdr-reviewr's last-turn ref
    mode: create
    status: active
    created_by: drover
    created_at: 1753000100000
    body: |
      …
  - id: b-x22p0d
    title: Wire the review→stdin loop
    mode: plan
    status: held           # agent-created (D8) — will not start until `backlog resume`
    created_by: orchestrator-1
    created_at: 1753000900000
    body: |
      …
```

Timestamps are epoch milliseconds from `util::now_ms` (`util.rs:4`), the convention every table already
uses. `result` and `completed_at`
are absent until completion. Ordering in `items` **is** the queue order; `status` is orthogonal to it, so
`move` and `hold` compose without a separate priority field.

## 8. Config & security

`drover.yml` gains one stanza, defaulted like every other:

```yaml
backlog:
  mode: auto          # auto | manual
```

Security-relevant properties, all of which follow existing precedent:

- **Path containment.** The backlog path is always `workspace/.drover/backlog.yml`, composed internally —
  never taken from user input. `--file <path>` for a body is read-only and its content is treated purely
  as text; no path from the file is ever executed or resolved.
- **No shell.** No verb in this slice shells out. `set_goal_and_brief` is an in-process call.
- **`require_active_agent`.** `store.send_message` already refuses an inactive recipient
  (`store.rs:614`), so `drover ask` must call `ensure_supervisor_registered` first — the same guard
  `send_prompt_directive` uses (`herd.rs:93`).
- **`reply` is scope-checked.** It refuses any id that is not an unread message addressed to the
  supervisor, so it cannot be used to forge a message from `drover` to an arbitrary agent (BACK-F14).
- **`.drover/` remains gitignored** (`init.rs:55`), so the backlog is local and unversioned by default.
  Making it versioned is an operator choice, not a drover behaviour — see §13.

## 9. Durability & failure modes

| Failure | Behaviour |
|---|---|
| `backlog.yml` absent | Read as an empty backlog. Pass is a no-op. Today's drover, exactly (BACK-N02). |
| `backlog.yml` malformed | Load errors naming file and parse location. CLI verbs fail loudly; the tick logs one action string and continues. The file is **never** rewritten from a failed parse (BACK-N06). |
| Duplicate ids in the file | Load error (BACK-N10). |
| Lock held by another writer | Retry briefly, then fail with a clear message. A stale lock older than the timeout is broken and reported. |
| Writer killed mid-write | Temp file is orphaned; the real file is either the old or the new one, never partial (BACK-N05). |
| Item `active` but herd has no goal (post-`clean`, post-crash) | `drover up` re-briefs it (BACK-F11). The tick does not silently restart it, so a mission is never re-briefed twice by two different paths. |
| Orchestrator never runs `goal done` | The item stays active — correct. The existing settle-prod (`herd.rs:331`) already nags the orchestrator when all tasks are settled. |
| Orchestrator offline when an item starts | `set_goal_and_brief` returns `false` (no orchestrator found, `herd.rs:50`). The goal **is** set; the item **is** active; the pass logs that the brief was not delivered. `drover up`'s brief stage and `brief_orchestrator` cover the eventual join. |
| Backlog emptied while an item is active | Nothing happens; the active item runs to completion. |
| Two herds on one workspace | Out of scope — drover already assumes one herd per workspace (`main.rs:954` lock). |

## 10. Command surface (new — additive, backward-compatible)

```
drover backlog add "<title>" [--body <text> | --file <path>] [--mode plan|create] [--as <agent>]
drover backlog list [--json] [--all]
drover backlog show <id>
drover backlog rm <id>
drover backlog move <id> <position>
drover backlog hold <id>
drover backlog resume <id>
drover backlog next
drover backlog status
drover backlog mode <auto|manual> [--project]

drover ask "<question>"
drover inbox [--json]
drover reply <message_id> "<text>"
```

No existing verb changes signature. `drover up` gains resume behaviour (BACK-F11) but no new flag —
the per-run mode override is `drover backlog mode`, which needs no restart (BACK-N07).

## 11. Testing strategy & traceability

Unit tests live beside their modules (`backlog.rs`, `herd.rs`, `store.rs`) using the existing `tmp_store`
/ `tmp_workspace` helpers; CLI behaviour is covered by the existing `assert_cmd` integration harness.

| T-## | Requirement(s) | Test |
|---|---|---|
| T-01 | BACK-F01, N01 | Round-trip a backlog through `save`/`load`; assert the file exists at `.drover/backlog.yml` and that no backlog row appears in any `herd.db` table. |
| T-02 | BACK-F02, N10 | Item id shape (`b-` + 6 base36); a file with duplicate ids fails to load. |
| T-03 | BACK-F03 | `add` with `--body`, with `--file`, and with neither (title becomes body); `--mode` honoured; item appends at the end. |
| T-03b | BACK-F03, D8, D8a | `add` with no `--as` → `created_by == "drover"` and status `pending`; `add --as orchestrator-1` → `created_by` recorded and status **`held`**. |
| T-04 | BACK-F04, F05 | `list` hides `done` without `--all`; `--json` parses and carries every field; `show` prints the full body and the result when done. |
| T-05 | BACK-F06 | `move` reorders; `hold`/`resume` flip status; `rm` deletes; all four refuse the `active` item where specified. |
| T-06 | BACK-F07, F08, N07 | `effective_mode` resolves meta → config → default, in that order; `backlog mode` writes meta, `--project` writes config; `status` names the source it used. |
| T-07 | BACK-F09, D2a | Tick with an active item and `goal_done_at` set → item done, `result` == `goal_summary`, next pending becomes active, **`store.goal()` equals that item's `title` — never its `body`** — mode set from the item, `goal_done_at` cleared. |
| T-07b | BACK-F09, D8 | Tick in `auto` mode where the only non-done items are `held` → nothing starts; flipping one to `pending` via `backlog resume` starts it on the next tick. |
| T-07c | BACK-F16 | `brief_orchestrator(.., None)` composes a brief byte-identical to the pre-P4a text (pinned against a literal); with `Some(body)` the same brief plus a labelled plan block containing the body verbatim. |
| T-08 | BACK-F09 | Tick with an active item and **no** `goal_done_at` → no change at all. |
| T-09 | BACK-N03, D5 | Tick with a live non-done goal and **no** active item → pass is a no-op; the goal is not overwritten. |
| T-10 | BACK-F09, D4 | Tick in `manual` mode with a pending item and an idle herd → nothing starts. |
| T-11 | BACK-F10 | `backlog next` in `manual` mode settles and starts exactly one item, and reports which. |
| T-12 | BACK-F11, N09, D2a | Backlog with an `active` item + a store with no goal → `up` sets the goal to that item's **title** (not the next `pending` item's, not the body), and exactly one brief is sent carrying the body; with `--goal` also supplied, the explicit goal wins and the active item is left alone. |
| T-13 | BACK-N02 | A workspace with no `backlog.yml`: tick returns no backlog actions and the store's goal is unchanged. |
| T-14 | BACK-N04, N06 | Malformed YAML → `load` errors naming the file; the tick returns an action string, does not panic, and the file is byte-identical afterwards. |
| T-15 | BACK-N05 | Concurrent save from two threads leaves a parseable file containing both writers' items (lock serializes); a simulated mid-write abort leaves the prior file intact. |
| T-16 | BACK-F12, D7 | `ask` registers the supervisor if needed, writes a `question`-kind message to `drover`, and logs `question_asked` naming the asker. |
| T-17 | BACK-F13 | `inbox` lists only unread messages addressed to the supervisor, and `--json` parses. |
| T-18 | BACK-F14 | `reply` threads via `reply_to`, marks the question read, logs `question_answered`, and refuses (a) an unknown id, (b) a message not addressed to the supervisor, (c) an already-read one. |
| T-19 | BACK-F15 | `brief_orchestrator` includes the `drover ask` line and the `--as <agent>` instruction, and names the backlog item when the goal came from one. |
| T-20 | BACK-N08 | `cargo build --no-default-features --features cli,tui` links; `Cargo.toml` dependency list is unchanged. |
| T-21 | BACK-F01, N09 | End-to-end: seed a backlog, run `clean`, assert `backlog.yml` is byte-identical and still loads. |
| T-22 | — | Joined gate: `cargo test`, `clippy --all-targets -D warnings`, `cargo fmt --check`, lean build — all green, plus `./gate.sh`. |

## 12. Module layout

| File | Change |
|---|---|
| `src/backlog.rs` | **New.** `Item`, `Status`, `Backlog`, `load`, `save` (lock + atomic rename), `add`, `remove`, `move_to`, `set_status`, `next_pending`, `active`, `settle_active`. Pure model + IO; knows nothing about `Store` or `Herder`. |
| `src/herd.rs` | `backlog_pass` (tick step 5), `effective_mode`, the `up` resume branch, the `detail: Option<&str>` parameter threaded through `brief_orchestrator`/`set_goal_and_brief` (BACK-F16, existing callers pass `None`), and the added brief lines (BACK-F15). |
| `src/store.rs` | `KIND_QUESTION`, `questions_for_supervisor()`, `mark_read(id)` if not already present. |
| `src/config.rs` | `BacklogConfig { mode }` + a `backlog` field on `MainConfig`, defaulted and documented in the starter `drover.yml`. |
| `src/main.rs` | `Backlog` subcommand group + `Ask`/`Inbox`/`Reply` verbs and their `cmd_*` impls. |
| `src/lib.rs` | `pub mod backlog;` |
| `docs/`, `README.md`, `QUICKSTART.md`, `CHANGELOG.md` | Document the verbs, the file, and the modes. |
| `gui/` | **Untouched** (P4c). |

## 13. Open risks

1. **Runaway self-feeding — largely retired by D8, with one honest hole.** Agent-added items land `held`,
   so a herd cannot start work it wrote for itself. The hole is D8a: `created_by` is self-declared, so an
   agent that omits `--as` is recorded as the operator and its item lands `pending` and will auto-start.
   The brief instructs agents to pass the flag (BACK-F15) and every creation is logged, so the failure is
   visible after the fact — but it is a convention, not a boundary. Closing it needs the operator-vs-agent
   identity drover lacks; that belongs with P4b's gated mode.
2. **A question nobody sees.** D7 puts questions in the event feed, which the shipped HUD renders — but
   Albert lives in the GUI, and P4a adds no deck surface. Until P4c, a question is discoverable via
   `drover inbox` and the chronicle, and nothing blocks on it. If that proves too quiet in practice, the
   cheap interim is adding `question_asked` to VOX's feed allow-list (`VOX-F02`), a one-line change.
3. **`goal done` as the sole completion signal.** If the orchestrator declares an item done prematurely,
   the backlog advances on a false positive. This is inherent to trusting the orchestrator — the same
   trust the whole "through the orchestrator" doctrine rests on — and `result` records what it claimed, so
   the mistake is auditable after the fact. Risk-tiered verification (P4b) is what makes the claim
   trustworthy rather than merely recorded.
4. **The backlog is unversioned.** `.drover/` is gitignored, so the work list does not travel with a
   clone and is lost with the working copy. Albert considered versioning it and chose not to for this
   slice. Un-ignoring `.drover/backlog.yml` is a one-line `.gitignore` negation whenever he wants it.
5. **Large bodies still make a large brief** (much reduced by D2a). The display problem is gone — the goal
   is now the one-line title, so the dash and the objective bar are safe at any body length. What remains
   is that a several-hundred-line body is delivered as one briefing message and re-delivered on every
   re-brief (`up`, respawn), which is untested territory for an agent's context. P4b's compiler is the
   structural answer; the cheap interim, if it hurts sooner, is to brief a path reference instead of the
   full text.
6. **`manual` mode and the settle-prod overlap.** In `manual` mode a settled herd will keep being nagged
   by step 3 to close the goal out, then sit idle until `backlog next`. That is correct but may read as
   noise; if so, suppressing the prod once the item is already `done` is a small follow-up.
