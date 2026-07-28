# QA — what is tested, what is not, and what to do about it

**Measured against v0.19.0 / master `b74f0b5`, 2026-07-27.** Every number here was
produced by running something, and §9 says exactly what. This project's standing rule is
that *a measurement recorded in prose is not evidence* — so treat this document the same
way: **re-derive before you act on it.** It will go stale, and the commands to refresh it
are in §9.

---

## 0. The verdict in one paragraph

drover has **844 green tests** (556 Rust + 124 gui-crate + 164 vitest), a green gate, and
green CI. That suite is genuinely good where it is good: the store's transaction and
compare-and-swap logic, the herder's policy passes, the backlog, the doctrine invariants.
It is also **concentrated almost entirely in the pure-logic core**, and thins to nothing at
every seam where the process touches the outside world — the pane host, the TUI, `setup.rs`,
the GUI's IPC layer, the desktop app itself. The consequences are measurable rather than
theoretical: **8 of 12 targeted mutations survived a fully green suite**, two of them in the
code that kills tmux panes; **`doctor --herd` reports seven OKs and exits 0 on a zero-byte
database**; two of the README's public performance claims do not reproduce; and the
`repository` URL in `Cargo.toml` is a 404. Nothing here is an emergency. But the shape of
the risk is clear, and it is not "write more unit tests" — it is *the suite cannot see the
things that have actually broken*.

---

## 1. What the numbers actually are

| | count | note |
|---|---|---|
| Rust tests, main crate | **556** | 433 lib + 3 bin + 112 `tests/cli.rs` + 8 telemetry; 0 doc-tests |
| Rust tests, `gui/src-tauri` | **124** | standalone crate; root `cargo test` never compiles it |
| Frontend tests, `gui/ui` | **164** | vitest, 27 files |
| `#[ignore]`d | 2 | both in the gui crate (golden-fixture regenerator) |
| Line coverage, Rust | **unknown — never measured** | no tarpaulin, no llvm-cov, no `llvm-tools-preview` |
| Line coverage, `gui/ui` | 94.14% | v8; **function coverage 73.01%** — the number that matters |
| Mutation score | **8 of 12 mutations survived** | first mutation testing ever run on this repo |
| CLI paths with no integration test | **17 of 79** | `up`, `dash`, `herd`, `setup`, `respawn`, `nudge`, `team`, `teams`, `roles`, `digest`, `history`, `cleanup`, `create`, `loadout list`, `loadout gear{,-add,-rm}` |
| Long flags never appearing in a test | **28 of 70** | includes `receive --wait`, `--timeout`, `up --fresh`, `--goal`, `--team` |
| End-to-end tests of the desktop app | **0** | no playwright/webdriver/tauri-driver anywhere |
| Benchmarks / perf guards | **0** | `0 measured` on all five test targets |
| Platforms in CI | **1** (`ubuntu-latest`) | development happens on macOS; **macOS is the untested platform** |

**Test density, worst first** (production LOC before the first `#[cfg(test)]`, vs `#[test]` count):
`src/main.rs` 3755/3 · `src/tui/mod.rs` 933/0 · `src/host.rs` 482/1 (that one test is about
shell quoting) · `src/setup.rs` 320/0 · `src/init.rs` 119/0 · `src/session.rs` 57/0 ·
`src/watch.rs` 42/0.

---

## 2. P0 — public correctness and safety

These are live defects or claims that are wrong in a public repository. Most are small.

### QA-01 · `doctor --herd` certifies a destroyed database as healthy · **CRITICAL** · S
**Measured by hand:** truncate `.drover/herd.db` to zero bytes and run `drover doctor --herd`
→ seven `OK:` lines and **exit 0**. Every check iterates rows; zero rows means zero
violations. There is no `PRAGMA integrity_check` anywhere in the codebase, and no test ever
feeds the fsck-style checks actually-corrupt data.
**Risk:** the one command whose entire job is to tell you whether the herd is healthy reports
perfect health when the herd's state has been destroyed. That is this release's own thesis
inverted, on the surface built to enforce it.
**Do:** add an integrity gate ahead of the check list — `PRAGMA integrity_check` plus a
sanity probe (expected tables present, `schema_version` readable). Report `FAIL` and exit
non-zero. Then a test per corruption shape: zero-byte file, truncated mid-page, a dropped
table, garbage bytes.

### QA-02 · `Cargo.toml` points at a repository that does not exist · **HIGH** · S
`repository = "https://github.com/gestas/drover"` → **HTTP 404** (verified). The real remote
is `github.com/gestas666/Overlord` (200).
**Risk:** it is the link crates.io and every tool renders. It is wrong on a public package.
**Do:** fix the URL. While there, add `homepage`, `documentation`, `keywords`, `categories`
and an MSRV (`rust-version`) — none are set, and all are surfaced publicly.

### QA-03 · Two README performance claims do not reproduce · **HIGH** · S
- Claimed: message wake latency **"4–19 ms"** (README.md, the squad comparison table).
  Measured on an idle machine, n=40, two independent methods agreeing: **p50 21 ms, max 35 ms**
  — the claimed range contains 47.5% of samples. The string appears in exactly one place in
  the repo with no script, test, or note behind it.
- Claimed: `PRAGMA data_version` is **"sub-microsecond"**. Measured over 20,000 calls:
  **p50 1.21 µs**, minimum 1.000 µs.
**Risk:** a public, checkable, quantitative claim that a reader can falsify in ten minutes.
For a project whose whole pitch is "latency is measured, not vibes", this is the worst
possible claim to be wrong about.
**Do:** re-measure, publish the honest number with the method beside it, and commit the
measurement script so anyone can re-derive it (see QA-14).

### QA-04 · The OTLP exporter cannot speak HTTPS, and ships message content · **HIGH** · M
`ureq` is built with `default-features = false`, so the telemetry exporter **cannot negotiate
TLS**. It ships `events.detail` verbatim as the log body — and `Store::send` writes a
**120-character preview of every message** into `events.detail` — plus the absolute workspace
path. Basic-auth credentials go the same way.
**Risk:** any real remote sink receives agent message content, local filesystem paths, and
credentials **in cleartext**. There is no redaction anywhere in the codebase (`grep` for
redact/scrub/sanitize/mask over `src/` returns nothing).
**Do:** (a) refuse a non-`http://localhost` endpoint unless TLS is compiled in, loudly;
(b) decide and document what may leave the machine — a redaction pass on `detail`, or an
explicit "this exports message previews" warning at enable time; (c) a test that a known
secret placed in a message body cannot appear in an exported payload.

### QA-05 · `clean --force` destroys committed agent work with no confirmation and no test · **HIGH** · M
Live-proved: `drover clean --force` runs `git branch -D` on a worktree branch holding
committed agent work. `cmd_clean`'s live-pane refusal — P7's headline safety guard — is
asserted by **zero tests**. `src/setup.rs`, which deletes four files in the operator's
`$HOME` on every `drover up`, has **zero tests**.
**Risk:** the destructive verbs are the ones where a regression is unrecoverable, and they
are the least covered code in the repo.
**Do:** CLI tests for each refusal and each `--force` escape; a test that `setup` writes and
removes exactly the files it claims, in a fake `$HOME`.

### QA-06 · `drover reply` takes no actor, and the stamp hides the question · **HIGH** · S
Already filed in the P8 spec (§2.7) and still open. Re-proved during this audit: a shell that
never joined the herd answered a question addressed to the operator; `answered_at` was
stamped, and the question **vanished from `drover inbox`** — so the human never learns they
were asked. `BRIEF_ASK_LINE` meanwhile tells every agent that `ask` escalates "a decision only
the human can make".
**Risk:** it silently defeats the entire clarification feature, and the doctrine says the
opposite of what the code allows.
**Do:** decide the product call (an actor argument, an operator-only guard, or an explicit
"answered by <who>" record), then make the doctrine and the code agree — and pin the
agreement with a test, the way P8 pinned `ask`.

### QA-07 · No SECURITY.md, no threat model, no security step in CI · **MEDIUM** · S
The repo is public and the product spawns unattended agents with
`--dangerously-skip-permissions`. There is no `SECURITY.md`, no disclosure address, no
`cargo audit`/`cargo deny` in CI, and no dependency-review step.
**Do:** add `SECURITY.md` (including the deliberate, documented fact that `--as` is
self-declared and drover has no authorization boundary — that honesty is an asset, but it
belongs somewhere a reader will find it), and add `cargo audit` to the gate.

---

## 3. P1 — the coverage that would have caught real defects

### QA-08 · Mutation testing: 8 of 12 survived · **HIGH** · M (then S per run)
First mutation run ever on this repo. Survivors on a fully green 556-test suite:

| mutation | why it matters |
|---|---|
| `TmuxHost::close`: `kill-pane` → `kill-window` | drover would kill the wrong tmux target |
| `TmuxHost::close`: delete the `pane_in_session` guard | drover would close panes it does not own |
| `watch::POLL_INTERVAL` 25 ms → **5000 ms** | the wake-latency claim has no guard at all |
| `Policy::default().stale_after_ms` 120 s → 1 h | the supervisor would never notice a stalled agent |
| `Policy::default().max_nudges_before_restart` 2 → 9999 | the escalation ladder would never escalate |
| `notify_pinned_ready`'s `target_role.is_some()` guard | confirmed P8's own "unreachable defence-in-depth" admission |

**Do:** install `cargo-mutants`, run it over `src/store.rs`, `src/herd.rs`, `src/host.rs` and
`src/doctor.rs`, and triage. Then add it to the release checklist (§7) — not to the gate; it
is too slow for every push, and its output needs judgement.

### QA-09 · The pane host is effectively untested · **HIGH** · M
`src/host.rs` is 482 production lines with one test, about shell quoting. It is the only code
that spawns, injects into, probes and kills real panes — i.e. every irreversible thing drover
does to the user's machine. Both surviving `TmuxHost::close` mutations live here.
**Do:** the recording-fake `PaneHost` from P7 already exists — extend it, and test the
`herdr` and `tmux` implementations' *command construction* (exact argv per operation)
against golden argv vectors. That kills both mutations without needing a real pane host.

### QA-10 · 17 CLI paths and 28 flags have no test · **HIGH** · M
Untested paths include `up`, `dash`, `herd`, `setup`, `respawn`, `nudge`, `team`, `teams`.
Untested flags include **`receive --wait` and `--timeout`** — the blocking call at the centre
of every agent's doctrine, and the thing the wake-latency claim is about.
**Do:** a CLI test per path for the reachable ones (`team`, `teams`, `roles`, `digest`,
`history`, `loadout list|gear*`, `nudge`, `respawn` against a fake host); for `up`/`dash`,
which the repo correctly documents as untestable in-process, test the extracted pure
functions and say so. Priority one: a `receive --wait` test that proves it wakes on a write
and honours `--timeout`.

### QA-11 · The GUI has no end-to-end test, and the DTO contract does not bite · **HIGH** · L
- **Zero** E2E: no playwright, webdriver, tauri-driver or cypress. The P3c `?smoke` harness
  was reverted after use, so nothing remains.
- Every one of the **11 registered Tauri commands** has a body no test executes.
- `api.ts` — the only file touching IPC — has **10 uncovered functions**, including
  `herdAction`, `openWorkspace` and `markLive`, so the snapshot→store→render path and the
  whole "3 s silence → stale" feature are proven by nothing.
- The Rust↔TS contract does not bite: renaming `xp_pct` (rendered in 7 places across 6
  components) in the golden fixture left `tsc --noEmit` **and all 164 tests green**.
- `gate.sh` and CI **never link the shippable GUI binary**; `bundle.active = false`, so no
  distributable is ever produced. The debug binary was three releases stale when this audit
  found it.
**Do:** (a) generate the TS types from the Rust DTOs (or add a schema-equality test) so a
renamed field fails the build; (b) add `cargo build --bin drover-gui` to the gate so the app
at least compiles and links; (c) stand up one real E2E — tauri-driver or Playwright against
the vite build — that opens a seeded workspace and asserts the four views render; (d) decide
whether `bundle.active` should be true for releases.

**A manual E2E now exists and is executable today: [`qa-e2e-pong.md`](qa-e2e-pong.md)** — build
Pong with a four-agent herd, driven entirely from the GUI. It is the only test in this repo
that watches drover do its job rather than testing its parts, and it doubles as the live proving
run that has never executed. It does not replace (c); it is what to run until (c) exists, and it
is the source of the acceptance criteria (c) should automate.

### QA-12 · jsdom cannot see the CSS this GUI depends on · **HIGH** · M
P4f's lesson (a `pointer-events: none` defect that destroyed the edit session passed two
jsdom tests) has not been institutionalised: **24 `pointer-events` declarations, 38
z-indexes and 9 media queries** across a 1625-line `theme.css`, guarded by **4
`getComputedStyle` assertions in 1 of 27 test files**. Every past CSS defect was caught by a
one-shot manual browser pass that left no regression net behind.
**Do:** a small real-browser suite (Playwright, headless Chromium) asserting hit-testing on
the interactive surfaces — the Deck action rails, the loadout editor, the confirm modal, the
QuestionsTray — plus a `prefers-reduced-motion` pass. This is the highest-value GUI test to
add and it is maybe a day.

### QA-13 · Platform: two platforms, one tested, and four more latent divergences found · **HIGH** · M
CI is a single `ubuntu-latest` job. Development is macOS. **All three CI failures in the
repo's history were environment-divergence defects** (PATH scan, `$HOME` resolution,
ETXTBSY). The audit hunted for the next one and found four, two proven red:
- `src/loadout.rs` asserts a name does **not** resolve, while its search path includes the
  developer's real `~/.claude/agents/` — **proven red** by planting one file in a fake `$HOME`.
- `src/roles.rs`, `src/personas.rs` and `src/gitspace.rs` read **fixed paths under the shared
  temp dir** — **proven red** on Linux by planting content. macOS is structurally immune
  because `std::env::temp_dir()` is per-user there and world-writable `/tmp` on Linux.
- `src/lib.rs` still contains the exact ancestor-walk defect that `tests/cli.rs` documents
  and guards against — the fix was applied to the integration test and never carried to the
  unit test.
**Do:** (a) add `macos-latest` to the CI matrix — the dev platform must not be the untested
one; (b) fix the four above; (c) make every test that reads `$HOME` or the temp dir use an
isolated, per-test directory; (d) publish a supported-platform statement and an MSRV — no
document in the repo contains the words macOS, Linux or Windows, while `src/setup.rs`
carries live `USERPROFILE` and `cfg(not(unix))` branches that nothing builds or tests.

### QA-21 · The Deck's second row is unclickable while QuestionsTray is open · **HIGH** · M
Found by the browser QA run of 2026-07-27 and sharpened by its check — **full detail in §10**,
including the three-viewport table. In short: the app shell has a ~1364px floor while
`tauri.conf.json` declares `"minWidth": 1024`, so the UI clips at every shipped size (43px at
the 1440×900 default, 364px — a quarter of the interface — at the declared minimum), and below
about 780px of height the QuestionsTray lands on Deck row two and **captures its hit-testing**,
making every per-agent order for agents 5–8 unreachable.
**Risk:** the operator loses the controls for half the herd, silently, with the tray looking
perfectly normal. It is the P4f defect shape, in a shipped surface.
**Do:** see §10 — reconcile `minWidth` with the layout's real floor, give the tray its own grid
space, and add a real-browser regression that asserts hit-testing rather than geometry.

### QA-14 · No performance QA of any kind · **MEDIUM** · M
No benches, no criterion, no timing bound anywhere, and a measured scaling cliff nobody has
looked at: **`Snapshot::load` crosses the 25 ms poll interval at ~15,000 tasks** (23.3 ms at
15k, 36.8 ms at 20k), driven by an unindexed `SCAN tasks` + `USE TEMP B-TREE FOR ORDER BY`
in `list_tasks(None, None)`. Both the TUI and the GUI watcher rebuild that read-model every
tick.
**Do:** a `benches/` with criterion covering wake latency, `Snapshot::load` at 1k/10k/50k
tasks, and dispatch throughput; an index for the `list_tasks` scan; and a documented
measurement script so the README's numbers can be re-derived rather than remembered.

### QA-15 · `gate.sh` cannot run on a fresh clone · **MEDIUM** · S
Measured: `sh: vitest: command not found`. `gate.sh` never installs frontend dependencies;
CI does (`npm ci`). CI and the gate are therefore **not the same verdict** — CI also sets
`RUSTFLAGS: "-D warnings"`, which covers two builds clippy never sees.
**Do:** make `gate.sh` bootstrap (`npm ci` when `node_modules` is absent) and set the same
`RUSTFLAGS`. A contributor's first command should not fail.

---

## 4. P2 — hardening

### QA-16 · Durability and data growth · MEDIUM · M
No `PRAGMA integrity_check` (see QA-01). Events and messages **grow without any pruning** and
nothing measures database size over a long run. A naive single-file backup of a live
workspace **silently loses everything still in the WAL, exit 0**.
**Do:** a documented backup procedure (`VACUUM INTO`, or a checkpoint-then-copy), a retention
story for events, and a long-run soak that reports db size and query time.

### QA-17 · Supervisor-layer concurrency is unguarded · MEDIUM · M
Task-level concurrency is genuinely well hardened (BEGIN IMMEDIATE, CAS on reclaim/dispatch,
six multi-thread/multi-process tests). The supervisor layer is not: momentum, nudge and
loop-break are plain read-then-write on `meta` and `events` with no transaction and no test.
A **duplicate momentum prod was reproduced in 1 of 15** synchronized two-supervisor trials,
against a code comment claiming it cannot happen.
**Do:** wrap those passes in the same transactional CAS the task paths use, correct the
comment, and add the two-supervisor test.

### QA-18 · Legacy/upgrade compatibility is asserted, not tested · MEDIUM · M
Forward upgrade works — a hand-built v0.2.0-schema database migrated and drove correctly under
v0.19.0 — but nothing asserts it: every legacy fixture is a partial hand-written table inside
a unit test, and no CLI or E2E test opens an old workspace. **2 of the 5 legacy-compat degrade
branches are dead weight** (the suite stays green when they are deleted). The GUI's compat
probes **latch for the life of a watcher session**, so a GUI opened on a pre-v0.10 workspace
renders zero dependency edges forever, even after a CLI migrates the file underneath it.
**Do:** commit golden workspace fixtures at v0.2.0 / v0.9.0 / v0.13.0 and a test that each
opens, migrates and drives; re-probe compat in the GUI on workspace change.

### QA-19 · The sim harness reports PASS on unreadable evidence · MEDIUM · S
P5's lesson recurring: **three of six ASSERT rows (no-panic, no-crashed-pane, ready-frontier)
print PASS and contribute 0 to `assert_failures` when their evidence source is entirely
unreadable.** `lib::assert_worker_isolation` was hardened against exactly this and the
hardening was never propagated. Separately, both fake tiers would stay green **with drover's
entire notification layer deleted** — three of four stand-in agents ignore message content —
and agents exercise only 10 of the 24 agent-facing verbs.
**Do:** make an unreadable evidence source a FAIL, not a PASS, in all six rows; teach
`fake_agent.py` to act on assignments so the notification layer is actually exercised; add a
pinned `--after` task so STALL A's shape is visible to the harness at all.

### QA-20 · `receive --wait` outlives the host that runs it · MEDIUM · S
Provable statically, and the single highest-value thing a live run would hit: doctrine tells
every agent to run `drover receive <id> --wait`, whose default timeout is **3600 s**, while
the host CLI's Bash tool kills it at **120 s**. Measured, that yields **exit 143 with empty
stdout**, not drover's designed exit-0 "No new messages" path — and `worker.md`'s "never retry
a failing command more than twice" then tells the agent to stop looping.
**Do:** default the doctrine's `--wait` to something inside the host's tolerance (or teach the
briefs to pass `--timeout`), and add a test that the timeout path exits 0 with the designed
message.

---

## 5. The live proving run

`LIVE_RUNTIME=claude ./sim/live.sh` **has still never executed**, across nine releases. All
12 reports in `sim/reports/` say `runtime: fake`, and the newest says `drover: 0.18.0` — so
even the zero-cost fake tier is one release stale and has never run against the code that
shipped as v0.19.0.

It cannot run on this machine today: beat 1 refuses because `drover` is not on `PATH`.

**Preconditions:** `cargo install --path .`; a reachable herdr server; `claude` on PATH; real
API spend on four agents for the length of a mission.

**What only it can prove:** that a real model reads the doctrine and complies; that the join
handshake works against a real CLI's startup timing; that the pane host survives a real
session; that the lease and stale thresholds are calibrated to real model latency; and what a
mission actually costs.

**Before spending money on it, do QA-19** — otherwise a green live report is worth less than
it appears, for reasons the harness has already demonstrated once.

---

## 6. Standing practices to institute

| practice | why | where |
|---|---|---|
| Coverage measurement | no one has ever seen a Rust coverage number for this repo | `cargo llvm-cov`, reported in CI, not gated at first |
| Mutation testing | 8 of 12 survived; the suite's blind spots are invisible otherwise | `cargo-mutants`, per release, triaged by hand |
| CI matrix incl. macOS | the dev platform is the untested one; 3 of 3 CI failures were platform divergence | `.github/workflows/gate.yml` |
| Fresh-clone check | `gate.sh` fails on a clean checkout today | a CI job that clones and runs `./gate.sh` and nothing else |
| Real-browser GUI tests | jsdom cannot see the CSS this UI depends on | Playwright, headless |
| GUI binary linked in CI | the shippable artifact is never built by the gate | `cargo build --bin drover-gui` |
| Perf benches | two public numbers are wrong and nothing guards the third | `benches/`, criterion |
| `cargo audit` | public repo, no dependency scanning | gate + CI |

---

## 7. Release checklist (proposed)

Before tagging:

1. `./gate.sh` green **on the version-bump commit, before the merge** (already practice).
2. Both `RUSTFLAGS="-D warnings"` `--no-default-features` builds.
3. `npm ci` from clean, then vitest + `tsc --noEmit`.
4. `cargo build --bin drover-gui` (link the shippable artifact).
5. Both sim tiers, **with QA-19 applied so a PASS means something**.
6. `cargo mutants` over the modules the slice touched; triage survivors.
7. `cargo audit`.
8. A manual first-run pass on a **fresh clone in a fresh directory**: `cargo install --path .`,
   `drover doctor`, `drover init`, `drover up --team duo`, `drover down`, `drover clean`.
9. A manual GUI pass: launch both ways (`cargo tauri dev`, and a release build), open a seeded
   workspace, visit all four views, fire one reversible and one irreversible Deck order.
10. Re-derive every quantitative claim the release touches (§9).

---

## 8. Deliberately not tested — and why

Recorded so nobody re-derives these as gaps. Each is a real limit, not an oversight.

- **`herd::up` is untestable in-process** — it resolves a real pane host, spawns real agent
  CLIs and sleeps in `wait_ready`. The repo says so in `src/herd/backlog.rs`. Its pure
  functions are tested; the wiring is hand-verified. Same for `cmd_down`'s and `cmd_clean`'s
  outer wiring.
- **`notify_pinned_ready`'s `target_role.is_some()` guard is unreachable defence-in-depth** —
  deleting it leaves the suite green over 25 consecutive runs. Documented in its register.
- **A crashed-but-still-active asker stays exempt** from the supervision sweeps: its row is
  `active` and its question is current. `drover inbox` is the surface.
- **Impersonation is possible by design.** `--as` is self-declared and `check_session` is not
  an authorization check for any verb. This is documented honesty, not a hole to close — but
  see QA-06, which is a different problem wearing the same clothes.

---

## 9. How every number here was obtained

Re-derive rather than trust. From `drover/`:

```bash
# Test counts
cargo test --features telemetry            # 433 lib + 3 bin + 112 cli + 8 telemetry
(cd gui/src-tauri && cargo test)           # 124
(cd gui/ui && npm test)                    # 164, 27 files
(cd gui/ui && npx vitest run --coverage)   # line 94.14% / function 73.01%

# The 79 clap paths, re-derived from the binary rather than from prose
cargo test --lib verbs                     # pins 79 / 24 agent-facing / 49 operator / 83 obligations

# QA-01, verified by hand
W=$(mktemp -d); cd $W; drover init; drover join w1 --role worker
: > .drover/herd.db; rm -f .drover/herd.db-wal .drover/herd.db-shm
drover doctor --herd; echo "exit=$?"       # → seven OKs, exit 0

# QA-02
grep repository Cargo.toml
curl -s -o /dev/null -w '%{http_code}\n' https://github.com/gestas/drover   # 404

# QA-03 — the claims themselves
grep -n '4–19 ms' README.md
grep -n 'sub-microsecond' README.md

# QA-15
git clone <repo> /tmp/fresh && cd /tmp/fresh && ./gate.sh   # fails: vitest: command not found
```

The mutation results, the latency histogram, the `Snapshot::load` scaling curve and the
platform-divergence repros were produced by an eight-way audit on 2026-07-27; the method for
each is recorded in that session's transcript. **They are one machine's measurements on one
day. Re-run them before you spend a day acting on one.**

## 10. Browser QA run — 2026-07-27

This run covers the frontend/browser portion of QA-11 and QA-12. It used the real React
application and CSS at `http://127.0.0.1:1420/qa-browser.html`, with the existing golden arena
DTO plus one synthetic pending question. Tauri IPC was fixture-backed so the browser could
exercise the renderer without claiming that the Rust commands or packaged desktop binary had
been exercised. The browser viewport was **1280 × 720**.

### Results

| check | result | evidence |
|---|---|---|
| Fixture workspace opens | PASS | Arena rendered from the DTO; clean browser console |
| Persona art | PASS in renderer path | 8 visible images had non-zero intrinsic dimensions; all used inline image data; no broken images |
| Arena / Armory / HUD / Deck routing | PASS | Tab clicks rendered the expected active panel and view-specific content |
| Deck reversible order | PASS | RALLY produced `RALLY · fired` and recorded `drover nudge orchestrator` in the Order Ledger |
| Irreversible-order safety seam | PASS | RECALL opened a modal naming the consequence and exact `drover leave orchestrator` command; STAND DOWN dismissed it |
| Loadout editor | PASS | Compose role selection opened the editor; runtime/model/gear/subagent controls were interactive; close action worked |
| QuestionsTray | PASS | Synthetic question rendered with portrait; reply field accepted text and recorded `drover reply 101 "Proceed with plan"` |
| Stale-signal indicator | PASS | After the fixture stopped emitting, the header changed to `SIGNAL STALE` after the configured 3 seconds |
| Reduced motion | NOT RUN in browser | The runtime has no media-query emulation surface; CSS contains explicit reduced-motion rules, but this needs a browser runner with `prefers-reduced-motion: reduce` |

### New finding — QA-21 · 1280px desktop layout overflows and QuestionsTray overlaps Deck row two · ~~**MEDIUM**~~ → **HIGH** (see the check below)

**Measured:** at the default 1280px viewport, `document.documentElement.scrollWidth` was
**1364px**, so the right edge of Arena, Armory, HUD, and Deck was clipped by **84px**. With
QuestionsTray open, its top was **y=401px** while Deck row two began at **y=387px**; the tray
therefore painted over the second row in the screenshot. The tray itself remained
`pointer-events: auto`, and its reply controls were clickable, but the overlap is a visual and
responsive defect.

**Confidence:** High for this viewport and fixture; the values came from browser layout
measurement and screenshots, not source inspection. This does not establish behavior at wider
viewports. A wider viewport measurement and a real desktop window pass would update the scope
of the finding.

**Do:** make the shell/grid responsive at 1280px or declare a larger minimum supported width;
then reserve vertical layout space for QuestionsTray instead of allowing it to cover the second
Deck row. Add a real-browser regression at 1280 × 720 and at the declared minimum supported
size.

### ⚠ Check of this run — second pass, independent measurement

The run above was re-derived rather than accepted. **Its numbers hold** — 1364px scrollWidth at
a 1280 viewport, 84px clipped, reproduced exactly. The harness is also sound in the way that
matters: `qa-browser.tsx` mounts the **real** `App` with the real `theme.css` and mocks only the
Tauri IPC boundary through the official `@tauri-apps/api/mocks`, which is precisely the jsdom
gap QA-12 exists to close. And it does **not** ship: `vite build` takes only `index.html` as an
entry (87 modules; `dist/` contains no `qa-browser.html`), so the harness is dev-only.

Three corrections, all measured:

**1. It is a functional defect, not a visual one — severity raised to HIGH.** The run reported
that the tray "painted over the second row" but that its own reply controls were clickable, and
graded it a visual/responsive defect. It checked the tray and not the thing underneath. Hit-
testing the cards themselves at 1280 × 720 with `document.elementFromPoint`:

```
rowTwoBlockedByTray: 4 of 4     centre of every row-two card returns div.qrow (inside the tray)
                                the action-rail probe returns div.qrow as well
```

So **every per-agent order for agents 5–8 — RALLY, RE-ARM, REQUEUE, ABORT, RECALL — is
unreachable while the tray is open.** That is the P4f shape exactly (an overlay eating clicks
that jsdom cannot see), which is what QA-12 predicted a real-browser pass would find.

**2. The overflow is not specific to 1280.** Measured across the three sizes that actually
ship:

| viewport | source | horizontal overflow | row-two cards blocked |
|---|---|---|---|
| 1440 × 900 | `tauri.conf.json` **default** | **43 px** | 0 of 4 |
| 1280 × 720 | the run above | 84 px | **4 of 4** |
| 1024 × 640 | `tauri.conf.json` **declared minimum** | **364 px — 26% of the UI** | **3 of 4** |

The click-capture is a function of *height*, so it does not reproduce at the 900px default —
but it reproduces at any window the user shrinks, and the declared minimum is deep inside the
broken zone. The horizontal clipping reproduces at **every** size including the default.

**3. The root cause is a shell floor, not a rogue child.** `header.head`, `div.sub`, `div.body`
and `footer.foot` are all 1364px at a 1280 viewport. `.body` is a grid resolving to
`246px + 1118px`, so the layout has a hard floor around 1364–1388px while
`tauri.conf.json` declares `"minWidth": 1024` — **the window may legally be sized 340px narrower
than the UI can render.** The tray is `position: static; z-index: auto`, so this is a
*space* problem, not a stacking one: no z-index change fixes it, and reserving layout space (or
making the tray a positioned overlay with `pointer-events` discipline) does.

**Do**, revised: reconcile the two numbers first — either raise `minWidth`/`minHeight` to what
the layout actually needs, or make the shell responsive below it. Then give QuestionsTray its
own grid space instead of letting it land on the bay grid. Then a real-browser regression at
all three sizes above that asserts *hit-testing*, not just geometry — a screenshot diff would
have passed this defect.

**Also correct the reduced-motion row.** It is recorded as NOT RUN because "the runtime has no
media-query emulation surface" — that is not true of the tooling generally: Playwright exposes
`emulateMedia({ reducedMotion: 'reduce' })` and Chrome DevTools exposes media emulation. The row
is runnable and should be run, not carried as an environmental limit.

### Evidence boundary

The image result proves that the webview consumes valid image data and renders the bundled
persona assets. It does **not** prove the live Rust `persona_image` command, Tauri event wiring,
or a packaged release binary. A remaining QA-11 gap is therefore a real desktop E2E run against
`cargo tauri dev` or a linked release build. The reproducible browser fixture is
`gui/ui/qa-browser.html` with `gui/ui/src/qa-browser.tsx`.

### Validation after the run

```text
npm test   → 27 files, 164 tests passed
npm run build → TypeScript check and Vite production build passed
```
