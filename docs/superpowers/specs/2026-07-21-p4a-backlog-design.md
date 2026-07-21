> **Status:** Approved-for-planning · **Date:** 2026-07-21 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `docs/superpowers/specs/2026-07-20-p3d-vox-announcer-design.md` (P3d VOX announcer, shipped v0.8.0 @ `3e65713`)
> **Successor:** P4b — the compiler (plan ingestion, clarification round, dependency graph, parallel scheduling, risk tiers, gated mode)
> **Grounding:** a code-grounded pass over the real feed pathway — `src/herd.rs` (`tick`, `set_goal_and_brief`, `brief_orchestrator`, `send_prompt_directive`, `momentum_pass`, `respawn`, `UpOptions`, and the module doc's explicit concurrent-supervisor design at `herd.rs:5-7`), `src/main.rs` (`cmd_clean`, `goal done`, `cmd_pending`, `read_send_content`'s `-` stdin sentinel, and the `fs2` lock at `main.rs:953-965` — which is the `receive --wait` **per-agent consumer** lock, *not* a herd lock), `src/store.rs` (schema, `set_goal`/`goal_set_at`, `send_message`, `broadcast_message`, `pending_messages`, `mark_read`, `require_active_agent`, `task_counts`, meta helpers), `src/config.rs` (`MainConfig` stanzas), `src/teams.rs` / `src/loadout.rs` (the in-proc config-writer precedent), `src/init.rs` (workspace layout + `.gitignore`), `src/util.rs` (`now_ms`, `short_task_id`), `src/roles/orchestrator.md` (the shipped broadcast-on-completion doctrine).
> **Review:** hardened by a 5-lens adversarial review against the real source (2026-07-21) — 53 findings, 34 surviving refutation, 15 distinct defects fixed, of which 4 were design gaps: the missing item↔goal ownership link (D5a), `drover ask`'s missing caller argument (BACK-F12), the one-shot settle prod (BACK-F17), and the un-serialized pass under drover's supported concurrent supervisors (D9).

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
- **Any GUI or deck surface.** **P4c.** P4a is CLI + the existing event feed. No GUI *behaviour*, no
  frontend, no deck. Two things under `gui/` do move, and neither is a feature:
  (a) the version bump touches `gui/src-tauri/Cargo.toml`, which carries its own `version` (currently
  `0.8.0`) and depends on drover by path, plus its `Cargo.lock` and the three JSON version files —
  five files under `gui/`, exactly the set the v0.8.0 bump (`5dd6ef0`) moved, and the two crates have
  moved in lockstep since v0.7.0; and (b) `gui/src-tauri/src/dto.rs` gains **three
  `answered_at: None,` lines inside its `#[cfg(test)]` fixtures**, forced by the new `MessageRecord`
  column (BACK-F13a) because a struct literal must name every field. No non-test line of GUI source
  changes.
- **The `architect` role and in-drover plan authoring.** Explicitly deferred by Albert to a later slice.
- **Cross-workspace or shared backlogs.** One backlog per drover workspace.
- **Scheduling by time.** No cron, no "run this at 4am". Items advance on completion, not on a clock.
- **Item priorities.** Order in the file *is* the priority; `backlog move` is how you change it.

## 3. Locked decisions (Albert-approved — do NOT relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| **D1** | **The backlog is a file — `.drover/backlog.yml` — never a table in `herd.db`.** | `drover clean` removes `herd.db`, `-wal` and `-shm` unconditionally (`main.rs:1721`). A backlog in the DB would evaporate at exactly the moment the operator tidies up, which is the opposite of "outlives a mission". Config files under `.drover/` already survive `clean` and already carry authored intent (`teams/`, `loadouts/`, `roles/`, `drover.yml`). The file is also hand-editable, and a file is what P3c's in-proc config-writer pathway (`teams::save_team`, `loadout::save`) already knows how to write — so P4c's GUI can edit the backlog **without** the observer ever opening a writable DB handle, preserving `DECK-N01`/`VOX-N01`. |
| **D2** | **An item is `id · title · body · mode · status · created_by · created_at` (+ `started_goal_at` while `active`, per D5a; + `result`/`completed_at` on completion).** `body` is the plan text at whatever rigor the operator brought; `mode` is the existing `plan`/`create` goal mode. **No dependencies, no risk tier, no assignee.** | Those three fields are the compiler's output, not the operator's input. Adding them now would mean either fabricating values or carrying dead fields — the P3d `Persona::voice` mistake, which cost a deletion task one slice later. `ensure_column`-style additive growth has been cheap three slices running (P3b/P3c/P3d), so per Albert's standing rule they defer. |
| **D2a** | **The title becomes the goal; the body becomes the brief.** Starting an item sets `store.goal` to the item's **`title`** and delivers the **`body`** as an extra block in the orchestrator's briefing message — never as the goal string. | `goal` is a **display field**, not merely a prompt: it renders into a single-line TUI `Paragraph` (`tui/mod.rs:447-470`) and into the GUI objective bar (`dto.rs:524`), which carries Albert's standing "all text always fits its box" condition (`DECK-D11`, `VOX-D10`). A several-hundred-line plan body written into `goal` would clip the dash, break the objective bar, and be re-sent verbatim on every re-brief (`up` stage 6, `plan`, `create`, the palette — not respawn, which never briefs). Splitting keeps the display honest at any body length and costs one optional parameter on `set_goal_and_brief`. |
| **D3** | **The advance trigger is the orchestrator's own `drover goal done`.** When the active item's goal is stamped `goal_done_at`, the item is recorded done — with `goal_summary` as its `result` — and the next pending item is started via the **existing** `herd::set_goal_and_brief`. | It is the only completion signal drover already has, the orchestrator already emits it, the tick prods for it when work settles (`herd.rs:331-361`) — **though only once per supervisor process, which is why BACK-F17 exists** — and `set_goal_and_brief` already clears the done markers and re-briefs in one call. It also satisfies Albert's "through the orchestrator" constraint literally: the herd advances because the orchestrator declared the work finished, not because a timer fired. |
| **D4** | **Two steering modes — `auto` (default) and `manual` — resolved as `meta["backlog_mode"]` → `config.backlog.mode` → `"auto"`, evaluated fresh every tick.** `manual` advances only on an explicit `drover backlog next`. | Albert chose auto-feed as his default but required the stricter mode be *selectable per project or per ad-hoc run*, because some work "may produce mockups to check or just need more overview". Meta-over-config gives a per-run override that dies with the herd (correct: `clean` drops it), matching the established `META_TEAM` precedent. Re-reading per tick means `drover backlog mode` takes effect without a restart. |
| **D5** | **The backlog never touches a goal it did not set — in EITHER direction.** *Start side:* if a goal is live and not `done`, and no backlog item is `active`, the pass is a no-op. *Settle side:* an `active` item is settled only if the live goal is still **the one that item started** — proven by the `goal_set_at` stamp recorded on the item at start (D5a). Otherwise the item stays `active` and the pass emits an action line. | `drover plan|create` typed by hand must keep working untouched. A backlog that stomped a hand-set objective would be a bug of exactly the class Albert's steering constraint exists to prevent — **and so is the reverse**, which the one-directional original missed: with a guard only on the start side, retargeting the goal mid-item (via `plan`/`create`, `goal set`, the TUI palette, the GUI's allow-listed verbs, or `up --goal`) means the next `drover goal done` credits the **wrong item**, writes it a `result` describing different work, and advances past it. |
| **D5a** | **The item↔goal link is the `goal_set_at` stamp.** Starting an item records the store's current `goal_set_at` into the item as `started_goal_at`; the settle step requires the live `meta["goal_set_at"]` to still equal it. | `Store::set_goal` is the **sole writer** of `meta["goal"]` (verified: one occurrence tree-wide, `store.rs:292`) and stamps `goal_set_at = now_ms()` on every write (`store.rs:293`). So *any* retarget, through *any* pathway — CLI, TUI palette, GUI verb, or code not yet written — invalidates the link with a single integer comparison, and **no other writer has to cooperate**. Comparing the goal *text* instead would break on two items sharing a title; a `meta["backlog_active_item"]` key would go stale precisely because non-backlog writers have no reason to clear it. |
| **D6** | **The human is an addressable party, and this comes forward into P4a.** New message kind `question`; `drover ask "<text>"` sends agent→supervisor; `drover inbox` lists unanswered questions; `drover reply <id> "<text>"` answers, threaded through the existing `messages.reply_to` column and marking the question **answered** via a new `messages.answered_at` (BACK-F13a — `read_at` means delivered, and `drover receive drover` sets it without closing anything). | Half already exists — `SUPERVISOR_ID = "drover"` is a genuinely registered agent (`herd.rs:18,26-38`) and `drover prompt` already carries steering *to* the orchestrator (`herd.rs:92-108`). What is missing is the return path: the orchestrator has no way to ask anything and no place for an answer to land. This is the one deferral candidate that failed Albert's "+EV and a nightmare to retrofit" test — P4b's clarification round would otherwise have to rewire every dispatch path P4a just built. The Q&A *experience* still defers; only addressability comes forward. |
| **D7** | **An asked question is logged as an event (`question_asked`), and an answer as `question_answered`.** | The `events` table is already the GUI's chronicle feed (`FeedItemDto`) and already the telemetry export stream. Logging the event means a question is visible in the shipped HUD with **zero** GUI work in this slice, and is available to VOX and the deck when P4c wires them. A question nobody can see is worse than no question channel at all. |
| **D8** | **Agents may add backlog items — but an item whose `created_by` is not the operator lands `held`, never `pending`.** The verb is the same verb; only the arriving status differs. Creation is logged either way. Promotion is an explicit `drover backlog resume <id>`. | Restricting `backlog add` outright is not implementable today: drover has **no operator-vs-agent identity**. `drover send` takes the sender id as an unverified **positional** argument (`main.rs:89-91`; usage at `main.rs:396`), and session tokens (`session.rs`) identify agents on selected verbs only — the operator has no identity at all, acting simply as `SUPERVISOR_ID`. So "operator-only" would mean inventing an identity mechanism, while allowing costs nothing. Landing agent-added items `held` gets the value without the hazard: the *research → produce a plan* loop still captures the plan as a real item, but a herd can never start work it wrote for itself while Albert is away. This is the direct application of his steering constraint, and it retires the runaway-self-feeding risk rather than merely documenting it. |
| **D8a** | **`created_by` is self-declared and NOT verified.** `backlog add --as <agent>` records the caller's claim; with no flag the item is attributed to the operator (`drover`) and therefore lands `pending`. | Stated explicitly so no later slice mistakes provenance for authentication. It follows directly from the absent identity mechanism in D8, and it means D8's `held` rule is an **honest default, not a security boundary** — an agent that omits `--as` is recorded as the operator and its item will auto-start. The orchestrator's brief (BACK-F15) instructs agents to pass `--as`; enforcing it needs the identity work D8 declines, and belongs with P4b's gated mode if it ever matters. |
| **D9** | **`.drover/locks/backlog.lock` (`std::fs` `create_new`, stale after 60s) is acquired ONCE per operation and held across the whole sequence:** `lock → load → settle → mark-active → save → set_goal_and_brief → stamp started_goal_at → save → release`. **`save` itself never locks** — it is atomic temp+rename only, and takes a `&BacklogGuard` to prove the caller holds the lock. `create_new` is not re-entrant, so a self-locking `save` called from inside a locked pass would either error or release the pass's lock on drop, defeating the whole guarantee. Every mutating CLI verb takes the same guard for its own load→mutate→save. **Two saves, not one:** `started_goal_at` can only be stamped after `set_goal_and_brief` returns, so a crash between them must not lose the item's `active` status. **The lock is advisory and best-effort, not absolute:** `create_new` is atomic for *creation*, but breaking a crashed writer's lock is inherently {observe, unlink, recreate} and std cannot fuse those syscalls, so two racing breakers can both create a lockfile. The guarantee the design claims is therefore made true at the commit rather than at acquisition — **`save` revalidates that the guard still owns the lockfile immediately before its rename and refuses loudly if it does not**, so a writer displaced before that check is told it lost rather than silently clobbering its successor. That is a bound, not a closure: the check and the rename are two syscalls, so a guard preempted between them can still land its document over a successor's commit — the exposure shrinks from the whole pass to one scheduling gap. The precondition that makes the gap unreachable rather than merely narrow is that displacement requires a holder to have held the lock longer than the 60s stale window, because the only paths that unlink `backlog.lock` are the owner's token-checked `Drop` and the stale break; a pass that completes inside that window is exactly mutually excluded. | **drover does not serialize its supervisors and never intended to**: `herd_loop` (`herd.rs:1058`) and the dash herder (`tui/mod.rs:68`) take no lock, and the module doc states the design goal outright — "concurrent supervisors (a dashboard and a headless herd) respect each other's cooldowns" (`herd.rs:5-7`), with `momentum_pass` commented "so dash + headless herd never double-nudge" (`herd.rs:447`). Since `drover up` spawns a dash pane (`herd.rs:884-899`), **two ticking Herders is the normal configuration**, and `backlog next` (BACK-F10) is a third racer. `set_goal_and_brief` has no idempotence guard (`herd.rs:79-86`) — it unconditionally sets the goal, clears the done markers and briefs — so a save-only lock lets two passes double-brief or leave two items `active`. A pass-wide lock makes the second observer see the `active` item and no-op. `create_new` is std: `fs2` is **`cli`-feature-gated** (`Cargo.toml`: `cli = ["dep:clap", "dep:fs2"]`) and `backlog.rs` is lib code called from `herd.rs`, so it must compile with no features at all (BACK-N08). *(The only `fs2` lock in the tree is the `drover receive --wait` per-agent consumer lock, `main.rs:953-965` — it is not a herd lock and must not be cited as one.)* |
| **D10** | **Version → v0.9.0. Requirement prefix → `BACK-`** (F## functional / N## non-functional). | P3a v0.5.0 → P3b v0.6.0 → P3c v0.7.0 → P3d v0.8.0 → P4a v0.9.0; per-slice prefix like `HUD-`/`DECK-`/`VOX-`. |

## 4. Requirements

Each is testable and traced to a `T-##` in §11.

### Functional

- **BACK-F01** — drover **shall** persist an ordered backlog at `.drover/backlog.yml` containing a schema
  `version` and an ordered list of items. The file **shall** survive `drover clean`. It **shall not**
  carry a `mode` key: mode resolution is `meta` → `drover.yml` → default (D4), with no file-level tier.
- **BACK-F02** — Each item **shall** carry: `id` (unique, `b-` + 6 base36 chars, generated like
  `util::short_task_id`), `title`, `body`, `mode` (`plan`|`create`, default `plan`), `status`
  (`pending`|`active`|`done`|`held`), `created_by` (agent id, or `drover` for the operator), and
  `created_at`. While `active` it **shall** additionally carry `started_goal_at` — the store's
  `meta["goal_set_at"]` value at the moment the pass set this item's goal, which is the item↔goal link
  required by D5a. The settle step **shall** stamp `completed_at` on the item it settles and **shall**
  record the orchestrator's summary as `result` when it was given one; `result` is **optional**, since
  `goal done` may be declared without a summary. Neither field is **required** of a `done` item: a hand
  edit that flips a row to `done` to mark finished work off **shall** load, because demanding an invented
  epoch-millisecond timestamp of the operator is worse than rendering a settled item with no time.
  Each of those three fields is pinned to its phase in **one** direction — a field present OUTSIDE its
  phase is refused (BACK-N12), a field absent INSIDE it is not — and by the transition rules below: a
  transition out of `active` (including `release`) **shall** clear `started_goal_at`, a transition out of `done` (including `backlog
  resume <a-done-item>`) **shall** clear `completed_at` and `result`, and a transition **into** `active`
  **shall** clear all three — the stamp belongs to the goal the pass is about to set, not the previous one.
  `completed_at` and `result` are written by the settle step alone, which is the only caller that has a
  completion time to record; no other status write may mint a `done` item.
- **BACK-F03** — `drover backlog add "<title>"` **shall** append an item. The body **shall** come from
  `--body <text>` or `--file <path>`, where **`--file -` means stdin** — following the sole existing
  precedent, `read_send_content` (`main.rs:1763-1776`), whose `-` sentinel is documented at `main.rs:98`.
  With neither flag the body **shall** default to the title; drover **shall not** read stdin implicitly,
  so the interactive `drover backlog add "title"` never blocks on a terminal read.
  `--mode plan|create` **shall** set the item's goal mode. `--as <agent>` **shall** set
  `created_by`, defaulting to `drover` (the operator). An item whose `created_by` is **not** `drover`
  **shall** arrive with status `held`, not `pending` (D8); an operator item **shall** arrive `pending`.
  Creation **shall** be logged as a `backlog_item_added` event whose agent is the recorded `created_by`
  — for operator and agent items alike, since D8 makes the log the only record that a herd queued work
  for itself.
- **BACK-F04** — `drover backlog list [--json] [--all]` **shall** print the ordered backlog with id,
  status, mode, title and creator. Without `--all` it **shall** omit `done` items. `--json` **shall** emit
  **one JSON object per line**, matching the existing `task list --json` convention (`main.rs:1168-1171`
  prints `serde_json::to_string(task)` per row — JSONL, *not* a wrapping array).
- **BACK-F05** — `drover backlog show <id>` **shall** print one item in full, including the complete body
  and, when done, its `result`.
- **BACK-F06** — `drover backlog rm <id>`, `backlog move <id> <position>`, `backlog hold <id>` and
  `backlog resume <id>` **shall** mutate order and status. `position` **is a 0-based index into `items`**,
  and a position past the end **shall** move the item to the back rather than erroring. `rm`, `hold` **and
  `resume`** **shall** refuse to act on the `active` item, directing the operator to `drover goal done`,
  `drover backlog next`, or — when the item's stamp no longer matches — `drover backlog release <id>`
  (BACK-F18). `resume` refuses for the same reason the other two do: an unguarded `resume` would be a
  second escape from an `active` item that never compares the `goal_set_at` stamp, and BACK-F18's "only
  escape" guarantee would be false.
- **BACK-F18** — `drover backlog release <id>` **shall** return an `active` item to `pending` and clear its
  `started_goal_at`, and **shall** refuse an item whose `started_goal_at` still matches
  `meta["goal_set_at"]` (that item is legitimately running; use `goal done` or `backlog next`). It is the
  **only** escape from a stamp-mismatched `active` item, and it is required because every other route is
  closed: `backlog next` runs the same settle sequence and hits the same guard (BACK-F10), `rm`/`hold`
  refuse `active` items (BACK-F06), and `set_goal` mints a new stamp on every write so the values never
  re-converge. That state is reachable by one `drover plan` typed mid-mission, so leaving it escapable only
  by hand-editing `backlog.yml` would be a trap. Release **shall not** write a `result` — settling on a
  foreign `goal_summary` is exactly what D5 exists to prevent.
  A successful release **shall** be logged as a `backlog_item_released` event.
- **BACK-F07** — `drover backlog status` **shall** report the effective mode, its source (`run override`,
  `project config`, or `default`), the active item if any, and counts by status. `default` means **no tier
  declared a usable mode**: `config::save` omits a `backlog` stanza that is still exactly the built-in
  default, so `drover init` writes a `drover.yml` that declares nothing and a freshly initialized workspace
  honestly reports `default`. `default` is likewise reached when `drover.yml` is absent, when its `backlog`
  stanza has been trimmed (which the file's own header invites — "delete a line to fall back to the
  default"), or when a tier declares a mode drover does not ship. The mode and its source **shall** come
  from the single `effective_mode`/`resolve_mode` seam (BACK-N07), never from a second independent reader,
  so the two values can never disagree.
- **BACK-F08** — `drover backlog mode <auto|manual>` **shall** set `meta["backlog_mode"]` for the running
  herd; `--project` **shall** instead write `config.backlog.mode` to `.drover/drover.yml`.
- **BACK-F09** — The herder tick **shall** run a **backlog pass**, holding `.drover/locks/backlog.lock`
  across the entire sequence (D9), that in `auto` mode: (a) if an item is `active`, `meta["goal_set_at"]`
  still equals that item's `started_goal_at` (the D5a ownership link) **and** `meta["goal_done_at"]` is
  set, marks that item `done` with `completed_at` and `result` = `meta["goal_summary"]`, and logs
  `backlog_item_done`. If the item is `active` but the stamps differ, the goal was retargeted by hand:
  the item **shall** be left `active`, **shall not** be settled or advanced past, and the pass **shall**
  emit an action line saying so once the item's goal is stamped done. That line **shall not** be
  re-emitted on every 5-15s tick — neither while the retargeted work is still running (the pass is `Idle`
  until `goal_done_at` is set) nor after it is stamped done (the tick **shall** latch the id it reported in
  `meta["backlog_mismatch_reported"]`, re-arming when a **different** item mismatches or when any pass gets
  past the mismatch arm). The latch lives in meta, not in a `Herder` field, because two supervisors tick
  concurrently by design (§9) and only `drover backlog release` clears the underlying state. Then (b) if no item is `active` **and no goal is
  live-and-unfinished** (a goal exists whose `goal_done_at` is unset — the D5 / BACK-N03 guard), starts the
  first `pending` item — marking it `active`, logging `backlog_item_start`, and calling
  `herd::set_goal_and_brief(store, workspace, &item.title, &item.mode, Some(&item.body), Some(&item.id))`, so the **title**
  becomes the goal and the **body** is briefed (D2a), then recording the resulting `meta["goal_set_at"]`
  onto the item as `started_goal_at` before releasing the lock. A goal that is set **and** already stamped
  `goal_done_at` does **not** block a start: that is a finished hand-set objective, and taking the next
  item is the intended behaviour. `held` items **shall** be skipped — only `pending` items start.
- **BACK-F10** — `drover backlog next` **shall** perform exactly the same settle-then-start sequence as
  BACK-F09, once, regardless of mode — and **shall** report which item it started, or that there was
  nothing to start.
- **BACK-F11** — `drover up` **shall** resume an interrupted mission: if an item is `active` and either the
  store has **no goal set** *or* the live goal is one **that item owns** (`started_goal_at ==
  meta["goal_set_at"]`) **and is not stamped `goal_done_at`**, `up` **shall** set the goal to that item's
  **title** and its mode **in the same place it
  already handles `opts.goal`** (`herd.rs:809-814`), and stage 6 **shall** brief with that item's **body**
  as the detail and its **id** (BACK-F16) — **no second brief, no new brief path**. An explicit
  `up --goal` **shall** win over the resume; the resume **shall not** start a `pending` item.
  The owned-live-goal case is the commoner interruption by far — panes or the supervisor killed with
  `herd.db` intact — and scoping the resume to "no goal set" would leave it unresumable, spawning an
  orchestrator that never hears which item it is driving. It is re-briefed **without** re-writing the goal:
  a fresh `set_goal` would mint a new `goal_set_at`, forcing a re-stamp and narrowing the settle window for
  no gain. The `goal_done_at` exclusion is the boundary of that broadening: `drover goal done` leaves `goal`
  and `goal_set_at` intact, so ownership alone would resume a mission the orchestrator has already **closed
  out** and brief the fresh orchestrator with the finished item's plan body, seconds before the first tick
  settles it and starts the next one. A goal stamped done is not an interrupted mission — the ordinary
  BACK-F09 settle-then-start path takes it on the first tick.
  **The resume shall overwrite that item's `started_goal_at` with the `meta["goal_set_at"]` its own
  `set_goal` produced, under the D9 lock, re-establishing the D5a link.** Without this the resume is a
  permanent breakage, not an edge case: `set_goal` mints a fresh stamp unconditionally (`store.rs:292-293`),
  and after `drover clean` the DB is gone entirely — so the item's stored stamp could never match again and
  BACK-F09(a) would take the mismatch branch forever, making UC-6 and BACK-N09 false on the ordinary path.
- **BACK-F16** — `herd::brief_orchestrator` and `herd::set_goal_and_brief` **shall** each take **two**
  added parameters: `detail: Option<&str>` and `item_id: Option<&str>`. When `detail` is `Some`, the brief
  **shall** carry it as a clearly labelled plan block **after** the goal/team/mode lines and the BACK-F15
  standing lines. When both are `None`, the brief **shall** be today's goal/team/mode lines **unchanged in
  content and order**, plus the two unconditional BACK-F15 standing lines, and **no plan block and no item
  line** — so `drover plan`, `drover create` and the TUI palette arms gain the two standing lines and
  nothing else. *(Those two are deliberately unconditional: an orchestrator briefed through `drover plan`
  must still know `drover ask` exists, or D6's return path is dead for every non-backlog mission.)*
  `item_id` is a **parameter, not a lookup** — `brief_orchestrator` must not read `backlog.yml`, which
  would force it to re-derive which item is active and duplicate the D5a stamp check. Its callers already
  know the id: `backlog_pass` (BACK-F09) and `up`'s resume (BACK-F11).
- **BACK-F12** — `drover ask "<question>" [--as <agent>]` **shall** send a message of kind `question` from
  the agent named by `--as` to `SUPERVISOR_ID`, registering the supervisor first if needed, and **shall**
  log a `question_asked` event naming that agent. It **shall** refresh the asker's heartbeat
  (`touch_agent`), as every other agent-facing verb does — the answer is asynchronous by design, so an
  agent that has just proved it is alive by asking is then expected to go quiet, and an unrefreshed
  heartbeat gets it nudged and eventually respawned by the stale sweep. Registration of the supervisor
  **shall** be a single transactional upsert on the fixed id: `ask` is the first verb to register it from
  outside the supervisor process, and `register_agent_unique`'s suffix fallback turns a lost cold-start
  race into a permanently archived `drover-2` phantom. `--as` is **self-declared and unverified**, exactly as in
  D8a — drover has no ambient caller identity, so every agent verb takes it explicitly (`Send { from, .. }`
  `main.rs:89-91`, `Receive { id }` `:103`, `Claim { agent, .. }` `:220`). With `--as` omitted it **shall**
  default to the online orchestrator — resolved as `store.list_agents(false)` filtered by
  `roles::canonical_role` (`roles.rs:7-13` is a pure string mapper, and `Herder::find_by_role` is private),
  exactly as `brief_orchestrator` does at `herd.rs:45-49` — and **shall** error if none is online rather than silently attributing the question to `drover` (which would make BACK-F14's reply go
  `drover → drover`).
- **BACK-F13** — `drover inbox [--json]` **shall** list **unanswered** messages **of kind `question`**
  addressed to `SUPERVISOR_ID`, newest last, showing message id, sender, age and full content. Kind-scoping
  is required, not cosmetic: `drover` is a permanently active registered agent (`herd.rs:26-38`, touched
  every tick at `:198`), `broadcast_message` excludes only the sender (`store.rs:643-648`), and the shipped
  orchestrator doctrine mandates a broadcast at every goal completion (`roles/orchestrator.md:50-51`), so an
  unscoped inbox would accumulate one `@all` note per completed item until somebody read the supervisor's
  mail.
- **BACK-F13a** — **A question is closed by being answered, not by being read.** The message row **shall**
  carry a separate terminal column, `messages.answered_at`, added with the additive `ensure_column` pattern
  (`store.rs`) so existing databases upgrade in place. `inbox` **shall** scope on
  `kind = 'question' AND answered_at IS NULL`; `reply` **shall** stamp `answered_at` and **shall** refuse a
  question that already carries one. `read_at` keeps its single meaning — *delivered to the recipient* — and
  ordinary delivery **shall not** close a question. This is not hypothetical: `drover` is a fully registered
  agent, so `drover receive drover` is a legal command, and `deliver_messages` (`main.rs`) calls `mark_read`
  on every unread row addressed to it. While the inbox was scoped on `read_at`, that one command silently
  destroyed every open question — they vanished from `drover inbox`, unanswered and unrecoverable, and
  `reply` then refused them as already answered. The earlier claim that "nothing drains the supervisor's
  mailbox" was false and is withdrawn.
- **BACK-F13b** — Because `drover receive drover` is that legal command, the remedy it prints for a
  `question` **shall** be the one that closes it: `drover reply <id> "<text>"`. `print_received`'s generic
  arm prints `drover send <receiver> <from> "<response>"`, and `send` writes a plain note — no `reply_to`,
  no `answered_at` — so an operator obeying it delivers an answer the asker cannot thread AND leaves the
  question open in `drover inbox`, where the next operator can answer it a second time.
- **BACK-F14** — `drover reply <message_id> "<text>"` **shall** send the text from `SUPERVISOR_ID` to the
  original sender with `reply_to` set to that message id, mark the question **answered** (BACK-F13a), and log
  `question_answered`. It **shall** refuse any id that is not an **unanswered** message **of kind
  `question`** addressed to the supervisor. If the original asker is no longer active, `reply` **shall** fail
  naming that agent and **shall not** mark the question answered. `cmd_reply` does not call `send_message`:
  it delivers through `Store::answer_question`, whose `require_active_agent(asker)` runs **inside the same
  transaction as the `answered_at` stamp**, so a departed asker aborts and rolls back the stamp, the
  delivery and the event together — leaving the question answerable once the agent re-joins. That guard also
  carries the "no longer active" wording; `cmd_reply` wraps the call neutrally, because `answer_question` can
  equally fail in the write layer with the asker perfectly active.
- **BACK-F17** — Starting a backlog item **shall** re-arm the settle prod. The existing prod (`herd.rs:331`)
  is latched by `all_done_notified`, a **process** field set once and never reset (its only four
  occurrences are `herd.rs:155`, `:188`, `:331`, `:359`), and both tick drivers construct one `Herder`
  outside the loop (`herd.rs:1061`, `tui/mod.rs:68`) — so without this it fires for the first item of a
  process and never again, i.e. never for the multi-item runs this slice exists to create. The re-armed
  prod **shall** be keyed off `meta` rather than a process field — mirroring `momentum_pass`'s meta-backed
  cooldowns (`herd.rs:452-472`), which are meta-backed precisely so concurrent supervisors agree.
  Concretely: **`all_done_notified` is removed**; the latch becomes `meta["settle_prodded_for"]`, holding
  the id of the last item prodded, overwritten whenever the pass marks a new item `active` — so the prod
  fires at most once per item. **While an item is `active`**, the settle test **shall** count only tasks
  created since that item's `started_goal_at`, **not** `task_counts`, which is global (`store.rs:1126`
  groups over the whole `tasks` table) and would otherwise report "every task is settled" the instant a
  fresh item is briefed with zero tasks of its own. **With no active item — including a workspace that has
  no `backlog.yml` at all — the prod shall keep today's global `task_counts` semantics unchanged**, so
  BACK-N02 continues to hold. (Removing the process field is itself observable in a backlog-less workspace:
  today a restarted supervisor re-prods, whereas a meta latch would not. The `settle_prodded_for` key is
  therefore only consulted when an item is `active`.)
- **BACK-F15** — The orchestrator's brief (`herd::brief_orchestrator`) **shall** gain **two unconditional
  standing lines**, present whether or not `detail`/`item_id` are supplied (BACK-F16): use
  `drover ask --as <you>` when genuinely blocked on something only the operator can decide; and pass
  `--as <you>` when adding backlog items (D8a). It **shall** additionally emit **one conditional line**,
  only when `item_id` is `Some`: that item's id plus the instruction to re-read its full body via
  `drover backlog show <id>`. The conditional line exists so an orchestrator that loses the body from its
  own context mid-mission can recover it without the operator.
  Separately, `cmd_join` **shall** print the active backlog item's id and the `drover backlog show <id>`
  pointer beneath the `GOAL:` line it already prints (`main.rs:538-541`) — this is the **only** thing that
  covers respawn, because `Herder::respawn` never briefs (`herd.rs:505-604`; it injects only the join
  command at `:568`), so a respawned orchestrator would otherwise see the title and nothing else.
  It **shall** offer that pointer only when the active item **owns the live goal** — the same
  `started_goal_at == meta["goal_set_at"]` comparison D5a defines and `backlog release` makes. When an item
  is `active` but does not own the live goal, `cmd_join` **shall** say so instead of pointing at it: the
  pointer is a respawned orchestrator's only source of truth, so naming the wrong item's body is worse than
  naming none. Two boundaries of that rule:
  - Ownership **shall** additionally require `meta["goal_done_at"]` to be **unset**, the same pairing
    `resume_goal` and `heal_interrupted_start` make. `drover goal done` leaves `goal` and `goal_set_at`
    untouched, so the stamps still match a mission already recorded complete until a `backlog_pass` settles
    the item — which never happens in manual mode, and is unbounded whenever the supervisor is down. In that
    state `cmd_join` **shall** name the item, say the goal is already recorded complete, and emit no
    `drover backlog show` pointer.
  - The disowned wording **shall** depend on what `cmd_join` actually printed: it prints a `GOAL:` line only
    when `store.goal()` is `Some`, so "work from GOAL above" is only permitted in that case. With no goal
    (never set, or wiped by `drover clean`, which drops `herd.db` and leaves `backlog.yml`) it **shall**
    say there is no live goal and name the remedies (`drover up`, `drover backlog release <id>`).
  - **The complete-goal caveat is not the item's to carry.** The clause above corrects the reader through
    the *item* line, so it reaches only the state in which an item owns the goal. `drover goal done`
    leaves `goal` and `goal_set_at` untouched, so `cmd_join` keeps printing the closed-out text as `GOAL:`
    in every other state too — above all with **no backlog at all**, the ordinary shape for a herd that
    never used one and for one whose queue has drained. Therefore: whenever `cmd_join` prints a `GOAL:`
    line and `meta["goal_done_at"]` is set, it **shall** say beneath that line that the goal is already
    recorded complete and is not the joiner's assignment — **except** where the item line already says so
    in the item's own terms, which must not be duplicated. Correspondingly, the disowned wording **shall
    not** instruct the joiner to "work from GOAL above" when that goal is complete. Without this a
    respawned orchestrator reads a finished mission as its live assignment and redoes the work — the same
    failure the ownership rule exists to prevent, in the cases the item line does not reach.

### Non-functional

- **BACK-N01** — **The file is the single source of truth.** The backlog **shall not** be mirrored into
  `herd.db`. No backlog state may be reconstructed from the database.
- **BACK-N02** — **A workspace with no `backlog.yml` behaves exactly as drover does today**, save for the
  BACK-F15 standing brief lines. An absent file **shall** be read as an empty backlog and the backlog pass
  **shall** be a no-op; the only permitted behavioural difference is the **two unconditional** standing lines, whose
  addition **shall** be the sole update required to any existing brief assertion.
- **BACK-N03** — **The backlog never touches a goal it did not set, in either direction** (D5/D5a): with a
  live, not-done goal and no `active` item the pass **shall** do nothing; and an `active` item whose
  `started_goal_at` no longer matches `meta["goal_set_at"]` **shall not** be settled, advanced past, or
  given a `result`.
- **BACK-N04** — **The tick never fails because of the backlog.** Any error in the backlog pass — missing
  file, malformed YAML, lock contention, unwritable directory — **shall** degrade to a returned action
  string and a logged event; the tick **shall** continue and **shall not** panic.
- **BACK-N05** — **Writes are crash-safe, and no writer's work is ever silently discarded** (D9): one guard
  is held across `load → settle → mark-active → save → set_goal_and_brief → stamp started_goal_at → save →
  release`, `save` never locks on its own, and each file write is committed by atomic rename. A
  killed writer **shall** leave either the previous file or the new one, never a truncated one.
  **The lockfile is advisory and best-effort** — `create_new` makes *acquisition* atomic, but breaking a
  lock left by a crashed writer is inherently {observe, unlink, recreate} and **cannot** be made atomic with
  `std::fs` alone (BACK-N08 forbids the dependency that could). What **shall** hold instead is the guarantee
  that actually protects the data, stated as a bound rather than a closure: `save` **shall** revalidate that
  the guard still owns the lock immediately before its rename and **shall** fail loudly and retryably if the
  lock was broken as stale while the pass was in flight, so a writer displaced **before** that check
  **shall not** overwrite its successor's commit. The check and the rename are two syscalls and nothing
  fuses them, so a guard preempted **between** them can still overwrite a successor's commit: what the check
  buys is that the exposure shrinks from the whole pass to one scheduling gap. That residual gap is
  unreachable while no pass holds the lock longer than the 60s stale window, which is the precondition the
  design actually relies on (D9). Under two concurrent supervisors — the normal configuration, since
  `drover up` spawns a dash pane alongside the herd loop — the pass-wide guard makes the second observer see
  the `active` item and no-op, so exactly one `backlog_item_start` and exactly one brief per item is the
  **expected** outcome; in the residual case where a stale break races (only reachable when a holder has held
  the lock for longer than the 60s stale window), the displaced pass **shall** abort at its `save` rather
  than corrupt the file.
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
- **BACK-N11** — **At most one item is `active` in a file.** Loading a `backlog.yml` carrying two `active`
  items **shall** be an error (BACK-N06) naming both ids, not a silent first-wins; `save` **shall** refuse
  to write one. `backlog.yml` is hand-editable, and the settle and stamp steps operate on the first
  `active` item in file order, so a second one is settled on another item's summary rather than rejected.
  In memory the model **shall** hold the same line at the one method that could cross it: a transition
  into `active` while a DIFFERENT item is `active` **shall** be refused, naming both ids. That is a guard
  on a method, not a type-level invariant — `items`, `Item::status`, `find_mut` and `push` are all
  unguarded on purpose — so the file boundary above remains the gate.
- **BACK-N12** — **Fields sit in their phase, in the file too.** Loading or saving a `backlog.yml` in
  which a non-`active` item carries `started_goal_at`, or a non-`done` item carries `completed_at` or
  `result`, **shall** be an error (BACK-N06) naming the item and the field. The in-memory mutations all
  self-heal (BACK-F02), but a hand edit is the one route that reaches drover unhealed, and an unchecked
  stale `started_goal_at` mis-drives the D5a ownership comparison while a stale `result` renders a
  completed run's summary on a queued item.
- **BACK-N13** — **A refusal names a remedy that exists.** BACK-N10/N11/N12 are raised by the loader, and
  every drover verb loads the backlog before doing anything, so no verb can clear them. Those messages
  **shall** direct the operator to edit the file by hand rather than to a verb that cannot run. BACK-N14
  is the one exception, and names the remedy that does exist for it: upgrade drover.
- **BACK-N14** — **A file from a newer drover is refused, not misread.** Loading a `backlog.yml` whose
  `version` exceeds the schema version this drover understands **shall** be an error (BACK-N06) naming the
  file and both versions — the file's and this drover's — and telling the operator to upgrade drover — the one loader refusal whose
  remedy is *not* a hand edit. `save` **shall** mirror it: writing a file at a version this drover could
  not read back would wedge the workspace with a file drover itself produced. Unknown *keys* are not
  covered by this; only the declared `version`.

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
 drover backlog release ─┤
 drover backlog mode ────┘        (one guard per operation; save = atomic rename only, D9/BACK-N05)
                                         │
                                         │
 Herder::tick (herd.rs)                  ▼
   1 expired leases                 backlog_pass()
   2 stale agents / respawn          ├─ effective_mode(store, workspace)  ← one seam (N07)
   3 all-settled → prod orchestrator │    meta["backlog_mode"] → config.backlog.mode → "auto"
   4 momentum_pass                   ├─ settle: stamps MATCH and goal_done_at set → item.done, result = goal_summary
                                         │            (stamps differ → refuse + action line, D5a)
 → 5 backlog_pass          NEW       └─ start:  next PENDING (held skipped)
                                                → set_goal_and_brief(title, mode, Some(body), Some(id))
                                                → stamp started_goal_at → save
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
   drover ask "<q>" --as <agent>
                       → messages(kind=question, to=drover)  + events(question_asked)
   drover inbox        → messages where to_agent = drover AND kind = question
                         AND answered_at IS NULL
   drover reply <id>   → messages(to=asker, reply_to=<id>)   + events(question_answered)
                         + stamp <id> answered_at
```

**Placement.** A new `src/backlog.rs` owns the file model, load/save, and the pure ordering/status
transitions. `herd.rs` gains `backlog_pass` (step 5 of `tick`) plus `effective_mode`, the `detail`
parameter on `brief_orchestrator`/`set_goal_and_brief` (BACK-F16), and the `up` resume branch — calling
into `backlog.rs` the same way `momentum_pass` calls into `store`. `main.rs` gains the `backlog`
subcommand group and the three channel verbs. `config.rs` gains a `BacklogConfig` stanza. `store.rs`
gains `KIND_QUESTION`, the additive `messages.answered_at` column with its `answer_question()`
transaction (BACK-F13a), and a `questions_for_supervisor()` query. **`tasks`, task claiming, leases
and review are untouched.** So is GUI *behaviour*: the only non-version line the slice writes under
`gui/` is three `answered_at: None,` fields in `gui/src-tauri/src/dto.rs`'s `#[cfg(test)]` fixtures,
which the new `MessageRecord` column forces on every struct literal in the tree.

**Why the pass is step 5.** It must run after the settle-detection in step 3, so a herd that finished
its tasks in the same tick has already been prodded to close the goal out; and after `momentum_pass`, so
an item is never advanced on a tick that also diagnosed a bottleneck in the item being abandoned.

## 7. File format

`.drover/backlog.yml`:

```yaml
version: 1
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
    started_goal_at: 1753000105000   # meta["goal_set_at"] when this item set the goal (D5a)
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
uses. `started_goal_at` is present only while an item is `active`; `result` and `completed_at` are absent
until completion, and a transition off `done` removes them again — the absence is re-established on the
way out of a phase, not only before it is first entered (BACK-F02/BACK-N12). There is deliberately **no file-level `mode` key** — mode resolution is
`meta["backlog_mode"]` → `config.backlog.mode` → `"auto"` (D4), and a third tier readable here but
specified nowhere would be a dead field of exactly the kind D2's rationale rejects. Ordering in `items`
**is** the queue order; `status` is orthogonal to it, so `move` and `hold` compose without a separate
priority field.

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
- **`reply` is scope-checked.** It refuses any id that is not an unanswered `question` addressed to the
  supervisor, so it cannot be used to forge a message from `drover` to an arbitrary agent (BACK-F14).
- **`.drover/` remains gitignored** (`init.rs:55`), so the backlog is local and unversioned by default.
  Making it versioned is an operator choice, not a drover behaviour — see §13.

## 9. Durability & failure modes

| Failure | Behaviour |
|---|---|
| `backlog.yml` absent | Read as an empty backlog. Pass is a no-op. Today's drover, exactly (BACK-N02). |
| `backlog.yml` malformed | Load errors naming the file and the parse location — or, for a duplicate-id, two-`active` or out-of-phase-field file, the offending ids and fields. CLI verbs fail loudly; the tick logs **one** action string and continues. The file is **never** rewritten from a failed parse (BACK-N06). |
| A pass error that only a hand edit can clear (any of the rows above) | Reported **once**, not once per tick. The tick renders the FULL `anyhow` chain (`{:#}` — the parse location and the OS errno are in the cause, and `{}` drops them), names the next step, and latches the rendered chain in `meta["backlog_error_reported"]`. A **different** error re-arms the report; so does the first pass that succeeds. Same rationale as the `StampMismatch` latch (BACK-F09): the condition is permanent, the tick is every 5-15s, and the chronicle is a human-read surface. |
| Duplicate ids in the file | Load error (BACK-N10); `save` refuses to write one. |
| Two `active` items in the file | Load error naming both ids (BACK-N11); `save` refuses to write one. Only a hand edit can clear it — every verb loads first (BACK-N13). |
| A field outside its phase in the file (`started_goal_at` on a non-`active` item; `completed_at`/`result` on a non-`done` item) | Load error naming the item and the field (BACK-N12); `save` refuses to write one. Only a hand edit can clear it (BACK-N13). |
| `version` newer than this drover understands | Load error naming the file and the version found, telling the operator to upgrade drover (BACK-N14) — the one load failure a hand edit is the wrong answer to, since the file may use fields this drover would drop. `save` refuses to write one for the same reason. |
| Lock held by another writer | Retry briefly, then fail with a clear message. A stale lock older than the timeout is broken and reported. |
| Writer killed mid-write | Temp file is orphaned; the real file is either the old or the new one, never partial (BACK-N05). |
| Start interrupted between its two commits (item `active`, `started_goal_at` unset) | **Self-healing across the whole window, on proof of ownership.** One commit is not available — the stamp IS `meta["goal_set_at"]`, which does not exist until `set_goal` mints it, after the item must already be `active` on disk. Both the pass and `drover up`'s resume re-establish the D5a link before deciding anything, and the window has two halves needing different proof. **After** the goal write, `meta["goal"]` is exactly the item's title: adopt the live `goal_set_at`. **Before** it — the earlier and longer half, from the first save through the `goal_done_at`/`goal_summary` deletes — there is no goal to adopt, and the proof is the `backlog_starting_item` meta record written under the lock immediately before that first save: the start is **re-driven** (goal published, orchestrator briefed, result stamped). Both halves log `backlog_item_restamped`. An unstamped `active` item beside another goal **and** with no start record naming it is a hand edit, not an interruption: it stays on the stamp-mismatch branch rather than being settled on a stranger's summary or having a goal re-driven over the operator's, and `drover backlog release` is the escape. Neither half decides on a proof it cannot trust: a title is not unique to the item that wrote it (two items may share one), and `set_goal` is two autocommits, so the first half additionally requires `goal_done_at` unset and a live `goal_set_at`, and falls through to the second proof rather than adopting the previous same-titled mission's stamp or stranding a half-written goal write. **After `drover clean`** neither proof survives — the start record and the goal both went with the DB — so the pass heals nothing and, having no goal to settle, returns `Idle`: silent, not a mismatch advisory. Recovery is still automatic through the other door: `drover up` resumes an active item whenever no goal is set, re-publishing the goal and re-stamping the item. `drover backlog release` is the escape for an operator who wants it requeued instead. |
| A settle that cannot be persisted | `backlog_item_done` is logged **after** the save that makes it true, never on the in-memory mutation — nothing retracts a chronicle event, so an unwritable `.drover/` would otherwise republish "item done" every tick while the file still showed the item `active`. Same rule as `backlog_item_start`. |
| Item `active` but herd has no goal (post-`clean`, post-crash) | `drover up` re-briefs it **and re-stamps its `started_goal_at`** (BACK-F11) — mandatory, since `clean` deletes the DB and the old stamp could never match again. The tick does not silently restart it, so a mission is never re-briefed twice by two different paths. |
| Orchestrator never runs `goal done` | The item stays active — correct. The nagging comes from **BACK-F17's re-armed per-item prod**: the pre-existing settle prod (`herd.rs:331`) is latched one-shot per supervisor *process*, so it covers only the first item of a run and cannot be relied on here. |
| Goal retargeted by hand while an item is `active` | The item's `started_goal_at` no longer matches `meta["goal_set_at"]`, so the settle step refuses (D5a/BACK-N03): the item is neither completed nor skipped, and, once the goal is stamped done, the pass says so in an action line. Recover with `drover backlog release <id>` (BACK-F18), which returns the item to `pending` and clears its stamp — `backlog next` runs the same settle sequence and hits the same guard, and `rm`/`hold` refuse `active` items, so `release` is the only escape. |
| Orchestrator offline when an item starts | `set_goal_and_brief` returns `false` (no orchestrator found, `herd.rs:50`). The goal **is** set; the item **is** active; the pass logs that the brief was not delivered. `drover up`'s brief stage and `brief_orchestrator` cover the eventual join. |
| Backlog emptied while an item is active | Nothing happens; the active item runs to completion. |
| Two supervisors on one workspace | **Normal, not exceptional** — drover explicitly supports it (`herd.rs:5-7`) and `drover up` spawns a dash pane beside the herd loop, so two `Herder`s tick concurrently. The backlog pass is made safe by holding `.drover/locks/backlog.lock` across the whole settle-then-start sequence (D9/BACK-N05): the second supervisor's pass observes the `active` item and no-ops. The lock itself is advisory — a stale break cannot be made atomic with `std::fs` — so the backstop is that `save` revalidates ownership before its rename and refuses to commit if the guard was displaced. That backstop bounds the exposure rather than closing it — the check and the rename are two syscalls — and the thing that makes displacement unreachable rather than merely narrow is keeping a pass inside the 60s stale window. |

## 10. Command surface (new — additive, backward-compatible)

```
drover backlog add "<title>" [--body <text> | --file <path>] [--mode plan|create] [--as <agent>]
drover backlog list [--json] [--all]
drover backlog show <id>
drover backlog rm <id>
drover backlog move <id> <position>
drover backlog hold <id>
drover backlog resume <id>
drover backlog release <id>
drover backlog next
drover backlog status
drover backlog mode <auto|manual> [--project]

drover ask "<question>" [--as <agent>]
drover inbox [--json]
drover reply <message_id> "<text>"
```

No existing verb changes signature. `drover up` gains resume behaviour (BACK-F11) but no new flag —
the per-run mode override is `drover backlog mode`, which needs no restart (BACK-N07).

## 11. Testing strategy & traceability

Unit tests live beside their modules; CLI behaviour is covered by the existing `assert_cmd` integration
harness (`tests/cli.rs`). **Fixture note, since the helpers are not shared:** `herd.rs` has `tmp_store`
and `tmp_workspace` but both are private to `mod herder_tests` (`herd.rs:1077,1080,1220`) and unreachable
from a new module; `store.rs` uses `open_tmp` (`:1259`) and `tmp_db` (`:1293`). `backlog.rs` therefore
needs its own tempdir fixture — or the plan may lift the two `herd.rs` helpers to `pub(crate)` as an
explicit task. Whichever the plan picks, it must say so rather than assume a shared helper exists.

| T-## | Requirement(s) | Test |
|---|---|---|
| T-01 | BACK-F01, N01 | Round-trip a backlog through `save`/`load`; assert the file exists at `.drover/backlog.yml` and that no backlog row appears in any `herd.db` table. |
| T-02 | BACK-F02, N10 | Item id shape (`b-` + 6 base36); a file with duplicate ids fails to load. |
| T-02b | BACK-N11, N13 | A file with two `active` items fails to load and fails to `save`, naming both ids and the file, saying which side refused, and directing the operator to edit the file rather than to a verb that would itself have to load it. |
| T-02c | BACK-F02, N12 | A file with `completed_at`/`result` on a non-`done` item, or `started_goal_at` on a non-`active` item, fails to load and fails to `save`, naming the item and the field; the legal shapes still load — `done` with settlement fields, `active` with a stamp, **and a `done` row carrying neither**, since the pinning runs in one direction only (BACK-F02). |
| T-02d | BACK-F02, N11 | `set_status` refuses a transition into `active` while a different item is active, naming both ids; every mutation route normalises the pinned fields: `release` and `set_status` off `done` drop `completed_at`/`result`, `set_status` and `start_next_pending` into `active` drop a stale `started_goal_at`, and `set_status` refuses `done` outright since it has no `completed_at` to supply. |
| T-02e | BACK-N14 | A file whose `version` exceeds `SCHEMA_VERSION` fails to load, naming the file and the version; `save` refuses to write one and leaves neither the file nor a temp behind. |
| T-03 | BACK-F03 | `add` with `--body`; with `--file <path>`; with `--file -` and piped stdin (`assert_cmd`'s `.write_stdin`); and with neither flag, where the body becomes the title **and the command returns without reading stdin**. `--mode` honoured; item appends at the end. |
| T-03b | BACK-F03, D8, D8a | `add` with no `--as` → `created_by == "drover"` and status `pending`; `add --as orchestrator-1` → `created_by` recorded and status **`held`**. |
| T-04 | BACK-F04, F05 | `list` hides `done` without `--all`; `--json` parses and carries every field; `show` prints the full body and the result when done. |
| T-05 | BACK-F06 | `move` reorders; `hold`/`resume` flip status; `rm` deletes; all four refuse the `active` item where specified. |
| T-05b | BACK-F18 | `backlog release` on a stamp-mismatched `active` item → status `pending`, `started_goal_at` cleared, **no `result` written**; on an `active` item whose stamp still matches → refused, naming `goal done`/`backlog next`. |
| T-06 | BACK-F07, F08, N07 | `effective_mode` resolves meta → config → default, in that order; `backlog mode` writes meta, `--project` writes config; `status` names the source it used. |
| T-07 | BACK-F09, D2a | Tick with an active item, matching stamps and `goal_done_at` set → item done, `result` == `goal_summary`, `backlog_item_done` logged with the item id; next pending becomes active, **`store.goal()` equals that item's `title` — never its `body`** — mode set from the item, `goal_done_at` cleared, `started_goal_at` recorded, `backlog_item_start` logged with the item id. |
| T-07b | BACK-F09, D8 | Tick in `auto` mode where the only non-done items are `held` → nothing starts and no `backlog_item_start` is logged; flipping one to `pending` via `backlog resume` starts it on the next tick. |
| T-07c | BACK-F16, F15 | `brief_orchestrator(.., None, None)` is pinned against a **post-BACK-F15 literal**: the goal/team/mode prefix unchanged in content and order, the **two unconditional** standing lines present, and **no plan block and no item line**. With `Some(body), Some(id)`: the same text plus the conditional item line and a labelled plan block containing the body verbatim. |
| T-07d | BACK-F09, N03, D5a | Active item, then the goal is retargeted (`set_goal` bumps `goal_set_at`), then `goal_done_at` is stamped → the item stays `active`, gains **no** `result` and **no** `completed_at`, the next pending item does **not** start, and the pass emits an action line. |
| T-07e | BACK-F17 | A second item is started and its work settles → the orchestrator is prodded again, proving the prod is not latched to the `Herder` process. Also: immediately after a fresh item is briefed with zero tasks of its own, **no** premature "every task is settled" prod fires despite older items' tasks all being `done`. |
| T-08 | BACK-F09 | Tick with an active item and **no** `goal_done_at` → no change at all. |
| T-09 | BACK-N03, D5 | Tick with a live non-done goal and **no** active item → pass is a no-op; the goal is not overwritten. |
| T-10 | BACK-F09, D4 | Tick in `manual` mode with a pending item and an idle herd → nothing starts. |
| T-11 | BACK-F10 | `backlog next` in `manual` mode settles and starts exactly one item, and reports which. |
| T-12 | BACK-F11, N09, D2a | **Unit-level, at a named seam** — `herd::up` cannot run in the harness (it takes a host *name*, resolved at `herd.rs:831` by shelling out to real `herdr`/`tmux`, spawns real agent CLIs, and sleeps in `wait_ready`; no test calls it). The plan **shall** extract the resume *decision* — `fn resume_goal(store, backlog, opts_goal) -> Option<(title, mode, body)>` — called from the `opts.goal` site at `herd.rs:809-814`, returning `Option<(id, title, mode, body)>` — and test its **six** branches: active item + no goal → that item's id/title/mode/body; active item + explicit `--goal` → `None` (explicit wins); no active item → `None`; active item + a goal it does **not** own → `None` (the fixture **shall** isolate that from a stamp mismatch — `started_goal_at = Some(1)` against a freshly minted `goal_set_at` tests the mismatch arm, not this one); active item + a goal it **does** own but already stamped `goal_done_at` → `None` (BACK-F11's exclusion — a closed-out mission is not an interrupted one); and **the re-stamp — after the resume, the item's `started_goal_at` equals the new `meta["goal_set_at"]`, so the item settles normally on the next `goal done`**. Extracting a decision function does not breach BACK-F11's "no new brief path", which constrains brief *sends*. `up` itself stays manually verified. |
| T-13 | BACK-N02, F17 | A workspace with no `backlog.yml`: tick returns no backlog actions and the store's goal is unchanged; and the settle prod still fires on today's **global** `task_counts` semantics, unaffected by BACK-F17's per-item scoping. |
| T-14 | BACK-N04, N06 | Malformed YAML → `load` errors naming the file; the tick returns an action string, does not panic, and the file is byte-identical afterwards. |
| T-15 | BACK-N05, D9 | Two **guard-holding** writers (each `lock → load → mutate → save → release`) leave a parseable file containing both writers' items; `save` called without a guard does not compile; a simulated mid-write abort leaves the prior file intact; a lockfile older than the 60s stale window is broken and reported. |
| T-15b | BACK-N05, D9 | **Two concurrent backlog passes** over one workspace produce exactly **one** `backlog_item_start` and exactly **one** brief message — the losing pass observes the `active` item and no-ops. Additionally, a guard whose lock was broken as stale mid-pass **fails its `save` loudly** and leaves the successor's committed `backlog.yml` byte-identical. |
| T-16 | BACK-F12, D7 | `ask --as coder-1` registers the supervisor if needed, writes a `question`-kind message to `drover`, and logs `question_asked` whose agent is **`coder-1`**; with `--as` omitted it attributes to the online orchestrator, and errors when none is online. |
| T-17 | BACK-F13 | `inbox` lists only unanswered **`question`-kind** messages addressed to the supervisor; a `@all` broadcast that reached `drover` is **excluded**; `--json` parses. |
| T-17a | BACK-F13a | `drover ask`, then `drover receive drover` (a legal command — `drover` is a registered agent), then `drover inbox`: the question is still listed and still answerable, and the answered row carries `answered_at` while `read_at` is set independently by the delivery. |
| T-17b | BACK-F13b | `drover receive drover` on an open question prints `drover reply <id>` and **does not** print a `drover send drover <asker>` hint. |
| T-18 | BACK-F14 | `reply` threads via `reply_to`, marks the question answered, logs `question_answered`, and refuses (a) an unknown id, (b) a message not addressed to the supervisor, (c) an already-answered one, (d) **a non-`question`-kind message addressed to the supervisor**; and (e) when the asker is no longer active, fails naming that agent and leaves the question **unanswered** (`read_at` is untouched by `cmd_reply` — a question already delivered by `drover receive drover` stays read, and is still answerable). |
| T-19 | BACK-F15 | Asserted on the **`(None, None)`** brief: it contains the two unconditional lines — `drover ask --as` and the `--as <agent>` backlog instruction — and **no** item line. With `item_id = Some(id)`: the conditional line carries that id and the `drover backlog show <id>` pointer. Separately, `cmd_join` prints the active item's id and pointer beneath `GOAL:` **only while that item owns the live goal**; with a stamp that does not match `meta["goal_set_at"]` — including when there is no live goal — it says so and emits no `drover backlog show` pointer. Three further cases: matching stamps with `goal_done_at` set (via `goal set` then `goal done`) name the item as already-complete and emit no pointer; a stamped item with no goal at all, and the same state reached through `drover clean --force`, say "there is no live goal" and never say "GOAL above". And two for the cases that item line does not reach: with **no `backlog.yml` at all**, `goal set` → `goal done` → `join` prints the `GOAL:` line, says the goal is already recorded complete and prints no `BACKLOG ITEM` line — while a merely live goal draws no such caveat; and a **disowned** item over a completed goal says the goal is complete and never says "work from GOAL above". |
| T-20 | BACK-N08, D9 | `cargo build --no-default-features --features cli,tui` links, **and `cargo build --no-default-features` (lib alone, no `fs2`) links** — the configuration D9's std-only lock rationale actually rests on, and safe to assert since the bin is `required-features = ["cli", "tui"]` (`Cargo.toml:9-12`). `Cargo.toml`'s dependency list is unchanged. |
| T-21 | BACK-F01, N09, F11 | End-to-end: seed a backlog with an `active` item, run `clean`, assert `backlog.yml` is byte-identical and still loads; then resume and assert the item's `started_goal_at` was re-stamped and the item **settles normally** on the next `goal done` — the regression this whole D5a/F11 interaction exists to prevent. |
| T-22 | — | Joined gate: `cargo test`, `clippy --all-targets -D warnings`, `cargo fmt --check`, lean build — all green, plus `./gate.sh`. |

## 12. Module layout

| File | Change |
|---|---|
| `src/backlog.rs` | **New.** `Item`, `Status`, `Backlog`; `lock(workspace) -> BacklogGuard` (RAII; removes the lockfile on drop; breaks a lock older than 60s and reports it); `load(&guard)` / `save(&guard, ..)` — **atomic temp+rename only, never self-locking** (D9); `add`, `remove`, `move_to`, `set_status`, `release`, `next_pending`, `active`, `settle_active`. Pure model + IO; knows nothing about `Store` or `Herder`. |
| `src/herd.rs` | `backlog_pass` (tick step 5), `effective_mode`, the re-armed per-item settle prod (BACK-F17), `resume_goal` (returning `Option<(id, title, mode, body)>`) + its call site in `up`, **including the `started_goal_at` re-stamp** (BACK-F11/T-12), the `detail: Option<&str>` and `item_id: Option<&str>` parameters threaded through `brief_orchestrator`/`set_goal_and_brief` (BACK-F16, existing callers pass `None, None`), and the standing brief lines (BACK-F15). Removes the `all_done_notified` field (BACK-F17). |
| `src/store.rs` | `KIND_QUESTION`, `questions_for_supervisor()` (kind- and `answered_at`-scoped, BACK-F13/F13a), `messages.answered_at` + `answer_question()` (BACK-F13a/F14) — **not** a bare stamper: one `BEGIN IMMEDIATE` transaction doing the `answered_at IS NULL` CAS, `require_active_agent(asker)`, the threaded delivery and the `question_answered` event, all-or-nothing — and a way to count tasks created since a timestamp for BACK-F17 — `task_counts` (`store.rs:1126`) is global and cannot serve it. `mark_read` already exists (`store.rs:682`, `&[i64]`). |
| `src/config.rs` | `BacklogConfig { mode }` + a `backlog` field on `MainConfig`, defaulted and documented in the starter `drover.yml`. |
| `src/main.rs` | `Backlog` subcommand group (incl. `release`, BACK-F18) + `Ask`/`Inbox`/`Reply` verbs and their `cmd_*` impls, plus `active_item_pointer` — the ownership + `goal_done_at` decision behind the active-item id and `backlog show` pointer under `cmd_join`'s `GOAL:` line (BACK-F15) — and `goal_is_complete`, the shared `meta["goal_done_at"]` read that both that decision and `cmd_join`'s complete-goal caveat use, so the caveat reaches the states with no owning item to carry it — and the `question`-kind arm of `print_received`, which names `drover reply <id>` rather than the generic `drover send` hint. |
| `src/lib.rs` | `pub mod backlog;` |
| `docs/`, `README.md`, `QUICKSTART.md`, `CHANGELOG.md` | Document the verbs, the file, and the modes. |
| `gui/` | **No behaviour, no frontend, no deck surface** (P4c) — but two mechanical changes. (1) `gui/src-tauri/src/dto.rs`: three `answered_at: None,` lines inside its `#[cfg(test)]` fixtures, forced by the new `messages.answered_at` column (BACK-F13a), because a `MessageRecord` struct literal must name every field. No non-test line moves. (2) The v0.9.0 bump touches **five** files under `gui/` — `gui/src-tauri/Cargo.toml` (its own `version`, line 3), its `Cargo.lock` (it depends on drover by path, line 15), `gui/src-tauri/tauri.conf.json`, `gui/ui/package.json` and `gui/ui/package-lock.json` — the same set the v0.8.0 bump (`5dd6ef0`) moved. |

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
   cheap interim is **two** lines in two files, not one: `announcer.rs`'s `SPOKEN_KINDS` allow-list
   (`:143`, filtered `:502`) governs *whether* it speaks, but the words come from `verb_of` in `dto.rs`,
   whose `_` arm falls through to `("PULSE", "v-dim")` (`dto.rs:43`). Allow-listing alone would announce a
   blocking question as *"Orchestrator. Pulse."* — precisely the misdescription `VOX-N03`'s single-map
   rule exists to prevent.
3. **`goal done` as the sole completion signal.** If the orchestrator declares an item done prematurely,
   the backlog advances on a false positive. This is inherent to trusting the orchestrator — the same
   trust the whole "through the orchestrator" doctrine rests on — and `result` records what it claimed, so
   the mistake is auditable after the fact. Risk-tiered verification (P4b) is what makes the claim
   trustworthy rather than merely recorded.
4. **The backlog is unversioned, and re-including it is not a one-liner.** `.drover/` is gitignored, so
   the work list does not travel with a clone and is lost with the working copy. Albert considered
   versioning it and chose not to for this slice. Note for whoever revisits it: git does not descend into
   an excluded *directory*, so a lone `!.drover/backlog.yml` is inert. It requires rewriting the
   `.drover/` line that `drover init` writes (`init.rs:55`) to `.drover/*` plus `!.drover/backlog.yml` —
   and `append_if_missing` (`init.rs:73-90`) matches on exact line equality, so the next `drover init`
   re-appends `.drover/` and silently re-breaks it.
5. **Large bodies still make a large brief** (much reduced by D2a). The display problem is gone — the goal
   is now the one-line title, so the dash and the objective bar are safe at any body length. What remains
   is that a several-hundred-line body is delivered as one briefing message, which is untested territory
   for an agent's context. It is *not* re-delivered on respawn: `Herder::respawn` never briefs
   (`herd.rs:505-604`), and what `cmd_join` prints is a *pointer*, never the body — the `GOAL:` line
   (the title), and beneath it either a `BACKLOG ITEM: <id>` line offering `drover backlog show <id>` when
   the active item owns the live goal, or, when it does not, one of the three disowned lines that name the
   item and deliberately offer no pointer to a body that is not the joiner's work (plus the completed-goal
   caveat, which is independent of the backlog). So a respawned orchestrator has two routes back to the
   body and both are pointers: the brief's conditional line (BACK-F15's first paragraph) if it still holds
   the brief, and `drover join` (BACK-F15's second paragraph) if it does not — the latter *only* while its
   item owns the live goal. Neither re-delivers the text; the body is always re-read on demand with
   `drover backlog show <id>`. P4b's compiler is the structural answer; the cheap interim, if it hurts
   sooner, is to brief a path reference instead of the full text.
6. **`manual` mode leaves a settled herd quiet, not noisy.** The earlier reading of this risk was
   backwards. The pre-existing prod is latched one-shot per process, and BACK-F17's re-armed prod is
   deliberately per item — so in `manual` mode a herd that finishes an item sits idle until
   `backlog next`, with at most one reminder. The exposure is **under**-prodding, not nagging; if the
   silence proves confusing, surfacing "waiting for `backlog next`" in `backlog status` is the follow-up.
