> **Status:** Approved-for-planning · **Date:** 2026-07-20 · **Author:** drover team (brainstormed with Albert)
> **Predecessor:** `docs/superpowers/specs/2026-07-19-p3c-command-deck-design.md` (P3c Command Deck, shipped v0.7.0 @ `39de82e`)
> **Successor:** P4 (herdr ecosystem)
> **Visual source of truth:** `gui/design/vox-strip.html` (Albert-approved interactive mockup — the VOX chrome strip in all four states + the Voice Log with suppressed-line auditing + the utterance-derivation panel).
> **Grounding:** `docs/research/p3-gui-context-map-2026-07-18.md` (open questions **Q7** audio announcer, **Q8** persona asset delivery — both closed by this slice), plus a code-grounded pass over the live event pipeline (`store.ts`, `api.ts`, `FlowTracks.tsx`), the alert/verb vocabulary (`gui/src-tauri/src/dto.rs`), the persona contract (`src/personas.rs`, `gui/src-tauri/src/personas.rs`), the P3c shell-out runner + binary resolver (`gui/src-tauri/src/main.rs`), and the real `agent-voice` CLI surface.

# P3d — VOX Announcer & Persona Polish — Design

## 1. Context

P3a–P3c shipped a four-view Tauri app over one drover workspace: **Arena** (hero-select), **Armory**
(loadout character-sheet), **HUD** (live flow-graph console), **Deck** (compose → deploy → command). The read
pipeline is settled: `watcher.rs` polls `PRAGMA data_version` @25ms (1s failsafe), reloads the `Snapshot`
read-model, and pushes a fully-derived `ArenaDto` on the `snapshot` IPC channel plus a tail of `FeedItemDto`
on `events`. The webview is a dumb renderer; every displayed value is pinned to real data by Rust tests and
a golden fixture (`gui/ui/src/fixtures/arena.json`). P3c added a **write** path: an allow-listed shell-out
runner (`herd_action`) over token-free supervisor verbs, plus in-proc config writers — with a binary resolver
(`resolve_bin`) and a hard rule that the observer never opens a writable DB handle.

Everything the operator learns today is **visual**. A herd runs for hours; the operator looks away; a lease
expires, an agent goes down, a loop guard trips — and nothing tells them. P3d adds the missing channel:
**VOX**, a sparse spoken announcer, plus the persona polish that gives it a face and clears the dead
persona fields that have been carried since P3a.

Two environment facts drive the whole design. First, the voice comes from the operator's **central
`agent-voice` command** (`~/.local/bin/agent-voice`, profiles KARR/KITT), whose `say` verb synthesizes via
**ElevenLabs** — a paid network call, roughly a second of latency, with a standing house rule to *keep voice
usage sparse* and to **never copy voice IDs, templates, generated audio, scanner sounds, or ElevenLabs keys
into a project repository**. An announcer that narrates every event is therefore both expensive and against
policy. Second, `AlertDto` carries **no id** and is recomputed from scratch every snapshot, so naive alert
watching would re-speak the same warning at 40Hz. Both facts are answered directly in §3.

P3d closes the last two carried-forward context-map questions: **Q7** (audio announcer — decided: central
`agent-voice` shell-out, §3 D1) and **Q8** (persona asset delivery — already solved by P3a's `persona_image`
data-URL IPC; P3d extends the same mechanism to the announcer's own art and retires the unused fields).

## 2. Goals & non-goals

**Goals (priority order):**
1. A **sparse spoken announcer** that speaks only high-signal moments — alert onsets and a tight allow-list
   of chronicle kinds — via the central `agent-voice` CLI, never bundling voice assets.
2. A **VOX chrome strip** present in all four views: the announcer's face, its live state, the last
   utterance, and a mute control reachable from wherever the operator is standing.
3. A **Voice Log** that records what was said *and what was suppressed, with the reason* — so a silent
   announcer is auditable rather than indistinguishable from a broken one.
4. **Absolute data honesty** (carried from P3a/P3b/P3c) extended to speech: every spoken token derives from a
   real DTO field via a documented Rust-side formula, pinned by the golden fixture.
5. **Persona polish:** a speaking state for the VOX face, and removal of the dead `Persona::voice` field plus
   resolution of the orphaned `security` persona entry.
6. **Graceful, honest degradation** when `agent-voice` is absent, disabled, or failing — the strip says so
   rather than pretending.

**Non-goals (YAGNI — deferred or out of scope):**
- **Per-agent / per-persona voices.** `agent-voice` exposes one globally-active profile and its voice IDs are
  barred from this repo. Rejected in brainstorming; `Persona::voice` is deleted rather than left dead (D5).
- **A second audio backend.** No Web Speech API tier, no bundled TTS, no `<audio>` element in the webview.
  One narrator, one pathway (D1/D3).
- **Scanner cues / session-start stingers.** `agent-voice scanner --trigger …` exists and would fit a
  "workspace opened" moment, but it is a separate probability/cooldown-gated surface. Backlog (§13).
- **Narrating routine traffic.** `task_claim`, `send`, `nudge`, `agent_join`, `task_review`, heartbeat —
  visible in the HUD, never spoken.
- **Volume / ducking / device selection.** `agent-voice` owns playback; the GUI owns only mute.
- **Speech input / voice commands.** Output only.
- **New persona art commissioning.** The roster's five hall splashes are unchanged; only the announcer gains
  new art, derived from the source Albert supplied.

## 3. Locked decisions (Albert-approved — do NOT relitigate)

| # | Decision | Rationale |
|---|----------|-----------|
| **D1** | **Single narrator, sparse, via the central `agent-voice` CLI.** drover shells out to `agent-voice say "<text>"` through an allow-listed runner in the P3c pattern. **No** voice IDs, templates, generated audio, scanner assets or ElevenLabs keys enter this repo. | Honors the operator's central-voice mandate and the standing "keep voice sparse" rule. `say` is an ElevenLabs network call — paid and ~1s latent — so a chatty announcer is both costly and against policy. Shelling out inherits profile/enable state and key handling with zero drift, exactly as P3c's `herd_action` inherits CLI validation. |
| **D2** | **Two trigger sources, both gated:** (1) **alert onset** — a newly-appearing `AlertDto`, deduped by a synthetic `agent + kind` key; (2) **allow-listed feed kinds** — `task_fail`, `lease_expired`, `loop_break`, plus objective-complete. Everything else is silent. A **global cooldown** plus **burst coalescing** sits on top. | Covers both "something is wrong right now" (standing conditions produce no new feed item, so feed-only would never mention a ten-minute-old outage) and "we finished". `AlertDto` has no id and is recomputed per snapshot, so an onset key is mandatory or the same warning re-fires at watcher frequency. Coalescing stops the announcer talking over itself during a cascade.<br><br>**Amended after execution (2026-07-20):** "coalescing" turned out to need a **persistent queue across calls**, not a per-batch one — the plan's original per-batch design lost events. See the VOX-F04 amendment. |
| **D3** | **Rust-owned end to end.** The backend detects eligibility, composes the utterance from DTO fields, and invokes `agent-voice say` (which plays through the OS). The webview receives an `announce` event and renders state + log only — it holds **no** audio element, **no** composition logic, and never invokes `agent-voice` itself. | A spoken sentence is user-visible content; deriving it client-side would break the dumb-renderer doctrine that the golden-fixture test exists to enforce. Keeping playback in Rust also keeps the eligibility state (onset set, cooldown clock) beside the watcher that produces the events.<br><br>**Amended after execution (2026-07-20):** "beside the watcher" turned out to mean beside `TauriSink` (`main.rs`'s `EventSink` impl), not inside `watcher.rs` itself — see §6. `watcher.rs` stays completely unmodified; it only knows the generic `EventSink` trait, and `TauriSink` is the one call site that already receives both the `ArenaDto` and the `FeedItemDto` batch each tick and holds the `AppHandle` needed to `emit`. Also, playback completion is now signalled by a **second** IPC event, `announce_done`, carrying a monotonic correlation id — see the VOX-F06 amendment and §10. |
| **D4** | **UI surface = a global chrome strip** in `.head`, present in all four views: hexagon face · `VOX` + state · last utterance · animated level meter · mute button. Clicking it opens the **Voice Log**. | Mute must be reachable the instant something speaks that the operator did not want spoken. A HUD- or Deck-owned panel cannot be muted from the view they are actually watching. |
| **D5** | **Persona polish = speaking state + dead-field cleanup.** The VOX face lights on speaking (eye-bloom + rim glow + meter, pure CSS over one asset). **`Persona::voice` is deleted** — D1 makes it permanently unreachable. **`Persona::alt_image` is retained but documented**, and the orphaned `security` entry is resolved (§8). | The announcer gives the roster a voice, so audio and art ship as one coherent feature. `voice` has been declared-and-unread since P3a and D1 forecloses any consumer; carrying it invites a future slice to trip over it. The CSS speaking treatment removes the need for a paired "speaking" art variant entirely. |
| **D6** | **The announcer's face is a square crop of Albert's booth art**, not a roster persona. Assets: `assets/announcer/vox-source.png` (source), `vox-avatar.png` (330² crop, the strip), `vox-booth.jpg` (full 3:2, the Voice Log backdrop). Served over the existing `persona_image` data-URL mechanism, extended with an announcer key. The strip uses the **brand sigil's hexagon clip**, never the roster's card shape. | The art is literally a broadcast booth full of waveform monitors — the announcer archetype. The hexagon reads as chrome furniture: the operator must never mistake the narrator for a squad member. Reusing `persona_image` closes context-map Q8 with no new asset pathway. |
| **D7** | **Utterance shape = terse callsign + fact.** `"<Agent name>. <Verb>. <Task title>."` — e.g. `"Coder. Lease expiring."` Every token maps to one DTO field. **No connective prose, no editorial clause.** The task reference is the **title**, not the id: ids are base36 randoms (`t-a7x9k2`, `util.rs::short_task_id`) and are unintelligible aloud. Titles are truncated for speech (§7). | ~2s of speech: cheapest per ElevenLabs call, lowest latency, trivially auditable. Flavour text ("operator attention required") asserts something no field says — precisely what the honesty doctrine forbids. Speaking an id would be honest but useless; the title is both.<br><br>**Amended after execution (2026-07-20):** the original example — `"Coder. Lease expired. Refactor the parser."` — is wrong on two counts and has been replaced above. First, the wording: it was illustrating an *alert* onset, but the `lease` alert fires while time still remains (`dto.rs::LEASE_WARN_MS`) and speaks *"Lease expiring"*; *"Lease expired"* is the wording of the separate `lease_expired` **feed** kind, which fires later. Second, the task clause: in the shipped code `Candidate.task_title` is **always `None`** at every production call site — the only available title source (the roster's cached `AgentCardDto.task`) was found to reliably name the *wrong* task for every spoken kind (the task has already moved off the agent by the time `task_fail`/`lease_expired` is logged; see the VOX-F05 amendment), so attaching it would itself violate the honesty doctrine this row's rationale invokes. Every shipped utterance is therefore the shorter `"<Agent name>. <Verb>."` form — except the objective-complete edge on a roster with no orchestrator-class agent, where `Candidate.agent_name` is itself empty and the composer correctly omits the callsign clause too (round-2 fix), leaving the verb-only `"<Verb>."` form, e.g. `"Mission complete."` (see the VOX-F05 amendment and §7's Objective-complete row). The task-clause code path is implemented and unit-tested but never exercised by a real event. |
| **D8** | **Version → v0.8.0.** Requirement prefix → **`VOX-`** (F## functional / N## non-functional). | P3a v0.5.0 → P3b v0.6.0 → P3c v0.7.0 → P3d v0.8.0; per-slice prefix like `HUD-`/`DECK-`. |
| **D9** | **Default unmuted**, with mute persisted GUI-locally in `prefs.json` alongside the hero selection — never in `herd.db`. | An announcer muted by default is an announcer nobody discovers. `prefs.json` is the established GUI-local pathway (`GUI-N03`). |
| **D10** | **All text always fits its box** — graceful truncation/ellipsis, zero overflow — at 1440×900 and narrower. | Carried from `DECK-D11`; Albert's standing approval condition. |

## 4. Requirements

Each is testable and traced to a `T-##` in §11.

### Functional

- **VOX-F01** — The app **shall** render a **VOX strip** in the top chrome (`.head`), visible in all four
  views, containing: the announcer face, the literal label `VOX`, a state word, the last utterance (or a
  standing-by placeholder), a level meter, and a mute button. It **shall** render exactly four states —
  **READY** (idle, face desaturated), **SPEAKING** (face lit, eye-bloom, meter animating, rim glow),
  **MUTED** (amber, slashed speaker icon), **OFFLINE** (dimmed; `agent-voice` unavailable or disabled).
- **VOX-F02** — The backend **shall** treat an event as *eligible* when either: (a) an `AlertDto` appears in
  a snapshot whose `agent + kind` key was **not** present in the previous snapshot's alert set; or (b) a new
  `FeedItemDto` arrives whose `kind` is in the allow-list `{ task_fail, lease_expired, loop_break }`; or
  (c) the objective transitions to complete (`done == total`, `total > 0`). No other event is eligible.
- **VOX-F03** — Alert onset keys **shall** be tracked across snapshots: a key is added when its alert first
  appears and **removed when the alert is no longer present**, so a condition that clears and recurs is
  announced again. The onset set **shall** be bounded and reset on workspace change.
  **Amended after execution (2026-07-20):** "no longer present" is evaluated through a
  **`VOX_ONSET_HYSTERESIS_MS` (45s) hysteresis** — a key releases only once continuously absent for the
  full window, not on the first missing tick. Without it, a presence-derived alert (`idle`/`down`) that
  blips fresh/stale across the ~30s heartbeat boundary would release and re-announce roughly every
  heartbeat for a perfectly healthy agent. Separately, the **first `observe_snapshot` call since
  construction or a workspace reset primes the onset set silently** — it adopts whatever is already
  standing as baseline rather than announcing it, so opening the GUI on an already-troubled workspace
  doesn't immediately narrate every pre-existing condition as a fresh occurrence. `observe_snapshot`
  therefore takes an injected `now: Instant` so hysteresis is testable without sleeping.
- **VOX-F04** — Utterances **shall** be rate-limited by a **global cooldown** (`VOX_COOLDOWN_MS`, default
  2500ms) and **coalesced**: when eligible events arrive while an utterance is in flight or cooling, the
  oldest is spoken and the remainder collapse into a single spoken tail naming the count. Coalescing
  **shall not** silently drop events — every collapsed event still appears in the Voice Log.
  **Amended after execution (2026-07-20):** coalescing is **not scoped to a single batch**. With a 25ms
  watcher tick, two eligible events essentially never land in the same batch, so the plan's original
  per-batch design almost never actually coalesced anything — the `(+N more)` tail was nearly always
  absent — and worse, a `danger` alert arriving inside the cooldown was suppressed *and* had its onset
  key latched, so it was never spoken at all. `Announcer::gate` instead maintains a **persistent `pending`
  queue across calls**, oldest-queued-first: a candidate that misses this call's gate joins the same
  backlog a candidate from many calls ago may still be waiting in, and the eventual `(+N more)` tail
  reflects the true backlog depth, not just the current call's batch. The queue is bounded on two
  independent axes so a long muted/offline/disabled stretch can never replay hours of history once the
  gate lifts: a hard cap **`VOX_PENDING_CAP` = 50** (oldest evicted first) and a staleness ceiling
  **`VOX_PENDING_TTL_MS` = 60000ms** (an entry older than this is silently dropped rather than eventually
  spoken — it was already logged once as a suppressed `Verdict` at the moment it was queued, so nothing is
  lost from the Voice Log). A genuinely standing condition re-arms on its own via the VOX-F03 onset
  hysteresis, so nothing important is permanently silenced.
- **VOX-F05** — The backend **shall** compose the utterance per **D7** from DTO fields only:
  `<AgentCardDto.name>. <verb_of(kind) in sentence case>. <AgentTaskDto.title, truncated>.` The task clause
  **shall** be omitted entirely when the event carries no task. Titles **shall** be truncated to at most
  `VOX_TITLE_WORDS` (default 8) words on a word boundary, with no ellipsis character spoken. Task **ids
  shall never be spoken** (they are base36 randoms). The composed string **shall** be carried on the emitted
  DTO — never assembled in TypeScript.
  **Amended after execution (2026-07-20):** two corrections against the original design. **(1)** For
  `task_fail`, the spoken *agent* is **not** `FeedItemDto.agent`. `drover task fail` logs the CALLER (the
  reviewer who ran the review-gate verb), not the worker whose task failed — the task is already requeued
  to its live assignee before the event is even logged. The composer instead resolves the agent through a
  `task_id → assignee` map built from each snapshot's board, which is why `FeedItemDto` gained
  `task_id: Option<String>` (§10); it **stays silent** if the assignee cannot be resolved, rather than ever
  speaking the reviewer as the failing party. **(2)** In the shipped code, `Candidate.task_title` is
  **always `None`** for every allow-listed feed kind and every alert — the only available task-title
  source (the roster's cached `AgentCardDto.task`) was found to name the *wrong* task in exactly this
  situation, since a lease/failure event fires only after the task has already moved off the agent, so
  attaching it would itself be a VOX-N03 violation. The task clause therefore correctly omits per the
  requirement above, but no live event currently supplies a title to include — every shipped utterance is
  `"<Agent name>. <Verb>."` only — with one further reduction: the objective-complete edge on a roster
  with no orchestrator-class agent resolves an empty `agent_name` too (§7's Objective-complete row), and
  the composer correctly omits an empty callsign clause the same way it omits an absent task clause
  (round-2 fix), so that one case ships the verb-only `"<Verb>."` form, e.g. `"Mission complete."`. A real
  per-event task title needs the task id threaded through `AlertDto`
  too; tracked as backlog, out of this slice's scope.
- **VOX-F06** — The backend **shall** speak by invoking the resolved `agent-voice` binary as
  `agent-voice say <text>` with an **argv array**, on a blocking-pool task, and **shall** transition the
  strip SPEAKING → READY when the child exits. A non-zero exit or spawn failure **shall** mark the announcer
  OFFLINE and log the reason, never retry in a loop.
  **Amended after execution (2026-07-20):** the SPEAKING → READY transition is carried by **two separate
  IPC events**, not one DTO. `announce` (emitted synchronously when a verdict is decided) carries the
  initial `speaking` state; a second event, **`announce_done { id, error }`**, is emitted from the
  blocking-pool task once the child actually exits (or immediately, if no binary could be resolved at
  all). Because these are emitted from different threads with no ordering guarantee against a newer
  `announce`, both carry the **same monotonic correlation id** (`Verdict::id` / `AnnounceDto.id`) so the
  webview can discard a stale `announce_done` from a slower, earlier utterance instead of incorrectly
  clearing SPEAKING for a newer one. See §10.
- **VOX-F07** — The strip **shall** expose a **mute toggle**. Muting **shall** take effect immediately
  (an in-flight utterance is not interrupted; no queued or subsequent one is spoken), persist to
  `prefs.json`, and restore on next launch. Default is **unmuted** (D9).
- **VOX-F08** — The app **shall** render a **Voice Log** (opened from the strip) listing, newest-first:
  timestamp, verb, and either the spoken utterance or — for a suppressed event — the utterance struck
  through with its reason from `{ muted, cooldown coalesced, rate ceiling reached, previous utterance
  still playing, agent-voice unavailable, agent-voice disabled }`. It **shall** show running
  spoken/suppressed counts and be capped as a ring buffer.
  **Amended after execution (2026-07-20, whole-branch review MUST-FIX 3):** the reason set above
  replaces the original, which read `{ muted, onset dedupe, cooldown coalesced, agent-voice
  unavailable, agent-voice disabled }` — wrong in both directions. `onset dedupe` never shipped:
  `Announcer::onset_dedupe_verdicts` was fully implemented and unit-tested but had zero production
  call sites (the Voice Log renders only rows arriving on the `announce` event), so it was removed
  as genuinely dead code rather than wired in — wiring it naively would have been actively harmful,
  since it returns one verdict per *standing* alert on every ~25ms watcher tick; two standing alerts
  would push ~80 rows/second into the 200-entry ring, evicting every real row within ~2.5s. The
  original list also omitted two reasons the shipped `Suppress` enum always had: `rate ceiling
  reached` (VOX-N09) and `previous utterance still playing` (the in-flight guard, §9/Phase C).
- **VOX-F09** — The announcer's art **shall** be served via the existing `persona_image` data-URL command
  extended with an announcer key (D6). A missing asset **shall** degrade to a styled empty chip, never a
  broken image.
- **VOX-F10** — `Persona::voice` **shall** be removed from the struct, its constructor, and the manifest
  round-trip, with deserialization of an existing `voice:` key remaining non-fatal (ignored, not an error)
  so pre-existing `.drover/personas.yml` files keep loading.

### Non-functional

- **VOX-N01** — The announcer **shall not** open a writable DB handle, mutate `herd.db`, or add any domain
  write path. It is a pure observer plus an outbound process spawn. (Carried: `DECK-N01`.)
- **VOX-N02** — Announcer work **shall not** block the watcher poll loop or the webview. Eligibility and
  composition are cheap and synchronous; the `agent-voice` spawn runs on the blocking pool.
- **VOX-N03** — **Data honesty.** Every spoken token **shall** derive from a real DTO field via a formula
  documented in §7. The golden fixture **shall** be extended so composed utterances are pinned by test; no
  utterance text is authored in TypeScript, and no invented urgency, count, or severity language is spoken.
- **VOX-N04** — **No voice assets in the repo.** The build **shall not** contain ElevenLabs keys, voice ids,
  `line_templates.json`, generated audio, or scanner sounds. The only new binary assets are the announcer
  images derived from Albert's source (D6). A test **shall** assert the announcer allow-list contains no
  credential-bearing arguments.
- **VOX-N05** — **Honest degradation.** When `agent-voice` is unresolvable, reports `enabled=false`, or fails
  to run, the strip **shall** show OFFLINE with a hover reason and the Voice Log **shall** record suppressed
  entries. The rest of the GUI is unaffected. The announcer **shall not** be a startup dependency.
- **VOX-N06** — Binary resolution **shall** reuse the P3c resolver, generalized to take a binary **name**:
  configured prefs path → `PATH` scan → typed error. Because `agent-voice` conventionally lives in
  `~/.local/bin` — **not** on a Finder-launched app's `PATH` — the resolver **shall** also probe
  `$HOME/.local/bin` before failing, and the configured-path tier **shall** be settable.
- **VOX-N07** — `agent-voice` **shall** be spawned with an **argv array** (no shell string interpolation);
  the utterance is passed as a discrete argument. (Carried: `DECK-N02`/`DECK-N07`.)
- **VOX-N08** — **Accessibility & motion.** The utterance line **shall** be an `aria-live="polite"` region
  so the announcer is usable with sound off; the mute button **shall** be a labeled `aria-pressed` control.
  Under `prefers-reduced-motion` the meter and eye-bloom **shall not** animate while state stays legible.
- **VOX-N09** — **Cost ceiling.** The announcer **shall** enforce a hard ceiling of utterances per rolling
  minute (`VOX_MAX_PER_MIN`, default 12); events beyond it are logged as suppressed, never spoken.
- **VOX-N10** — **Text fit (D10).** Long agent names, task titles and utterances **shall** truncate with
  ellipsis in the strip and wrap cleanly in the Voice Log; no overflow or clipping at 1440×900 or narrower.
  **Amended after execution (2026-07-20):** truncation alone was insufficient. At 1440px wide the strip's
  fixed-width `.txt` block — driven by the `VOX <state>` label's own floor, not the truncated utterance
  line — pushed `.head`'s floor past the viewport, silently clipped by `body{overflow:hidden}`. The fix is
  a **narrow-window collapse**, not further truncation: below **1400px** the strip visually hides its
  `.txt` block (face, the mute button, and the focusable log-opening button remain visible). **Amended
  after execution, round 2 (2026-07-20):** the collapse is a `clip` technique (`position:absolute` +
  1×1px + `clip:rect(0,0,0,0)`), not `display:none` — `display:none` would remove `.txt`'s `aria-live`
  utterance line (VOX-N08) from the accessibility tree entirely, silently regressing the sound-off/
  screen-reader path this same requirement exists to protect (MUST-FIX 4, whole-branch review); the clip
  idiom keeps that region announcing while costing `.head`'s row the same zero width `display:none` did.
  The log-opening button is an *additional* keyboard/AT path to the full Voice Log, not the only route to
  the state/last-utterance information once the text is visually hidden, since the aria-live region is
  still present. Below **1300px** the strip additionally tightens its own internal gap. Both breakpoints
  are scoped to `.vox` only — no other chrome
  element is touched (a first attempt that reached into the shared header was reverted on review). Measured
  through same-origin iframes (jsdom has no `matchMedia`) at seven real viewport widths, 1600 down to 1200;
  a native-Tauri-window pass was not yet possible in this environment (no bundled `.app`, no `tauri` CLI)
  and remains outstanding, tracked as backlog. See the CSS comment above
  `@media (max-width:1400px){ .vox ... }` in `gui/ui/src/theme.css`.

## 5. Use cases (black-box)

1. **A lease is about to expire while the operator is reading the Deck.** The watcher observes the alert
   (kind `lease`, which fires while time still remains — `dto.rs::LEASE_WARN_MS`); its `coder-1+lease` key
   is new; the backend composes `"Coder. Lease expiring."`, spawns `agent-voice say`, and emits `announce`
   with a fresh correlation id. The strip — visible on the Deck — lights SPEAKING, shows the line, then
   settles to READY once the matching `announce_done` arrives. The Voice Log records it.

   **Amended after execution (2026-07-20):** the original walkthrough read *"A lease expires... composes
   'Coder. Lease expired. Refactor the parser.'"* — wrong on two counts. The alert that actually fires here
   is `lease` (expir**ing**, with time still left); *"Lease expired"* is the wording of the separate
   `lease_expired` **feed** kind, which fires later, once the lease has actually lapsed. And no shipped
   candidate ever carries a task title (see the VOX-F05 amendment), so the task clause never speaks here
   either — the corrected line above is what the shipped code actually produces.
2. **The same alert persists.** Every subsequent snapshot still contains `coder-1+lease`. The onset key is
   already held, so `observe_snapshot` produces no candidate for it at all — nothing is spoken, and nothing
   is logged. When the lease is renewed the key is dropped (after `VOX_ONSET_HYSTERESIS_MS` of continuous
   absence — VOX-F03); if it expires again later, it speaks again.

   **Amended after execution (2026-07-20):** the original walkthrough promised a suppressed Voice Log row
   reading *already announced (onset dedupe)*. That mechanism (`Announcer::onset_dedupe_verdicts` /
   `Suppress::OnsetDedupe`) was implemented and unit-tested but never called from `main.rs`, and the
   whole-branch review (MUST-FIX 3, 2026-07-20) removed it as dead code rather than wire it in — see the
   VOX-F08 amendment above for why. Corrected walkthrough: nothing is spoken and **nothing is logged** for
   a persisting alert; the Voice Log row from its first onset stands as the record, and the operator learns
   the condition is still active from the HUD card, which stays lit for as long as `AlertDto` reports it.
3. **A cascade.** Four eligible events land inside the cooldown. The first is spoken with a `(+3 more)`
   tail; all four appear in the Voice Log, three marked *cooldown coalesced*. The announcer never overlaps
   itself.
4. **Operator mutes.** They click the speaker; the icon slashes amber and the state reads MUTED. Subsequent
   eligible events are logged as suppressed with reason *muted* and nothing is spoken. Relaunching the app
   keeps it muted.
5. **`agent-voice` is not installed** (or `agent-voice status` reports `enabled=false`). The strip renders
   OFFLINE with a hover reason; every eligible event is logged suppressed with that reason. No dialog, no
   retry storm, no impact on the other four views.
6. **Objective completes.** `done == total` on a non-empty board triggers `"Overlord. Mission complete."`
   — the one celebratory line, spoken once per objective transition.
7. **Sound is off entirely** (headphones out, or a screen-reader user). The `aria-live` utterance line makes
   every announcement readable, and the Voice Log is the full transcript.

## 6. Architecture & data flow

Reads unchanged. The announcer is a **new consumer of the existing snapshot/events pipeline** plus one
outbound spawn — it introduces no new read path and no DB write.

> **Amended after execution (2026-07-20):** the diagram and bullets below have been corrected in two
> load-bearing ways from the original design. `watcher.rs` is **unmodified** — the announcer hooks into
> `TauriSink` (`main.rs`'s existing `EventSink` impl), not into the watcher loop itself. And playback
> completion is now a **second IPC event** (`announce_done`, correlation-id-matched to `announce`), not an
> implicit state flip inside one DTO. See the VOX-F06/D3 amendments and §10 for the exact shapes.

```
        ┌──────────────────────── drover-gui process (observer) ──────────────────────────┐
 READ   │  watcher.rs (RO conn, query_only) ─25ms data_version─▶ Snapshot ─▶ ArenaDto ┐    │
 (UN-   │       └─▶ FeedItemDto tail ─▶ TauriSink::snapshot()/events() (impl EventSink)│    │ webview
 TOUCHED│                            │   emit "snapshot"/"events" (unchanged pipeline) ┼─▶  │ (4 views)
 by VOX)│                            ▼                                                │    │
        │                                                                              │    │
 VOX    │   TauriSink (main.rs) calls into announcer.rs on each tick:                  │    │
 (new)  │        │  eligibility (F02): alert onset set w/ 45s hysteresis (F03)         │    │
        │        │  + allow-listed feed kinds, `task_fail` resolved to its real        │    │
        │        │  board assignee, not the event's own `agent` (F05)                  │    │
        │        ├─▶ gate(): persistent `pending` queue across calls, oldest-first,    │    │
        │        │   bounded by VOX_PENDING_CAP=50 + VOX_PENDING_TTL_MS=60s (F04),     │    │
        │        │   plus the per-minute ceiling (N09)                                 │    │
        │        ├─▶ compose utterance from DTO fields ONLY (F05/D7, §7)               │    │
        │        ├─▶ emit "announce" {id, state, utterance, verb, suppressed_reason} ──┼─▶  │ VoxStrip
        │        │                                              (display + log only)   │    │ VoiceLog
        │        └─▶ spawn_blocking: `agent-voice say <text>`  (argv array, N07)       │    │
        │                 resolve_bin("agent-voice", …)  (N06: prefs → PATH → ~/.local/bin)│
        │                 exit ok ─▶ emit "announce_done" {id, error:None} ─▶ READY     │    │
        │                 exit err/absent ─▶ emit "announce_done" {id, error} ─▶       │    │
        │                                          OFFLINE + reason (N05)              │    │
        │                 (id = the SAME monotonic Verdict::id as the matching         │    │
        │                  "announce" — a stale done from a slow utterance can't       │    │
        │                  clear a newer one's SPEAKING state, F06)                    │    │
        │                                                                              │    │
 PREFS  │  invoke("set_announcer_muted", bool) ─▶ prefs.json (GUI-local, D9)           │    │
        └──────────────────────────────────────────────────────────────────────────────────┘
                    │ audio plays via the OS; ElevenLabs synthesis happens inside agent-voice
                    ▼                (no keys, voice ids or audio assets in this repo — N04)
             ~/.local/share/agent-voice · ~/.config/agent-voice/.env   (external, untouched)
```

- **New backend (`gui/src-tauri`):** `announcer.rs` — the eligibility state machine (onset set + hysteresis,
  a persistent cooldown/coalescing `pending` queue bounded by `VOX_PENDING_CAP`/`VOX_PENDING_TTL_MS`,
  rolling-minute counter), utterance composition, and the `agent-voice` runner. `main.rs` gains a
  `set_announcer_muted` command, an `announcer_status` command, generalizes `resolve_bin` to take a binary
  name, and adds the `TauriSink` hook plus the `announce_done`/`AnnounceDoneDto` emit; `appstate.rs` gains
  `AppPrefs::announcer_muted` and `agent_voice_path`; `personas.rs` gains the announcer image key.
  **`watcher.rs` is unmodified** (see amendment above). `dto.rs` gains `AnnounceDto` (with a monotonic
  `id`) and `FeedItemDto` gains `task_id: Option<String>` (needed to resolve `task_fail`'s real assignee —
  VOX-F05 amendment).
- **drover crate:** `src/personas.rs` — remove `Persona::voice` (F10) and resolve the `security` entry (§8).
- **Frontend (`gui/ui`):** `components/VoxStrip.tsx` + `components/VoiceLog.tsx`; additive `api.ts`
  listener + wrapper (now for both `announce` and `announce_done`); additive store slice (`announcer`
  state, log ring buffer, muted, in-flight correlation id). `TopNav.tsx` mounts the strip. No component
  composes utterance text (N03).

## 7. Data mapping — honest derivations

| Spoken / displayed token | Source |
|---|---|
| Callsign (`"Coder"`) | `AgentCardDto.name` — the same name the roster renders. **Amended after execution:** for `task_fail` specifically, the callsign is resolved via a `task_id → assignee` map built from the board (`FeedItemDto.task_id` → `TaskNodeDto.assignee`), not from the event's own `agent` field (the reviewer who called `drover task fail` — VOX-F05). **Known limitation (Albert-accepted, Phase B):** `AgentCardDto.name` resolves per **role**, not per agent instance, so two agents sharing a role (the default teams' two `worker`s) share one spoken callsign — speech stays WYSIWYG with the roster cards, which have the same limitation; the real fix is per-instance personas, tracked as backlog |
| Verb (`"Lease expired"`) | `verb_of(kind)` in `dto.rs` — the **same map** the chronicle renders, lower-cased to sentence case for speech. **Amended after execution:** the two lease-related kinds resolve to different wording from the same map family — the `lease` **alert** (fires with time still left) speaks *"Lease expiring"*; the `lease_expired` **feed** kind (fires once the lease has actually lapsed) speaks *"Lease expired"* |
| Task clause (`"Refactor the parser"`) | `AgentTaskDto.title` of the actor's active task, truncated to `VOX_TITLE_WORDS` on a word boundary; omitted when there is no task. The **id is never spoken** (base36 random, unintelligible aloud) though the Voice Log may display it. **Amended after execution:** in the shipped code this clause is **never populated** — `Candidate.task_title` is hardcoded `None` at every production call site. The roster's cached `AgentCardDto.task` (the only title source that exists today) was found to reliably name the wrong task for every spoken kind, since the task has already moved off the agent by the time the event is logged, so using it would itself violate honesty. Every shipped utterance is therefore the shorter `<Agent name>. <Verb>.` form — except the objective-complete edge with no orchestrator-class agent in the roster (see the Objective-complete row below), where the callsign clause is *also* correctly omitted, leaving the verb-only `<Verb>.` form, e.g. `Mission complete.` (round-2 fix). The composer's task-clause code path is implemented and unit-tested but never exercised by a real event |
| Alert utterance | `AlertDto.severity` selects the log's severity stripe only — it is **not** spoken as a word |
| Objective-complete utterance | `ObjectiveDto.done == total && total > 0` edge; agent = the orchestrator from the roster. **Amended after execution (round-2 fix):** the roster lookup (`class == "orchestrator"`) is `Option`-typed — a herd composed with no orchestrator bay (P3c's Compose deck does not require one) resolves an empty `(agent_id, agent_name)` rather than inventing a herd-wide name (VOX-N03). `compose` correctly omits the callsign clause for an empty `agent_name` the same way it omits an absent task clause, so this case speaks/logs the verb-only `"Mission complete."`, not a malformed `". Mission complete."`. See the D7 and VOX-F05 amendments above. |
| Onset key | `AlertDto.agent + ":" + AlertDto.kind` — synthetic, because `AlertDto` has no id (F03). **Amended after execution:** release of a held key is gated by `VOX_ONSET_HYSTERESIS_MS` (45s of continuous absence), not the first missing tick — see the VOX-F03 amendment |
| Strip state | announcer state machine (F01), not inferred client-side |
| Suppressed reason | the branch that rejected the event (F08) — a real cause, never a generic "skipped" |
| Announcer face / booth art | `assets/announcer/*` via `persona_image` (D6) |

**Not derivable, therefore not spoken:** urgency adjectives, counts the DTO does not carry, elapsed-time
prose beyond the DTO's own `ago` strings, and any assessment of severity beyond the `severity` field.

## 8. Config & security

- **No new secrets, and none may enter the repo (N04).** ElevenLabs credentials live in
  `~/.config/agent-voice/.env` and are read by `agent-voice` alone. drover never reads, forwards, or logs
  them; the profile/voice-id selection is `agent-voice`'s global state, not drover's.
- **Binary resolution (N06):** configured `prefs.agent_voice_path` → `PATH` → `$HOME/.local/bin` → typed
  error. The `$HOME/.local/bin` tier is required, not cosmetic: a Finder-launched `.app` inherits a minimal
  `PATH` that excludes it.
- **Argument safety (N07):** argv array; the utterance is one discrete argument. Agent names and task titles
  originate in the workspace and are never shell-interpolated.
- **Enablement is external.** `agent-voice status` reports `enabled`; drover **respects** it (renders
  OFFLINE) and never calls `enable`/`disable`/`switch` — the operator's central voice state is not drover's
  to mutate. The allow-list is exactly `{ say }`; `scanner`, `switch`, `enable`, `disable` are rejected.
- **`security` persona resolution:** the manifest ships a `security` entry whose role is absent from
  `BUILTIN_ROLES`, so it renders nowhere. P3d resolves it **by documenting it as an intentional staged
  placeholder** in `personas.rs` (a comment already hints at this) and adding a test asserting every
  non-placeholder persona key is a real role — turning a silent inconsistency into a pinned invariant. It is
  **not** promoted to a builtin role (that is a drover-crate role decision, not a GUI slice).
- **`Persona::alt_image` retained (D5):** unused by P3d — the speaking state is CSS over one asset — but it
  remains a coherent future affordance for roster art. Its doc comment must state that it has no consumer.

## 9. Durability & failure modes

| Failure | Behavior |
|---|---|
| `agent-voice` binary not found | Strip OFFLINE with reason; eligible events logged suppressed; no dialog, no retry loop (N05) |
| `agent-voice status` reports `enabled=false` | Strip OFFLINE with reason *agent-voice disabled*; drover never flips it (§8) |
| `agent-voice say` exits non-zero (no network, API error, quota) | Utterance marked suppressed with the exit reason; announcer marks OFFLINE; re-probes on the next eligible event, not on a timer |
| Synthesis slower than the cooldown | Coalescing (F04) holds the queue; the strip stays SPEAKING until the child exits — the state is driven by process exit, not a fixed timer |
| Watcher goes stale / workspace closed | Onset set, roster caches and the `pending` queue reset (F03). **Amended after execution:** `Announcer::reset()` deliberately does **not** clear `availability`/`voice_bin`/`muted`, the rolling-minute ceiling, or the in-flight `speaking` guard — those are process/spend-control state, not per-workspace state, and a child `agent-voice say` from the OLD workspace, if still actually running, is never killed on a workspace swap. `speaking` surviving the reset is what stops a fresh utterance for the NEW workspace from overlapping that still-playing audio; it is not accurate to say "no utterance survives a workspace change" |
| Event storm | Cooldown + coalescing + the per-minute ceiling (N09) bound both audio and spend; everything is still logged. **Amended after execution:** the backlog behind coalescing is additionally bounded by `VOX_PENDING_CAP` (50, oldest evicted) and `VOX_PENDING_TTL_MS` (60s) so a long muted/offline/disabled stretch can never replay hours of history once the gate lifts — see VOX-F04 |
| `prefs.json` unwritable | Mute applies for the session and fails silently to persist — never blocks the toggle |
| Missing announcer asset | Styled empty chip; strip otherwise fully functional (F09) |
| Pre-existing `personas.yml` carrying `voice:` | Key ignored on deserialize, not an error (F10) |

## 10. Command / IPC surface (new — additive, backward-compatible)

**New Tauri commands:**
- `set_announcer_muted(muted: bool)` — persists to `prefs.json`; returns the applied value.
- `announcer_status() -> AnnouncerStatus { available: bool, reason: Option<String>, muted: bool }` —
  resolves the binary and reads `agent-voice status`; called on mount and after a failure.

**New IPC events (two, not one — amended after execution, 2026-07-20; see the VOX-F06/D3 amendments):**
- `announce` carrying `AnnounceDto { id: u64, state, utterance, verb, agent, severity,
  suppressed_reason: Option<String>, ts }` — `id` is a monotonic correlation id
  (`announcer::Verdict::id`), added because `announce` and its completion are emitted from different
  threads with no ordering guarantee (below).
- `announce_done` carrying `AnnounceDoneDto { id: u64, error: Option<String> }` — emitted from the
  blocking-pool task once the `agent-voice say` child actually exits, or immediately if no binary could be
  resolved at all. The webview uses `id` to discard a stale `announce_done` from an earlier, slower
  utterance rather than incorrectly clearing SPEAKING for a newer one.

**Extended:** `persona_image(class)` accepts the announcer key (D6). `FeedItemDto` gains
`task_id: Option<String>` (amended after execution — needed to resolve `task_fail`'s real assignee, see
the VOX-F05 amendment), mirrored in TypeScript as `FeedItem.task_id`. Both are additive and
backward-compatible.

**No new drover CLI verbs.** P3d adds nothing to the drover binary's surface; the only crate change is the
removal of `Persona::voice` (F10) and the persona-key invariant test (§8).

**External command used (not owned):** `agent-voice say <text>` — allow-list of exactly one verb.

## 11. Testing strategy & traceability

Frontend TDD runner = Vitest; Rust for the announcer state machine, composition and resolver; final joined
gate = `./gate.sh` (cargo test + clippy `-D warnings` + fmt + Vitest + `vite build`) + a live in-browser smoke.

| Test | Kind | Covers |
|---|---|---|
| T-01 alert onset: a new `agent+kind` is eligible; the same key on the next snapshot is **not**; the key is dropped when the alert clears and re-fires on recurrence (amended: only after `VOX_ONSET_HYSTERESIS_MS` of continuous absence; the first observation since construction/reset primes silently) | unit (rust) | VOX-F02, F03, D2 |
| T-02 feed allow-list: `task_fail`/`lease_expired`/`loop_break` eligible; `task_claim`/`send`/`nudge`/`agent_join`/`task_review`/heartbeat rejected | unit (rust) | VOX-F02, D2 |
| T-03 objective-complete fires once on the `done==total` edge (and not when `total==0`, nor repeatedly) | unit (rust) | VOX-F02 |
| T-04 cooldown + coalescing: N events inside the window produce **one** utterance with a `(+N-1)` tail and **N** log rows, none dropped (amended: coalescing is over the persistent `pending` queue across calls, not one batch; also covers `VOX_PENDING_CAP`/`VOX_PENDING_TTL_MS` eviction) | unit (rust) | VOX-F04, F08 |
| T-05 per-minute ceiling suppresses beyond `VOX_MAX_PER_MIN` and logs the reason | unit (rust) | VOX-N09 |
| T-06 utterance composition matches D7 exactly for each allow-listed kind; task clause omitted when absent; long titles truncate on a word boundary at `VOX_TITLE_WORDS`; **the task id is never spoken**; **verb comes from `verb_of`, not a second map** (amended: also pins that no production call site ever supplies a task title, and that `task_fail`'s agent is resolved via the board assignee, not the event's own `agent`) | unit (rust) | VOX-F05, N03, D7 |
| T-07 `resolve_bin` generalized by name: configured → PATH → `$HOME/.local/bin` → typed error; `drover` resolution unchanged (regression) | unit (rust) | VOX-N06 |
| T-08 the runner spawns an argv array and its allow-list accepts `say` only — rejects `scanner`/`switch`/`enable`/`disable`; no argument carries a credential | unit (rust) | VOX-N04, N07, §8 |
| T-09 spawn failure / non-zero exit → OFFLINE + reason, suppressed log row, **no retry loop** | unit (rust) | VOX-F06, N05 |
| T-10 muted: nothing spawns, events log suppressed with reason `muted`; in-flight utterance is not interrupted; value persists to and reloads from `prefs.json`; **default is unmuted** | unit (rust) | VOX-F07, D9 |
| T-11 `Persona::voice` is gone; a `personas.yml` containing `voice:` still deserializes; every non-placeholder persona key is a real role | unit (rust) | VOX-F10, D5, §8 |
| T-12 golden fixture extended with composed utterances; `golden_fixture_is_current` green | unit (rust) | VOX-N03 |
| T-12b announcer opens **no** DB handle and issues no domain write (store stays `query_only`); eligibility + composition complete within a watcher tick budget and the `agent-voice` spawn is off the poll thread | unit (rust) | VOX-N01, N02 |
| T-13 VoxStrip renders all four states with the right face treatment, label and icon; state comes from the DTO, never inferred | vitest | VOX-F01, N03 |
| T-14 mute button is a labeled `aria-pressed` control and round-trips through the store; utterance line is `aria-live="polite"` | vitest | VOX-F07, N08 |
| T-15 Voice Log lists spoken and suppressed rows newest-first with reasons, running counts, and ring-buffer cap | vitest | VOX-F08 |
| T-16 strip is present in all four views and does not shift the tablist or the HUD/Deck full-page layouts | vitest | VOX-F01, D4 |
| T-17 no component composes utterance text; the store holds no derivation logic | vitest | VOX-N03, D3 |
| T-18 reduced-motion suppresses meter + eye-bloom animation while state stays legible | vitest | VOX-N08 |
| T-19 text-fit: long agent names / task titles / utterances truncate in the strip and wrap in the log | vitest | VOX-N10, D10 |
| T-20 missing announcer asset → styled empty chip, no broken image | vitest | VOX-F09 |
| T-21 live in-browser smoke: real workspace, force an eligible event, confirm audible speech via the real `agent-voice`, mute mid-flight, kill the binary path to exercise OFFLINE — layout and audio jsdom cannot see | smoke | VOX-F01–F09, N05, N10 |

## 12. Module layout

**drover crate (subtractive + a test):**
- `src/personas.rs` — remove `Persona::voice` (field, constructor arg, doc header); keep `alt_image` with a
  "no consumer" doc note; add the persona-key/role invariant test; document the `security` placeholder.

**gui/src-tauri (additive):**
- `src/announcer.rs` — **new.** `Announcer` state (onset `HashSet` + hysteresis `HashMap`, a persistent
  `pending: VecDeque` bounded by `VOX_PENDING_CAP`/`VOX_PENDING_TTL_MS`, rolling-minute counter, muted flag,
  availability, a monotonic `Verdict::id` counter), `observe_snapshot(...)`/`observe_events(...)`,
  `compose(...)`, `gate(...)` (the coalescing/cooldown/mute/rate-ceiling state machine), and the
  suppression-reason enum. The `agent-voice` spawn itself (`speak_blocking`) lives in `main.rs`, not here.
- `src/main.rs` — generalize `resolve_bin(name, configured, path_var)` (plus a `$HOME/.local/bin` tier),
  add `set_announcer_muted` + `announcer_status`, add `TauriSink` (the `EventSink` impl that hooks the
  announcer — **amended after execution:** this replaces the original plan of hooking `watcher.rs`
  directly, see below), the `gate_and_resolve` helper, `speak_blocking`/`finish_speech`, and the
  `announce`/`announce_done` emits; register the two commands in `invoke_handler`.
- `src/appstate.rs` — `AppPrefs { announcer_muted: bool, agent_voice_path: Option<String> }` (both
  `#[serde(default)]`).
- `src/watcher.rs` — **amended after execution: unmodified.** The plan called for "one call into the
  announcer per tick" here; instead the hook lives in `TauriSink` (`main.rs`), the concrete `EventSink`
  implementation `watcher.rs` already calls through its existing trait boundary. `watcher.rs` stays fully
  decoupled and untouched — see §6.
- `src/dto.rs` — `AnnounceDto` (with a monotonic `id: u64`); `FeedItemDto` gains `task_id: Option<String>`
  (amended after execution, needed for `task_fail`'s assignee resolution); `verb_of` gains a sentence-case
  accessor for speech (one map, not two).
- `src/personas.rs` — announcer image key for `persona_image`.

**gui/ui (additive):**
- `src/components/VoxStrip.tsx`, `src/components/VoiceLog.tsx`.
- `src/store.ts` — announcer slice (state, last utterance, log ring buffer, muted, in-flight correlation id
  — amended after execution to track `announce`/`announce_done` pairing). No derivation.
- `src/api.ts` — `listen<Announce>("announce")`, `listen("announce_done")` (amended after execution — a
  second listener), `setAnnouncerMuted`, `announcerStatus`.
- `src/types.ts` — `Announce`, `AnnouncerStatus` mirrors (`Announce` amended to carry `id`).
- `src/components/TopNav.tsx` — mount `<VoxStrip />`; `src/theme.css` — the `.vox` block ported from
  `gui/design/vox-strip.html`, plus narrow-window collapse media queries added after execution (VOX-N10
  amendment).

**assets:**
- `assets/announcer/{vox-source.png, vox-avatar.png, vox-booth.jpg}` — the only new binaries (N04).

## 13. Open risks

- **`agent-voice` is a personal, external tool.** drover-gui gains a dependency it does not own and cannot
  version. Mitigated by N05 (absence is a first-class state, never a startup failure) and by the single-verb
  allow-list. Anyone without `agent-voice` gets a silent-but-honest announcer, not a broken app.
- **ElevenLabs cost and latency are outside drover's control.** Mitigated by D2's sparse trigger set, F04's
  cooldown/coalescing and N09's per-minute ceiling — but a pathological herd could still spend. The plan
  should verify real end-to-end latency and confirm the SPEAKING state (driven by process exit, §9) does not
  visibly lag the audio.
- **Finder-launched `PATH`.** The `$HOME/.local/bin` tier (N06) is the fix, but a differently-installed
  `agent-voice` still needs the configured-path pref — which currently has **no settings UI** (the same gap
  P3c left for `drover_path`). Backlog: a small settings surface for both binary paths.
- **Onset dedupe vs. flapping conditions.** An alert that clears and recurs every few seconds would re-fire
  each time. The per-minute ceiling bounds the damage; if flapping proves real in practice, a per-key
  re-arm delay is the follow-up.
- **Scanner cues deferred.** `agent-voice scanner --trigger session_start` is a natural fit for opening a
  workspace and is deliberately out of scope (§2). Backlog.
- **Speech is not a log.** The Voice Log is a session ring buffer, not durable history; it is not written to
  `herd.db` (N01) and does not survive a restart. Acceptable for v0.8.0 — the chronicle remains the record.
- **`security` persona stays orphaned.** P3d pins the inconsistency with a test and a comment rather than
  resolving it, because promoting a role is a drover-crate decision. If P4 adds the role, the placeholder
  becomes live with no GUI change.

**Added after execution (2026-07-20) — real gaps surfaced by implementation, not present in the original
design:**

- **No shipped utterance ever includes a task title.** `Candidate.task_title` is hardcoded `None` at every
  production call site (see the VOX-F05/D7 amendments) because the only available title source names the
  wrong task for every spoken kind. A real fix needs the task id threaded through `AlertDto` as well as
  `FeedItemDto` (which already gained it), so alert-derived candidates can resolve a title too. Backlog.
- **Resolved (whole-branch review MUST-FIX 3, 2026-07-20): the "onset dedupe" Voice Log row was removed,
  not wired in.** `Announcer::onset_dedupe_verdicts` and `Suppress::OnsetDedupe` were fully implemented and
  unit-tested, but nothing in `main.rs`'s `TauriSink` wiring ever called the method — genuinely dead code
  behind a stale `#[allow(dead_code)]`. The naive follow-up this bullet used to suggest (call
  `onset_dedupe_verdicts` before `observe_snapshot` each tick) was checked and found actively harmful: the
  method returns one verdict per *standing* alert on **every** ~25ms watcher tick, so two standing alerts
  would push ~80 rows/second into the 200-entry Voice Log ring, evicting every real row within ~2.5s — not
  a "small, well-scoped follow-up". Removed instead; VOX-F08 amended to the reason set that actually ships
  (see its amendment above). A persisting alert now produces no suppressed row at all, matching the §5 Use
  Case 2 amendment — the HUD card, which stays lit for as long as `AlertDto` reports the condition, is the
  operator's signal that it is still active.
- **Shared per-role callsigns (Albert-accepted, Phase B).** `AgentCardDto.name` resolves per role, so the
  default teams' two `worker` agents share one spoken callsign — see the §7 Callsign row. The real fix is
  per-instance personas in `personas.rs`/`teams.rs`, out of this slice's scope.
- **VOX-N10's narrow-window fix is unverified in the native Tauri window.** Measured through same-origin
  iframes at seven real viewport widths (jsdom has no `matchMedia`); a native pass was not possible in this
  environment (`cargo run` yields a bare binary, no bundled `.app`; the `tauri` CLI is absent). Low risk for
  a `max-width` media query over flexbox, but not zero — outstanding, tracked as backlog.
