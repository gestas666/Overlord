# Doctrine coverage — the verb inventory (`src/verbs.rs`)

drover ships 79 CLI verb paths. A model in a role learns which ones exist from a
small corpus of compiled-in text: the five `src/roles/*.md` briefs, the
`JOIN_BODY` slash-command body, and three `BRIEF_*` lines appended to the
orchestrator's brief. Before v0.17.0 nothing connected that corpus to the CLI, so
a verb could ship, be documented for humans, be reachable in the GUI — and stay
invisible to every model forever.

`src/verbs.rs` closes that. It maps **every** shipped clap path to the audience
meant to run it, and `gate.sh` fails if a model-facing verb is not named in the
doctrine of every role that is supposed to run it. Adding a verb without
classifying it is now a build failure.

## The three audiences

```rust
pub enum Audience {
    Namespace,                                  //  6 paths
    Operator { reason: &'static str },          // 49 paths
    Agents   { roles: &'static [&'static str] } // 24 paths
}
```

- **`Namespace`** — a parent that is not invocable on its own: `backlog`,
  `dispatch`, `gate`, `goal`, `loadout`, `task`. It carries no obligation, and a
  bare namespace mention never scores coverage for its leaves. `drover task …
  for all tracked work` teaches no leaf.
- **`Operator`** — the human at a terminal, or the GUI/TUI acting for them. Every
  entry carries a `reason` explaining why teaching it to a model would be wrong
  or useless, and every reason cites a `file:symbol`. Teaching an agent `drover
  clean` is actively harmful: it deletes `herd.db` and every session token,
  including the caller's.
- **`Agents`** — model-facing. The verb **must** be named in the doctrine corpus
  of every role listed, or the build fails.

**Most uncovered paths are correct.** 49 of 79 are operator-only by design. Any
framing that counts uncovered paths as defects is wrong — the invariant is
per-role coverage of the 24, not blanket coverage of the 79.

## The coverage predicate

For a role `R`:

> `covered(verb, R)` ⟺ the literal string `drover <verb-path>` (or a declared
> terminal alias) appears, with word boundaries on both sides, in
> `src/roles/<R>.md` ∪ `JOIN_BODY` — plus, for `R = orchestrator` only,
> `BRIEF_ASK_LINE` ∪ `BRIEF_BACKLOG_LINE` ∪ `BRIEF_DISPATCH_LINE`.

24 agent-facing paths expand to **83 `(verb, role)` obligations**. All 83 hold at
v0.17.0, and still at v0.18.0, v0.19.0, v0.20.0, v0.21.0 and v0.22.0; nine of them
did not before v0.17.0.

The corpus is deliberately narrow. Only text that reaches a model
**unconditionally** counts:

- **Conditional brief lines are excluded.** `mode_brief` fires only on a goal
  mode, the backlog-item pointer only when an item is active, and
  `BRIEF_NO_GOAL_LINE` only when no goal is recorded. None can satisfy an
  unconditional obligation — an orchestrator that joins with an active goal never
  reads it.
- **`init::DROVER_AGENT_INSTRUCTIONS` is excluded.** It genuinely reaches every
  model (it is appended to `CLAUDE.md`/`AGENTS.md`/`GEMINI.md`), but it is
  role-agnostic, so it cannot satisfy a *per-role* obligation, and once written it
  lives in the user's own repo files where they may edit it. Counting it would let
  a verb be "covered" by text drover no longer controls. Loadout perks are
  excluded for the same reason.

## The matcher

Hand-rolled string scanning — **there is no `regex` crate**, and the root
dependency set is pinned as an exact sorted array by `tests/cli.rs`. Four rules,
each of which exists because its absence was measured to be wrong:

- **Both word boundaries are mandatory.** Without the right one, `worker.md`'s
  *"The drover **nudges** you if you stall"* scores as coverage for `drover
  nudge`. Prose, not a verb.
- **Aliases are terminal.** `goal show` is legitimately taught as the bare
  `drover goal` (an argv rewrite outside clap appends `show`). But a naive
  boundary test also matches *"`drover goal done`"*, crediting `goal show` for a
  different verb — the byte after `goal` is a space, which passes. A terminal
  alias therefore requires the boundary byte to be present **and not a space**.
  This one mechanism carries 5 of the 83 obligations.
- **Literal, never alternation.** `JOIN_BODY` used to write ``drover task
  pass|fail <you> …``. Rather than teach the matcher to parse alternations,
  doctrine was rewritten to name both verbs literally — the text a model reads
  got better and the matcher stayed trivial enough to trust.
- **Required flags share the sentence.** Two obligations are safety properties,
  not naming ones: `backlog add` and `ask` must be taught **with `--as`**, because
  the `--as`-less form silently attributes the action to the operator — and an
  `--as`-less `backlog add` lands `pending`, so it auto-starts unattended. The
  matcher can require a token to appear in the same doctrine sentence as the verb,
  and those two carry it.

Whitespace is normalised before matching, so a verb wrapped across two lines of a
brief still counts.

## Classifying a new verb

1. Add the clap path to `ALL_VERBS` in `src/verbs.rs`, sorted by path. Until you
   do, the parity test in `src/main.rs` fails: it walks `Cli::command()` and
   asserts set equality with the inventory **in both directions**, so a new verb
   fails the build until it is classified and a removed verb fails until it is
   delisted.
2. Pick the audience.
   - `Operator` needs a `reason` that is substantive, cites a `file:symbol`, and is
     distinct from all 48 others. Boilerplate padding fails
     `operator_reasons_are_substantive_cited_and_distinct`.
   - `Agents` needs the role list — and then the doctrine lines to satisfy it.
     Write them into `src/roles/<role>.md`, `JOIN_BODY`, or a `BRIEF_*` carrier.
3. Update the pinned counts. They are asserted (79 paths · 6 namespaces · 24
   agent-facing · 49 operator · 83 obligations · 2 extra invocable forms) **and so
   is membership**: the 24 agent-facing rows and their role sets are pinned
   against a golden literal. Counts alone are gameable — relabelling `ask` to
   `Operator` and promoting some operator verb keeps every count intact — so a
   reclassification must show up as a reviewable diff line, never as a silent
   rebalance. If your change is legitimate, edit the golden literal and say why in
   the commit.
4. If the verb is *mandatory* rather than merely available, give it a `BRIEF_*`
   carrier in `src/herd.rs` rather than a markdown line. See the honest limit
   below for why.

**Never call `Cli::command().build()`** when probing the tree. The unbuilt command
yields the 79 real paths; a built one additionally exposes clap's 134
auto-generated `help` paths, for 213. The parity test asserts no path contains a
`help` segment.

### The two invocable forms clap cannot produce

`EXTRA_INVOCABLE_FORMS` documents them; they are **not** rows in `ALL_VERBS`, and
the parity test does no subtraction:

- **bare `drover goal`** — the clap path `goal` is a namespace parent that
  requires a subcommand. The bare form works only through an argv rewrite outside
  clap. It is declared as a terminal alias on the `goal show` row.
- **`drover <role>`** — `#[command(external_subcommand)]`; `drover cto` joins as a
  CTO. An alias of `join` with no separate obligation.

## Honest limits

**A green coverage test is a ship-time invariant, not a runtime one.** It proves
the *shipped* doctrine names the verb for the role. It cannot prove the *running*
doctrine does: `drover init` seeds the briefs to disk, plain `init` never
overwrites an existing file, and `load_role` prefers the on-disk copy wholesale —
replace, never merge. So upgrading the binary does not upgrade the doctrine a
model reads, and a customized brief silently drops every new line. Only `drover
init --refresh-roles` reconciles. `drover doctor`'s brief-drift advisory
([`docs/doctor.md`](doctor.md)) is the mitigation, and it is an advisory, not a
guarantee.

The three `BRIEF_*` lines are the only doctrine that is truly binary-resident —
which is exactly why `BRIEF_DISPATCH_LINE` was written that way, and why any
future verb deemed mandatory should get a carrier rather than a markdown line.

**Coverage is reachability, not usage.** No test here shows that a model ever
runs `drover ask`. That evidence can only come from a live proving run
(`LIVE_RUNTIME=claude ./sim/live.sh`). P6 makes that run worth more — it would
otherwise document a herd whose workers cannot ask a question — but it does not
substitute for it.

**The invariant is one-directional on purpose.** It asserts that model-facing
verbs *are* taught. It does **not** assert that operator-only verbs are *absent*
from doctrine, because mentioning an operator verb as context is correct
doctrine: the orchestrator brief legitimately names `drover gate approve` as the
thing the orchestrator *waits for*. The imperative/context distinction is not
mechanically decidable from the text, so the one place an operator verb was
genuinely being *instructed* — the no-goal brief line, which told the
orchestrator to run `drover goal set` even though that handler hardcodes `"human"`
provenance — was fixed by hand instead.
