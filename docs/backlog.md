# The backlog

`.drover/backlog.yml` is an ordered, hand-editable queue of work that outlives any
single mission. A goal dies when the herd is cleaned; the backlog does not. When
the orchestrator declares the active item complete with
`drover goal done "<summary>"`, the herder's next tick settles that item —
recording the summary as its `result` — and briefs the next pending item through
the same `set_goal_and_brief` path `drover plan` uses. There is no second
scheduler and no new dispatch path.

A workspace with no `backlog.yml` behaves exactly as drover did before P4a. The
file is created on the first write.

## The file

The file is the single source of truth. Nothing about the backlog is mirrored
into `herd.db`, and no backlog state can be reconstructed from SQLite.

```yaml
version: 1
items:
  - id: b-7fk2xq
    title: Wire the review→stdin loop
    body: |
      Full plan text. Delivered to the orchestrator as a labelled block in its
      briefing message — never as the goal string.
    mode: plan            # plan | create
    status: pending       # pending | active | held | done — at most one active
    created_by: drover    # "drover" = you, the operator; anything else = an agent
    created_at: 1753000000000   # epoch milliseconds (same for completed_at)
    started_goal_at: null # set when the item starts; the ownership link (see below)
                          # — only an `active` item may carry it
    completed_at: null    # only a `done` item may carry this and `result`
    result: null          # the goal_summary the orchestrator declared
```

- **Order is priority.** The next item to start is the first `pending` one.
  `drover backlog move <id> <position>` reorders; editing the file by hand does
  the same thing.
- **Ids** are `b-` plus six lowercase base36 characters, unique within the file.
  A file with duplicate ids fails to load rather than silently taking the last
  one.
- **At most one item is `active`.** A file with two `active` items fails to load
  rather than silently driving the pass off whichever comes first. Leave exactly
  one `active` by hand — no drover verb can fix it, because they all have to load
  the file first.
- **Each optional field belongs to one phase.** `started_goal_at` is carried only
  by the `active` item; `completed_at` and `result` only by a `done` one. A file
  that breaks that — most easily by copy-pasting a finished item into a new
  `pending` one — fails to load, naming the item and the field. Delete the field
  and the file loads. drover never writes such a file itself: every status change
  it makes clears the fields the new phase must not carry.
- **A file from a newer drover is refused.** If `version` is higher than the
  schema this drover understands, the file does not load and drover says so,
  naming the version. This is the one load failure a hand edit is the wrong
  answer to — the fix is to upgrade drover, not to lower the number, since the
  file may carry fields this drover would drop on the next write.
- **Hand edits fail loudly.** A `backlog.yml` that does not parse produces an
  error naming the file and the parse location, and is never overwritten,
  repaired, or partially dropped. The same is true of the three refusals above
  it and the version refusal, which name the offending ids, fields or version
  instead of a parse location.
- **Every write is atomic** (temp file + rename) and happens under
  `.drover/locks/backlog.lock`. A killed writer leaves either the old file or the
  new one, never a truncated one.

## Verbs

| Verb | Does |
|---|---|
| `drover backlog add "<title>" [--body <text>\|--file <path>] [--mode plan\|create] [--as <agent>]` | queue an item. `--file -` reads stdin; with neither flag the body is the title and stdin is never read, so the interactive form cannot hang on a terminal. |
| `drover backlog list [--all] [--json]` | the queue in order. `done` items are hidden without `--all`; `--json` emits one JSON object per line (JSONL), matching `task list --json`. |
| `drover backlog show <id>` | one item in full — the complete body, and the `result` once it is done. |
| `drover backlog rm <id>` | delete an item. Refuses the `active` item. |
| `drover backlog move <id> <position>` | reorder. |
| `drover backlog hold <id>` | park an item so it will not start. Refuses the `active` item. |
| `drover backlog resume <id>` | put a `held` item back in the queue as `pending`. |
| `drover backlog release <id>` | return a stamp-mismatched `active` item to `pending`. See "the release escape". |
| `drover backlog next` | run the settle-then-start sequence once, in any mode. Reports which item it started, or that there was nothing to start. |
| `drover backlog status` | the effective mode and where it came from, the active item, and counts by status. |
| `drover backlog mode <auto\|manual> [--project]` | set the mode for this herd, or (`--project`) for this project. |

## Modes and how they resolve

Two modes:

- **`auto`** (the default) — the herder tick advances the queue on its own.
- **`manual`** — the tick's backlog pass does nothing; the queue advances only
  when you run `drover backlog next`.

Resolution happens in exactly one place and is re-read on every tick, so a mode
change never needs a restart:

1. **run override** — `drover backlog mode <auto|manual>`. Stored in the herd
   database, so `drover clean` drops it. There is no "unset" verb: set it back to
   `auto` explicitly, or clean.
2. **project config** — `backlog: { mode: … }` in `.drover/drover.yml`, written by
   `drover backlog mode <auto|manual> --project`. Travels with the project.
3. **`auto`** — the built-in default.

`drover backlog status` prints which of the three won (`run override`,
`project config`, `default`).

Note that `drover backlog next` is **not** gated on the mode — it performs the
same settle-then-start sequence in `auto` and `manual` alike. What the mode
controls is whether the *tick* does it for you.

## The ownership rule

The backlog never touches a goal it did not set, in either direction.

- With a live, unfinished goal and **no** active item, the pass does nothing —
  your hand-typed `drover plan` / `drover create` mission is not interrupted, and
  no item is started behind it.
- An item is settled **only if** the store's current `goal_set_at` still equals
  the stamp recorded on that item when it set the goal (`started_goal_at`) —
  with one millisecond-wide exception, in *Known limitations* below. If
  you retarget the goal mid-item — from the CLI, the TUI palette, a GUI verb, or
  `up --goal` — the stamps diverge, and the item is left `active`: not completed,
  not skipped, and never credited with someone else's summary. The pass says so
  once you run `drover goal done` — as an **action line** in the supervisor's log
  (the dash's log pane, or `drover herd`'s stdout), not as an event, so it does
  not appear in `drover tail`; and it is reported at most once per stuck item
  rather than on every tick. What `drover backlog status` shows afterwards is the
  item still `active`, with nothing advancing behind it.

### The release escape

A retargeted item is deliberately unreachable by every other verb — `next` runs
the same settle sequence and hits the same guard, `rm` and `hold` refuse `active`
items, and setting a goal mints a fresh stamp every time, so the two values can
never re-converge on their own. `drover backlog release <id>` is the way out: it
returns the item to `pending` and clears `started_goal_at`, and it deliberately
writes **no** `result` — settling on a foreign summary is exactly what the
ownership rule exists to prevent.

`release` refuses an item whose stamp still matches. That item is legitimately
running; finish it with `drover goal done` or advance past it with
`drover backlog next`.

## Who may queue work

`drover backlog add --as <agent>` records that agent as `created_by`, and any
item whose creator is not the operator arrives **`held`**, not `pending`. An
agent can therefore capture a plan, and you can see it, but the herd cannot start
work it wrote for itself. Promotion is your explicit
`drover backlog resume <id>`.

Be honest about the limit: `--as` is self-declared and unverified. drover has no
operator-versus-agent identity, so an agent that omits the flag is recorded as
the operator and its item lands `pending`. The orchestrator's brief instructs
agents to pass the flag and every creation is logged, so the failure is visible
after the fact — but it is a convention, not a boundary.

## Interruption and resume

`drover clean` deletes `herd.db` and the sessions; it does not touch
`backlog.yml`, including an `active` item. The next `drover up` (with no
`--goal`) resumes that item: it sets the goal from the item's own title and mode,
briefs with the item's body and id, and re-stamps `started_goal_at` from the
fresh `goal_set_at` its own `set_goal` produced — without that re-stamp the item
could never settle again, because the database that held the old stamp is gone.
An explicit `up --goal` wins over the resume, and the resume never starts a
`pending` item.

## Asking the operator

The backlog gives the herd work; the question channel gives it a way to reach
you.

```bash
drover ask "flag it, or block release?" --as orchestrator --default "behind a flag"
drover inbox                       # unanswered questions addressed to the drover
drover reply 412 "behind a flag"   # threaded answer, marks the question ANSWERED
```

`--default` is not optional: `drover ask` BLOCKS until you answer, so it needs
something to fall back on if you never do (`--no-wait` opts out of both).

`inbox` lists only **unanswered** messages **of kind `question`** addressed to
the supervisor. It is kind-scoped because `drover` is a permanently registered
agent that also receives every `@all` broadcast, which would otherwise fill the
inbox. It is scoped on `answered_at`, not `read_at`, because the supervisor's
mailbox *is* drainable: `drover receive drover` is a legal command that marks its
mail read, and delivery is not an answer — a question you have merely read is
still open and still answerable. (`drover receive drover` prints
`drover reply <id>` as the remedy for exactly that reason; `drover send` writes a
plain note that neither threads nor closes the question.) `reply` refuses
anything that is not an **unanswered** question addressed to the supervisor, and
fails (leaving the question unanswered) if the original asker is no longer
active. All three outcomes log events — `question_asked`, then `question_answered` or
`question_defaulted` — so a question appears in `drover tail` and the GUI
chronicle, and a decision a TIMER made is never recorded as one a person made.

**The asker blocks.** Until E2E-01-8 it did not, and nothing but doctrine asked
it to: in the first live run an orchestrator asked a question, published a whole
plan, and let a worker commit against it before the answer arrived four minutes
later. `drover ask` now waits — for your reply, or for `policy.ask_timeout_s`
(300s) to resolve the question with the asker's own `--default`. The rest of the
herd keeps working; only the agent that asked is stopped.

## When things go wrong

The tick never fails because of the backlog. A missing file, malformed YAML, lock
contention or an unwritable directory degrades to one action line and a logged
event, and the tick continues.

| Symptom | What it means |
|---|---|
| herd idle with items still queued | `manual` mode — run `drover backlog next`, or `drover backlog mode auto`. |
| an item stuck `active`, nothing advances | the goal was retargeted by hand; `drover backlog release <id>`. |
| an agent's item never starts | it landed `held` by design; `drover backlog resume <id>`. |
| a load error naming `backlog.yml` | a hand edit broke the YAML, two items share an id, two items are `active`, or an item carries a field from another phase (`started_goal_at` while not `active`; `completed_at`/`result` while not `done`). The message names the offending ids or fields. Fix the file by hand; drover will not — and cannot, since every verb has to load the file first. |
| a load error naming a schema `version` | the file was written by a newer drover than the one you are running. **Do not** hand-edit the version down: that drover may have written fields this one does not know, and this one would drop them on its next save. Upgrade drover. |

## Known limitations

- `.drover/` is gitignored, so the backlog does not travel with a clone.
- A several-hundred-line body is delivered as a single briefing message.
- `drover goal done` is the sole completion signal. A premature declaration
  advances the queue, with `result` recording what was claimed. Risk-tiered
  verification is P4b.
- The ownership rule has one gap, and it is the mirror image of the case it
  protects: the pass publishes the item's goal and then reads `goal_set_at`
  back to stamp the item, as two separate writes. A `drover goal` / palette /
  GUI retarget that lands in between is stamped **onto the item**, so the item
  looks owned by a mission it did not set, and a later `drover goal done`
  settles it — `result` and all — on the operator's summary. The window is
  milliseconds wide and opens at three moments: when an item **starts**, when an
  interrupted start is **re-driven**, and when a mission is **resumed** after
  `drover clean`. Closing it needs the write and the reads to be one store
  snapshot (P4b). Retargeting at any other moment behaves exactly as described
  above: the item is left `active`.
