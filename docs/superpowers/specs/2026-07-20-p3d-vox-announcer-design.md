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
| **D2** | **Two trigger sources, both gated:** (1) **alert onset** — a newly-appearing `AlertDto`, deduped by a synthetic `agent + kind` key; (2) **allow-listed feed kinds** — `task_fail`, `lease_expired`, `loop_break`, plus objective-complete. Everything else is silent. A **global cooldown** plus **burst coalescing** sits on top. | Covers both "something is wrong right now" (standing conditions produce no new feed item, so feed-only would never mention a ten-minute-old outage) and "we finished". `AlertDto` has no id and is recomputed per snapshot, so an onset key is mandatory or the same warning re-fires at watcher frequency. Coalescing stops the announcer talking over itself during a cascade. |
| **D3** | **Rust-owned end to end.** The backend detects eligibility, composes the utterance from DTO fields, and invokes `agent-voice say` (which plays through the OS). The webview receives an `announce` event and renders state + log only — it holds **no** audio element, **no** composition logic, and never invokes `agent-voice` itself. | A spoken sentence is user-visible content; deriving it client-side would break the dumb-renderer doctrine that the golden-fixture test exists to enforce. Keeping playback in Rust also keeps the eligibility state (onset set, cooldown clock) beside the watcher that produces the events. |
| **D4** | **UI surface = a global chrome strip** in `.head`, present in all four views: hexagon face · `VOX` + state · last utterance · animated level meter · mute button. Clicking it opens the **Voice Log**. | Mute must be reachable the instant something speaks that the operator did not want spoken. A HUD- or Deck-owned panel cannot be muted from the view they are actually watching. |
| **D5** | **Persona polish = speaking state + dead-field cleanup.** The VOX face lights on speaking (eye-bloom + rim glow + meter, pure CSS over one asset). **`Persona::voice` is deleted** — D1 makes it permanently unreachable. **`Persona::alt_image` is retained but documented**, and the orphaned `security` entry is resolved (§8). | The announcer gives the roster a voice, so audio and art ship as one coherent feature. `voice` has been declared-and-unread since P3a and D1 forecloses any consumer; carrying it invites a future slice to trip over it. The CSS speaking treatment removes the need for a paired "speaking" art variant entirely. |
| **D6** | **The announcer's face is a square crop of Albert's booth art**, not a roster persona. Assets: `assets/announcer/vox-source.png` (source), `vox-avatar.png` (330² crop, the strip), `vox-booth.jpg` (full 3:2, the Voice Log backdrop). Served over the existing `persona_image` data-URL mechanism, extended with an announcer key. The strip uses the **brand sigil's hexagon clip**, never the roster's card shape. | The art is literally a broadcast booth full of waveform monitors — the announcer archetype. The hexagon reads as chrome furniture: the operator must never mistake the narrator for a squad member. Reusing `persona_image` closes context-map Q8 with no new asset pathway. |
| **D7** | **Utterance shape = terse callsign + fact.** `"<Agent name>. <Verb>. <Task title>."` — e.g. `"Coder. Lease expired. Refactor the parser."` Every token maps to one DTO field. **No connective prose, no editorial clause.** The task reference is the **title**, not the id: ids are base36 randoms (`t-a7x9k2`, `util.rs::short_task_id`) and are unintelligible aloud. Titles are truncated for speech (§7). | ~2s of speech: cheapest per ElevenLabs call, lowest latency, trivially auditable. Flavour text ("operator attention required") asserts something no field says — precisely what the honesty doctrine forbids. Speaking an id would be honest but useless; the title is both. |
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
- **VOX-F04** — Utterances **shall** be rate-limited by a **global cooldown** (`VOX_COOLDOWN_MS`, default
  2500ms) and **coalesced**: when eligible events arrive while an utterance is in flight or cooling, the
  oldest is spoken and the remainder collapse into a single spoken tail naming the count. Coalescing
  **shall not** silently drop events — every collapsed event still appears in the Voice Log.
- **VOX-F05** — The backend **shall** compose the utterance per **D7** from DTO fields only:
  `<AgentCardDto.name>. <verb_of(kind) in sentence case>. <AgentTaskDto.title, truncated>.` The task clause
  **shall** be omitted entirely when the event carries no task. Titles **shall** be truncated to at most
  `VOX_TITLE_WORDS` (default 8) words on a word boundary, with no ellipsis character spoken. Task **ids
  shall never be spoken** (they are base36 randoms). The composed string **shall** be carried on the emitted
  DTO — never assembled in TypeScript.
- **VOX-F06** — The backend **shall** speak by invoking the resolved `agent-voice` binary as
  `agent-voice say <text>` with an **argv array**, on a blocking-pool task, and **shall** transition the
  strip SPEAKING → READY when the child exits. A non-zero exit or spawn failure **shall** mark the announcer
  OFFLINE and log the reason, never retry in a loop.
- **VOX-F07** — The strip **shall** expose a **mute toggle**. Muting **shall** take effect immediately
  (an in-flight utterance is not interrupted; no queued or subsequent one is spoken), persist to
  `prefs.json`, and restore on next launch. Default is **unmuted** (D9).
- **VOX-F08** — The app **shall** render a **Voice Log** (opened from the strip) listing, newest-first:
  timestamp, verb, and either the spoken utterance or — for a suppressed event — the utterance struck
  through with its reason from `{ muted, onset dedupe, cooldown coalesced, agent-voice unavailable,
  agent-voice disabled }`. It **shall** show running spoken/suppressed counts and be capped as a ring buffer.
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

## 5. Use cases (black-box)

1. **A lease expires while the operator is reading the Deck.** The watcher observes the alert; its
   `coder-1+lease` key is new; the backend composes `"Coder. Lease expired. Refactor the parser."`, spawns
   `agent-voice say`, and emits `announce`. The strip — visible on the Deck — lights SPEAKING, shows the
   line, then settles to READY. The Voice Log records it.
2. **The same alert persists.** Every subsequent snapshot still contains `coder-1+lease`. The onset key is
   already held, so nothing is spoken; the Voice Log shows a suppressed row reading *already announced
   (onset dedupe)*. When the lease is renewed the key is dropped; if it expires again later, it speaks again.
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

```
        ┌──────────────────────── drover-gui process (observer) ──────────────────────────┐
 READ   │  watcher.rs (RO conn, query_only) ─25ms data_version─▶ Snapshot ─▶ ArenaDto ┐    │
 (in-   │       └─▶ FeedItemDto tail ──────────────── emit "snapshot"/"events" ───────┼─▶  │ webview
 proc)  │                            │                       (unchanged pipeline)     │    │ (4 views)
        │                            ▼                                                │    │
 VOX    │   announcer.rs  ── eligibility (F02): alert onset set (F03) + kind allow-list│    │
 (new)  │        │            cooldown + coalescing (F04) + per-minute ceiling (N09)   │    │
        │        ├─▶ compose utterance from DTO fields ONLY (F05/D7, §7)              │    │
        │        ├─▶ emit "announce" {state, utterance, verb, suppressed_reason} ──────┼─▶  │ VoxStrip
        │        │                                              (display + log only)   │    │ VoiceLog
        │        └─▶ spawn_blocking: `agent-voice say <text>`  (argv array, N07)       │    │
        │                 resolve_bin("agent-voice", …)  (N06: prefs → PATH → ~/.local/bin)│
        │                 exit ok ─▶ READY   |   err/absent ─▶ OFFLINE + reason (N05)  │    │
        │                                                                              │    │
 PREFS  │  invoke("set_announcer_muted", bool) ─▶ prefs.json (GUI-local, D9)           │    │
        └──────────────────────────────────────────────────────────────────────────────────┘
                    │ audio plays via the OS; ElevenLabs synthesis happens inside agent-voice
                    ▼                (no keys, voice ids or audio assets in this repo — N04)
             ~/.local/share/agent-voice · ~/.config/agent-voice/.env   (external, untouched)
```

- **New backend (`gui/src-tauri`):** `announcer.rs` — the eligibility state machine (onset set, cooldown
  clock, rolling-minute counter), utterance composition, and the `agent-voice` runner. `main.rs` gains a
  `set_announcer_muted` command and generalizes `resolve_bin` to take a binary name; `appstate.rs` gains
  `AppPrefs::announcer_muted` and `agent_voice_path`; `personas.rs` gains the announcer image key.
  `watcher.rs` gains one call into the announcer per tick. `dto.rs` gains `AnnounceDto`.
- **drover crate:** `src/personas.rs` — remove `Persona::voice` (F10) and resolve the `security` entry (§8).
- **Frontend (`gui/ui`):** `components/VoxStrip.tsx` + `components/VoiceLog.tsx`; additive `api.ts`
  listener + wrapper; additive store slice (`announcer` state, log ring buffer, muted). `TopNav.tsx` mounts
  the strip. No component composes utterance text (N03).

## 7. Data mapping — honest derivations

| Spoken / displayed token | Source |
|---|---|
| Callsign (`"Coder"`) | `AgentCardDto.name` — the same name the roster renders |
| Verb (`"Lease expired"`) | `verb_of(kind)` in `dto.rs` — the **same map** the chronicle renders, lower-cased to sentence case for speech |
| Task clause (`"Refactor the parser"`) | `AgentTaskDto.title` of the actor's active task, truncated to `VOX_TITLE_WORDS` on a word boundary; omitted when there is no task. The **id is never spoken** (base36 random, unintelligible aloud) though the Voice Log may display it |
| Alert utterance | `AlertDto.severity` selects the log's severity stripe only — it is **not** spoken as a word |
| Objective-complete utterance | `ObjectiveDto.done == total && total > 0` edge; agent = the orchestrator from the roster |
| Onset key | `AlertDto.agent + ":" + AlertDto.kind` — synthetic, because `AlertDto` has no id (F03) |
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
| Watcher goes stale / workspace closed | Onset set and queue reset (F03); no utterance survives a workspace change |
| Event storm | Cooldown + coalescing + the per-minute ceiling (N09) bound both audio and spend; everything is still logged |
| `prefs.json` unwritable | Mute applies for the session and fails silently to persist — never blocks the toggle |
| Missing announcer asset | Styled empty chip; strip otherwise fully functional (F09) |
| Pre-existing `personas.yml` carrying `voice:` | Key ignored on deserialize, not an error (F10) |

## 10. Command / IPC surface (new — additive, backward-compatible)

**New Tauri commands:**
- `set_announcer_muted(muted: bool)` — persists to `prefs.json`; returns the applied value.
- `announcer_status() -> AnnouncerStatus { available: bool, reason: Option<String>, muted: bool }` —
  resolves the binary and reads `agent-voice status`; called on mount and after a failure.

**New IPC event:** `announce` carrying `AnnounceDto { state, utterance, verb, agent, severity,
suppressed_reason: Option<String>, ts }`.

**Extended:** `persona_image(class)` accepts the announcer key (D6).

**No new drover CLI verbs.** P3d adds nothing to the drover binary's surface; the only crate change is the
removal of `Persona::voice` (F10) and the persona-key invariant test (§8).

**External command used (not owned):** `agent-voice say <text>` — allow-list of exactly one verb.

## 11. Testing strategy & traceability

Frontend TDD runner = Vitest; Rust for the announcer state machine, composition and resolver; final joined
gate = `./gate.sh` (cargo test + clippy `-D warnings` + fmt + Vitest + `vite build`) + a live in-browser smoke.

| Test | Kind | Covers |
|---|---|---|
| T-01 alert onset: a new `agent+kind` is eligible; the same key on the next snapshot is **not**; the key is dropped when the alert clears and re-fires on recurrence | unit (rust) | VOX-F02, F03, D2 |
| T-02 feed allow-list: `task_fail`/`lease_expired`/`loop_break` eligible; `task_claim`/`send`/`nudge`/`agent_join`/`task_review`/heartbeat rejected | unit (rust) | VOX-F02, D2 |
| T-03 objective-complete fires once on the `done==total` edge (and not when `total==0`, nor repeatedly) | unit (rust) | VOX-F02 |
| T-04 cooldown + coalescing: N events inside the window produce **one** utterance with a `(+N-1)` tail and **N** log rows, none dropped | unit (rust) | VOX-F04, F08 |
| T-05 per-minute ceiling suppresses beyond `VOX_MAX_PER_MIN` and logs the reason | unit (rust) | VOX-N09 |
| T-06 utterance composition matches D7 exactly for each allow-listed kind; task clause omitted when absent; long titles truncate on a word boundary at `VOX_TITLE_WORDS`; **the task id is never spoken**; **verb comes from `verb_of`, not a second map** | unit (rust) | VOX-F05, N03, D7 |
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
- `src/announcer.rs` — **new.** `Announcer` state (onset `HashSet`, cooldown `Instant`, rolling-minute
  counter, muted flag, availability), `eligible(snapshot, feed_batch) -> Vec<Utterance>`, `compose(...)`,
  `speak(...)` (blocking-pool spawn), and the suppression-reason enum.
- `src/main.rs` — generalize `resolve_bin(name, configured, path_var)` (plus a `$HOME/.local/bin` tier),
  add `set_announcer_muted` + `announcer_status`, register in `invoke_handler`.
- `src/appstate.rs` — `AppPrefs { announcer_muted: bool, agent_voice_path: Option<String> }` (both
  `#[serde(default)]`).
- `src/watcher.rs` — one call into the announcer per tick, after the DTO is built; emits `announce`.
- `src/dto.rs` — `AnnounceDto`; `verb_of` gains a sentence-case accessor for speech (one map, not two).
- `src/personas.rs` — announcer image key for `persona_image`.

**gui/ui (additive):**
- `src/components/VoxStrip.tsx`, `src/components/VoiceLog.tsx`.
- `src/store.ts` — announcer slice (state, last utterance, log ring buffer, muted). No derivation.
- `src/api.ts` — `listen<AnnounceDto>("announce")`, `setAnnouncerMuted`, `announcerStatus`.
- `src/types.ts` — `AnnounceDto`, `AnnouncerStatus` mirrors.
- `src/components/TopNav.tsx` — mount `<VoxStrip />`; `src/theme.css` — the `.vox` block ported from
  `gui/design/vox-strip.html`.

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
