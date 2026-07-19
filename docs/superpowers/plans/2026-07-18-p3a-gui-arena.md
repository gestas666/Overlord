# P3a — Tauri GUI Shell + Read-Only Live ARENA (hero-select + armory) — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **Supersedes** `2026-07-18-p3a-gui-shell.md`. Its Tasks 1–8 (BACKEND foundation) are reused here — adapted, not blindly copied; where a task is identical it says so and cites the source. Its Tasks 9–11 (dashboard components) are **replaced** by the ARENA + ARMORY React port.

**Goal:** A Tauri v2 desktop app (`drover/gui/`) that opens one drover workspace read-only and renders a live, cinematic **hero-select ARENA + character-sheet ARMORY** over the herd — a faithful React port of the approved mockup `gui/design/arena-blend.html`. Every gamified value (level, XP, rarity tier, DEPLOYED/HOLDING/DOWN state, match progress, OPS TEMPO) is derived lib-side from real DB rows by a locked formula; nothing is hand-authored. Sessions restore purely from `.drover/herd.db`, herd running or not.

**Architecture:** The DB is the bus. The GUI backend is a *second reader* of `herd.db`: a watcher thread polls `PRAGMA data_version` every 25ms (1s failsafe), reloads the lifted `Snapshot` read-model, builds one fully-derived **ArenaDto** (roster + per-class loadouts + objective + tempo + board + engines), and pushes it as a Tauri event; the React webview is a dumb renderer with two views (`ARENA`, `ARMORY`) and a zustand store. Small drover-lib lifts (Snapshot → `src/snapshot.rs`; `Store::open_read_only`; presence/palette-hex/**rarity-tier**/**level-xp** helpers; `LoadoutDto::from`) make the engine consumable by the sidecar `drover-gui` crate with `default-features = false`. Roster is keyed by **agent** (live `AgentRecord`); loadouts by **class** (`loadout::load`) — many agents share one class build (spec D13).

**Tech Stack:** Rust (tauri 2, tauri-plugin-dialog 2, tauri-plugin-window-state 2, base64; path-dep on the drover lib) · React 18 + Vite 6 + TypeScript strict + zustand 5 · Vitest 3 + React Testing Library · rusqlite (already in drover). Node ≥ 20.

## Global Constraints (copied from the spec)

- **GUI-N01 Read-only.** The GUI must never write to `herd.db`: it opens with `SQLITE_OPEN_READONLY` (falling back to a normal connection that still never writes only if read-only open fails on WAL/shm grounds) and calls no write API. Both paths set `PRAGMA query_only=ON`.
- **GUI-N02 Cursor isolation.** The GUI must not read or advance `telemetry.last_shipped_id`.
- **GUI-N03 State separation.** GUI-local state (recents, last workspace, window geometry, selected hero) must live in Tauri app-data, never in `herd.db`.
- **GUI-N04 Herd unaffected.** GUI reads must not block or starve the herd: WAL reader, `busy_timeout` set, no long-lived read transactions.
- **GUI-N05 Herd-down operation.** Every P3a view must function with the herd fully down.
- **GUI-N06 Lib purity.** The drover-lib changes (Snapshot lift, `open_read_only`, presence/palette/rarity + level/xp helpers, `LoadoutDto`) must add zero new default-feature dependencies; the lean build (`cargo build --no-default-features --features cli,tui`) is unchanged.
- **GUI-N07 Bounded memory.** Backfill cap (200), tail batch cap (200), and the frontend ring buffer (500) must bound memory regardless of `events` table size (it grows unbounded by design).
- **GUI-N08 Local-only.** The webview must make no network requests: strict CSP (`default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'`), all assets bundled or delivered over IPC.
- **Data-honesty (spec D12) is a hard rule.** Every gamified value derives from real data by a locked formula (§ "Honest derivations" below): `state` from the 15s/120s thresholds; `level`/`xp_pct` from missions via a quadratic XP curve; rarity `model_tier` from `model` (opus=APEX / sonnet=ELITE / haiku=SCOUT / else STANDARD); velocity/contribution/tenure/reaction from real counts. **No invented totals, no arbitrary bar fills.** The `level`/`xp` literals in `arena-blend.html` are illustrative mock values; the DTO recomputes them. Class missions = Σ agent missions over agents whose role == class; armory stat pips scale to **live roster maxima**, never the mockup's hardcoded `12`/`6`.
- Conventions (spec D11): branch `p3a-gui-arena`, Conventional Commits (`feat(gui):`, `feat(lib):`, `chore(gui):`, `docs:`), target version **0.5.0**. The GUI registers no agent, holds no session token, and the ARMORY "re-arm" CTA is a ghosted, non-wired affordance (spec D10 — first write pathway is P3c).
- Every commit ends with the line: `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`
- Rust work runs in `drover/` or `drover/gui/src-tauri/`; frontend work in `drover/gui/ui/`. All paths below are relative to the drover repo root (`drover/`).

### Honest derivations (locked, spec §7 — implemented once in the drover lib)

- **`missions(a)`** = `done_by_agent[a.id]` (0 if absent). **Class missions** (ARMORY) = Σ `missions(a)` over agents whose canonical `role` == class.
- **`state`** from `silent = now − last_seen` (ms), TUI thresholds (`FRESH_MS=15_000`, `STALE_MS=120_000`): `< 15s` → **DEPLOYED** (fresh); `< 120s` → **HOLDING** (stale); else **DOWN** (dead). `last_seen == None` → uses `joined_at`.
- **`level` / `xp_pct`** from missions via the quadratic curve, **integer arithmetic** (truncating division — matches the spec's worked examples):
  - `total_xp = 100 * missions`; `xp_at(L) = 100 * (L − 1)²`; `level = 1 + floor(sqrt(missions))`.
  - `xp_pct = (100 * (total_xp − xp_at(level))) / (xp_at(level+1) − xp_at(level))` in `i64` (truncated), bounded 0–100.
  - Pinned worked values: `0 → (L1, 0%)`, `1 → (L2, 0%)`, `3 → (L2, 66%)`, `4 → (L3, 0%)`, `6 → (L3, 40%)`.
- **`model_tier`** from `Loadout.model`: `opus` → **APEX** (`pips 3`, "Legendary"); `sonnet` → **ELITE** (`pips 2`, "Epic"); `haiku` → **SCOUT** (`pips 1`, "Rare"); `None`/other → **STANDARD** (`pips 0`, "Standard"). Cross-checked against `MODEL_PRESETS`.
- **Combat stats** (all sourced): `velocity = missions / tenure_days` (`tenure_days = max(ε, (now − joined_at)/86_400_000)`); `contribution = missions / max(1, Σ all missions)` as %; `tenure = now − joined_at`; `reaction` = herd `avg_delivery_ms` (herd-wide, honestly labelled — the snapshot exposes no per-agent value); `unread = snapshot.unread[a.id]`. Armory stat pips scale to `roster_max_level` / `roster_max_missions`.
- **Match progress / OPS TEMPO** are reads, not derivations: `progress = counts.done / counts.total`; `tempo = throughput(2000, 60)` bucket series + `tempo_peak = max`; mission clock = `now − goal_set_at`. **Cancelled tasks are counted in `total`** — the bar reads done-of-all-tasks (6/16, exactly as the approved mockup shows), intentionally *not* done-of-active; a future tweak could switch to `done / (total − cancelled)`.
- **Squad grouping** (roster rail, GUI-F07 role→squad map): **COMMAND** = {orchestrator}; **OPERATIVES** = {worker, coder}; **RECON** = {researcher, reviewer}. (This is the spec's authoritative map; where `arena-blend.html` hand-placed `reviewer-1` under OPERATIVES, the DTO computes squad from role per the spec — the port reads the DTO's `group`.)

## File Structure

```
src/snapshot.rs                    # MOD/NEW  lifted Snapshot + presence/palette-hex/severity + rarity tier + level/xp (Task 1)
src/tui/data.rs                    # MOD  becomes a re-export shim (Task 1)
src/tui/theme.rs                   # MOD  worker-shade FNV delegates to snapshot::worker_shade_index (Task 1)
src/telemetry/otlp.rs              # MOD  severity() delegates to snapshot::event_severity (Task 1)
src/loadout.rs                     # MOD  + LoadoutDto + LoadoutDto::from(&Loadout, missions, level, xp) (Task 1)
src/lib.rs                         # MOD  + pub mod snapshot; + find_workspace_from (Tasks 1–2)
src/store.rs                       # MOD  + Store::open_read_only (Task 2)
gui/src-tauri/Cargo.toml           # NEW  crate drover-gui (Task 3)
gui/src-tauri/build.rs             # NEW  tauri-build (Task 3)
gui/src-tauri/tauri.conf.json      # NEW  CSP, window, dev/build hooks (Task 3)
gui/src-tauri/capabilities/default.json  # NEW (Task 3)
gui/src-tauri/src/main.rs          # NEW  builder + commands (Tasks 3, 7)
gui/src-tauri/src/dto.rs           # NEW  ArenaDto/AgentCardDto/LoadoutDto/ObjectiveDto/FeedItemDto/… + fixture generator test (Task 4)
gui/src-tauri/src/personas.rs      # NEW  image resolution + bundled defaults (Task 5)
gui/src-tauri/src/watcher.rs       # NEW  EventSink + poll loop emitting ArenaDto (Task 6)
gui/src-tauri/src/appstate.rs      # NEW  recents/last-workspace/selected-hero prefs (Task 7)
gui/design/arena-blend.html        # (exists) APPROVED visual source of truth — the React port mirrors it
gui/ui/package.json, vite.config.ts, tsconfig.json, index.html  # NEW (Task 3)
gui/ui/src/main.tsx, App.tsx, theme.css                          # NEW (Tasks 3, 9)
gui/ui/src/types.ts, store.ts, api.ts, lib/motion.ts             # NEW (Task 8)
gui/ui/src/fixtures/arena.json    # GENERATED by Task 4's Rust test, committed
gui/ui/src/views/{Arena,Armory}.tsx                              # NEW (Tasks 10, 11)
gui/ui/src/components/*.tsx        # NEW (Tasks 9–11)
gui/ui/src/test/setup.ts           # NEW (Task 3)
gate.sh                            # NEW  joined green gate (Task 12)
.gitignore                         # MOD  gui artifacts (Task 3)
README.md, CHANGELOG.md, Cargo.toml (version)   # MOD (Task 12)
```

Branch first: from the drover repo root on `master`, `git checkout -b p3a-gui-arena` (spec + plan already live on master).

---

### Task 1: Lift Snapshot into the lib (+ presence, palette-hex, severity, rarity tier, level/xp) and add `LoadoutDto`

**Files:**
- Create/replace: `src/snapshot.rs`
- Modify: `src/tui/data.rs` (becomes shim), `src/lib.rs` (module decl), `src/tui/theme.rs` (FNV delegation), `src/telemetry/otlp.rs:13-19` (severity delegation), `src/loadout.rs` (add `LoadoutDto`)
- Test: inline `#[cfg(test)]` in `src/snapshot.rs` and `src/loadout.rs`

**Interfaces:**
- Consumes: `store::{Store, AgentRecord, ...}`, `personas`, `roles::canonical_role`, `loadout::Loadout`, `teams::Runtime`, `util::now_ms` (all existing, unconditional).
- Produces the read-model exactly as old-plan Task 1 (`snapshot::Snapshot` with new `pub goal_mode: String`, `Snapshot::load`, `FRESH_MS`, `STALE_MS`, `presence()`, `agent_hex()`, `status_hex()`, `worker_shade_index()`, `event_severity()`; `Snapshot` derives `Serialize`) **plus the honesty helpers**:
  - `pub const XP_PER_MISSION: i64 = 100;`
  - `pub fn level_of(missions: i64) -> i64` and `pub fn xp_pct(missions: i64) -> i64` (the quadratic curve, integer math).
  - `pub fn model_tier(model: Option<&str>) -> (&'static str /*APEX|ELITE|SCOUT|STANDARD*/, u8 /*pips 0–3*/, &'static str /*sub*/)`.
- And in `src/loadout.rs`: `pub struct LoadoutDto { class, emblem, runtime: Option<String>, model: Option<String>, model_tier: String, tier_pips: u8, tier_sub: String, doctrine: Option<String>, perks: Vec<String>, gear: Vec<String>, subagents: Vec<String>, missions: i64, level: i64, xp_pct: i64 }` and `impl LoadoutDto { pub fn from(lo: &Loadout, missions: i64) -> Self }` (derives level/xp/tier from `missions` + `lo.model` via the snapshot helpers; `runtime` = `lo.runtime.as_ref().map(|r| r.command.clone())`). Derives `Serialize, Clone, Debug`.

- [ ] **Step 1: Write the failing tests**

Append the snapshot tests from **old-plan Task 1 Step 1 verbatim** (`presence_thresholds_match_the_tui`, `hex_palette_matches_theme_rgb`, `severity_is_the_p2_map`, `snapshot_serializes_with_goal_mode`), then add the honesty tests (spec T-04, T-05):

```rust
    #[test]
    fn level_and_xp_follow_the_quadratic_curve() {
        // Pinned worked examples from the spec (integer / truncating math).
        for (m, lvl, xp) in [(0, 1, 0), (1, 2, 0), (3, 2, 66), (4, 3, 0), (6, 3, 40)] {
            assert_eq!(level_of(m), lvl, "level({m})");
            assert_eq!(xp_pct(m), xp, "xp_pct({m})");
        }
        // Monotonic, bounded, and nothing hardcoded to the mock's illustrative L12.
        assert!((0..=100).contains(&xp_pct(999)));
        assert_eq!(level_of(6), 3); // NOT 12 — the mockup value is illustrative only
    }

    #[test]
    fn model_tier_maps_rarity() {
        assert_eq!(model_tier(Some("opus")), ("APEX", 3, "Legendary"));
        assert_eq!(model_tier(Some("sonnet")), ("ELITE", 2, "Epic"));
        assert_eq!(model_tier(Some("haiku")), ("SCOUT", 1, "Rare"));
        assert_eq!(model_tier(None), ("STANDARD", 0, "Standard"));
        assert_eq!(model_tier(Some("gpt-9")), ("STANDARD", 0, "Standard"));
    }
```

Append to `src/loadout.rs` a test module (spec T-06 — the DTO reads the real model, invents nothing):

```rust
#[cfg(test)]
mod dto_tests {
    use super::*;

    #[test]
    fn loadout_dto_reads_the_real_model_and_derives_honestly() {
        let mut lo = Loadout::new("coder");           // real builtin class
        lo.model = Some("opus".into());
        lo.gear = vec!["context7".into(), "socraticode".into()];
        lo.perks = vec!["Strict red→green→commit".into()];
        let dto = LoadoutDto::from(&lo, 4);           // 4 class missions
        assert_eq!(dto.class, "coder");
        assert_eq!(dto.emblem, "λ");                  // Loadout::emblem default
        assert_eq!(dto.model.as_deref(), Some("opus"));
        assert_eq!(dto.model_tier, "APEX");
        assert_eq!(dto.tier_pips, 3);
        assert_eq!(dto.gear, vec!["context7".to_string(), "socraticode".to_string()]);
        assert_eq!(dto.missions, 4);
        assert_eq!(dto.level, 3);                     // 4 missions → L3 @ 0% (curve, not fabricated)
        assert_eq!(dto.xp_pct, 0);
        // A bare default class is honest, not blank-crashed: STANDARD tier, empty build.
        let bare = LoadoutDto::from(&Loadout::new("worker"), 0);
        assert_eq!(bare.model_tier, "STANDARD");
        assert_eq!(bare.level, 1);
        assert!(bare.gear.is_empty());
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run (in `drover/`): `cargo test snapshot:: 2>&1 | tail -20` and `cargo test dto_tests 2>&1 | tail -10`
Expected: FAIL to compile — `level_of`/`xp_pct`/`model_tier`/`LoadoutDto` not found; `src/snapshot.rs` not yet declared.

- [ ] **Step 3: Write the implementation**

`src/snapshot.rs` — the moved content of today's `src/tui/data.rs` **exactly as old-plan Task 1 Step 3** (module doc, `use`s, `FRESH_MS`/`STALE_MS`, `Snapshot` struct with `goal_mode`, `Snapshot::load`, `role_of`, `persona_of`, `presence`, `worker_shade_index`, `WORKER_SHADE_HEX`, `agent_hex`, `status_hex`, `event_severity`), then append the honesty helpers:

```rust
/// XP granted per completed mission (a real integer count, spec §7).
pub const XP_PER_MISSION: i64 = 100;

/// Cumulative XP required to *reach* level `L` (quadratic curve).
fn xp_at(level: i64) -> i64 {
    let l = (level - 1).max(0);
    XP_PER_MISSION * l * l
}

/// Level from missions: `1 + floor(sqrt(missions))` (spec §7, honest — no
/// hand-authored levels; the mockup's L12 is illustrative only).
pub fn level_of(missions: i64) -> i64 {
    let m = missions.max(0) as f64;
    1 + m.sqrt().floor() as i64
}

/// Percent progress into the current level (integer / truncating math so the
/// spec's worked examples hold: 3 missions → 66, not 67).
pub fn xp_pct(missions: i64) -> i64 {
    let m = missions.max(0);
    let level = level_of(m);
    let total = XP_PER_MISSION * m;
    let floor = xp_at(level);
    let span = xp_at(level + 1) - floor;
    if span <= 0 {
        return 0;
    }
    (100 * (total - floor) / span).clamp(0, 100)
}

/// Rarity tier from the loadout model (spec §7 / D12): (tier, pips, sub).
pub fn model_tier(model: Option<&str>) -> (&'static str, u8, &'static str) {
    match model {
        Some("opus") => ("APEX", 3, "Legendary"),
        Some("sonnet") => ("ELITE", 2, "Epic"),
        Some("haiku") => ("SCOUT", 1, "Rare"),
        _ => ("STANDARD", 0, "Standard"),
    }
}
```

`src/tui/data.rs`, `src/lib.rs` (`pub mod snapshot;`), `src/tui/theme.rs` (FNV delegation), `src/telemetry/otlp.rs` (severity delegation) — **all exactly as old-plan Task 1 Step 3** (unchanged by the arena redesign).

`src/loadout.rs` — add the DTO near the top (after `struct Loadout`), gated behind no feature (pure data):

```rust
/// Pure-data projection of a class loadout for the GUI (spec GUI-F04). Reads
/// the real `Loadout` and layers the honest gamification (level/xp/tier)
/// computed by the snapshot helpers — invents no field the model lacks.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LoadoutDto {
    pub class: String,
    pub emblem: String,
    pub runtime: Option<String>,
    pub model: Option<String>,
    pub model_tier: String,
    pub tier_pips: u8,
    pub tier_sub: String,
    pub doctrine: Option<String>,
    pub perks: Vec<String>,
    pub gear: Vec<String>,
    pub subagents: Vec<String>,
    pub missions: i64,
    pub level: i64,
    pub xp_pct: i64,
}

impl LoadoutDto {
    pub fn from(lo: &Loadout, missions: i64) -> Self {
        let (tier, pips, sub) = crate::snapshot::model_tier(lo.model.as_deref());
        Self {
            class: lo.class.clone(),
            emblem: lo.emblem().to_string(),
            runtime: lo.runtime.as_ref().map(|r| r.command.clone()),
            model: lo.model.clone(),
            model_tier: tier.to_string(),
            tier_pips: pips,
            tier_sub: sub.to_string(),
            doctrine: lo.doctrine.clone(),
            perks: lo.perks.clone(),
            gear: lo.gear.clone(),
            subagents: lo.subagents.clone(),
            missions,
            level: crate::snapshot::level_of(missions),
            xp_pct: crate::snapshot::xp_pct(missions),
        }
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run (in `drover/`): `cargo test 2>&1 | tail -6` → PASS (full suite + new honesty tests); no ratatui import in `src/snapshot.rs`.
Run: `cargo build --no-default-features --features cli,tui 2>&1 | tail -3` → builds clean (GUI-N06).
Run: `cargo check --no-default-features 2>&1 | tail -3` → engine lib stands alone.
Run: `cargo clippy --all-targets --features telemetry -- -D warnings 2>&1 | tail -3` → clean.

- [ ] **Step 5: Commit**

```bash
git add src/snapshot.rs src/tui/data.rs src/tui/theme.rs src/telemetry/otlp.rs src/lib.rs src/loadout.rs
git commit -m "feat(lib): lift Snapshot + presence/palette/severity + honest level-xp/rarity + LoadoutDto

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 2: `Store::open_read_only` + `find_workspace_from`

**As old-plan Task 2, verbatim** (`docs/superpowers/plans/2026-07-18-p3a-gui-shell.md` Task 2) — files, tests, `open_read_only` (RO flag + `query_only=ON` + `busy_timeout` + never-create), `find_workspace_from`/`find_workspace`. Nothing about the arena changes the read-only Store or workspace discovery.

- [ ] **Step 1:** Write the failing tests — old-plan Task 2 Step 1 verbatim (`read_only_reads_a_wal_db_but_cannot_write`, `read_only_refuses_to_create_a_missing_db`, `read_only_never_touches_the_telemetry_checkpoint`, `find_workspace_from_walks_up`).
- [ ] **Step 2:** `cargo test store_p3a 2>&1 | tail -5` and `cargo test find_workspace_from 2>&1 | tail -5` → FAIL to compile.
- [ ] **Step 3:** Implement `Store::open_read_only` and the `find_workspace`/`find_workspace_from` pair — old-plan Task 2 Step 3 verbatim.
- [ ] **Step 4:** `cargo test 2>&1 | tail -5` → PASS; `cargo clippy --all-targets --features telemetry -- -D warnings 2>&1 | tail -3` → clean.
- [ ] **Step 5: Commit**

```bash
git add src/store.rs src/lib.rs
git commit -m "feat(lib): read-only Store constructor + find_workspace_from for observers

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 3: Scaffold the `drover-gui` crate + Vite/React app with the ARENA theme tokens

**Files:**
- Create: `gui/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json,src/main.rs}`, `gui/ui/{package.json,vite.config.ts,tsconfig.json,index.html,src/main.tsx,src/App.tsx,src/theme.css,src/test/setup.ts,src/App.test.tsx}`
- Modify: `.gitignore`

**Interfaces:**
- Produces: a `drover-gui` crate that compiles against `drover { default-features = false }`; `npm test` (Vitest) + `npm run build` (Vite) pass; and **the full ARENA design token + component CSS system**, ported verbatim from `gui/design/arena-blend.html` `<style>` (lines 18–582) into `gui/ui/src/theme.css` — the `:root` tokens (`--bg0/1/2`, `--panel`, `--glass`, `--line/2`, `--ink/2`, `--dim/faint/ghost`, `--ok/warn/danger`, `--amber/magenta/cyan/blue`, `--accent(-soft)`, `--apex/elite/scout`, `--ease(-in)`, `--mx/my`, `--disp(-cond)`, `--mono`), the `.chamfer`/`.bracket`/`.overline`/`.mono` utilities, `.field`/`.embers`, `.app` grid, and every component class the ports below reference (`.head .tabs .tab .hud .live .clock`, `.sub .obj .progress .counts .cchip .tempo .spark`, `.rail .rgroup .rcard .rport .remb .rmeta .rstate .rpip`, `.stage .splash .scan .vig .rim .sweep .lockring .sigil .stage-hud .lower .l3-* .statepill .seenline .branchline`, `.rightcol .intel .panelhead .build-row .slot .pips .doct .chips .chip .cta .btn`, `.lower-panel .subtabs .subtab .scroller .logrow .lanes .lane .obj-node`, `.arm-splash .fig .arm-sig .arm-id .sheet .xpblock .lvlplate .xpmeta .xpbar .sec .equip-grid .eslot .ultcard .runes .rune .inv-grid .inv-cell .inv-empty .stats .stat .track .engines .eng`, `.foot`).

- [ ] **Step 1: Write the failing frontend test**

`gui/ui/src/App.test.tsx`:

```tsx
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "./App";

describe("App shell", () => {
  it("renders the DROVER brand", () => {
    render(<App />);
    expect(screen.getByText(/drover/i)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2: Scaffold the frontend, run the test to verify it builds**

`gui/ui/package.json`, `vite.config.ts`, `tsconfig.json`, `src/test/setup.ts`, `index.html`, `src/main.tsx` — **exactly as old-plan Task 3 Step 2** (React 18 + Vite 6 + TS strict + zustand 5 + Vitest 3 + RTL; `<title>drover</title>`).

`gui/ui/src/App.tsx` (placeholder shell; Task 9 replaces it):

```tsx
export default function App() {
  return (
    <div className="app">
      <header className="head">
        <div className="brand"><div className="sig">♛</div><div><b>DROVER</b><div className="sub">THE ARENA</div></div></div>
      </header>
    </div>
  );
}
```

`gui/ui/src/theme.css` — **port the entire `<style>` block of `gui/design/arena-blend.html` (lines 7–581) verbatim**, changing only the `.field`/`.app`/`html,body` height rules from `100vh` to `100%` so it fills the Tauri window (the mockup targets a full page). This is a mechanical copy — the mockup is the approved source of truth and ships in-repo at the same version; do not re-author or "tidy" the CSS. Keep `.mono`, `.overline`, `.chamfer`, `.bracket`, tier vars, and the `@media (prefers-reduced-motion:reduce)` block intact.

Run (in `gui/ui/`): `npm install && npm test 2>&1 | tail -8` → PASSES (the shell renders the brand; the true red→green here is the build pipeline).

- [ ] **Step 3: Scaffold the Tauri crate**

`gui/src-tauri/Cargo.toml`, `build.rs`, `tauri.conf.json`, `capabilities/default.json`, `src/main.rs` (skeleton), and the `.gitignore` additions — **exactly as old-plan Task 3 Step 3**, with two edits: `Cargo.toml` `description = "drover ARENA GUI — read-only hero-select over a live herd (P3a)"`; `tauri.conf.json` window `title: "drover — the arena"`. CSP unchanged (`default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'`).

- [ ] **Step 4: Verify both halves build green**

Run (in `gui/src-tauri/`): `cargo check 2>&1 | tail -3` → clean (featureless drover lib compiles, D4/GUI-N06).
Run (in `gui/ui/`): `npm test 2>&1 | tail -5` → 1 passing. `npm run build 2>&1 | tail -3` → vite build OK.
Run (in `drover/`): `cargo test 2>&1 | tail -3` → drover suite untouched and green.

- [ ] **Step 5: Commit**

```bash
git add gui .gitignore
git commit -m "chore(gui): scaffold drover-gui Tauri crate + Vite/React app with ARENA theme tokens

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 4: ArenaDto (roster + per-class loadouts + objective + tempo + board + engines) + honest gamification + golden fixture

**Files:**
- Create: `gui/src-tauri/src/dto.rs`; generated: `gui/ui/src/fixtures/arena.json`
- Modify: `gui/src-tauri/src/main.rs` (add `mod dto;`)
- Test: inline in `dto.rs` (includes the fixture generator + the data-honesty pin)

**Interfaces:**
- Consumes: `drover::snapshot::{Snapshot, presence, agent_hex, status_hex, event_severity, level_of, xp_pct, model_tier, STALE_MS}`, `drover::loadout::{self, LoadoutDto, Loadout, BUILTIN_CLASSES, KNOWN_RUNTIMES, installed_runtimes}`, `drover::roles::canonical_role`, `drover::personas::resolve_name`, `drover::store::{EventRecord, TaskRecord, TaskCounts}`, `drover::util::fmt_ago`.
- Produces (Tasks 6–11 rely on these exact shapes; all `Debug, Clone, Serialize`):

```rust
pub struct AgentCardDto {
    id, name, class, emblem, color, group,          // group = COMMAND|OPERATIVES|RECON
    state,                                           // DEPLOYED|HOLDING|DOWN (from presence)
    seen_ts, seen_ago, unread, missions, mission_unit, // "integrations" for orchestrator else "missions"
    level, xp_pct, branch,
    velocity_per_day: f64, contribution_pct: i64, tenure_ms: i64,
}
pub struct FeedItemDto  { id, ts, ago, kind, verb, color_class, agent, agent_color, agent_emblem, detail }
pub struct TaskLaneDto  { key, label, color, tasks: Vec<TaskNodeDto> }   // key: queued|claimed|review|done|cancelled
pub struct TaskNodeDto  { id, title, assignee }
pub struct ObjectiveDto { text, mode, live, clock_ms, done, total, counts: TaskCounts, tempo: Vec<u64>, tempo_peak: u64, reaction_ms: Option<f64> }
pub struct EngineRosterDto { known: Vec<String>, installed: Vec<String> }
pub struct ArenaDto {
    workspace, now, idle, activity_ago,
    objective: ObjectiveDto,
    roster: Vec<AgentCardDto>,       // keyed by AGENT
    loadouts: Vec<LoadoutDto>,       // keyed by CLASS (D13)
    board: Vec<TaskLaneDto>,
    engines: EngineRosterDto,
    roster_max_level: i64, roster_max_missions: i64,   // armory pips scale to these (honest, not 12/6)
}
pub fn build_arena_dto(snap: &Snapshot, workspace: &Path) -> ArenaDto
pub fn feed_item(ev: &EventRecord) -> FeedItemDto
pub const BACKFILL_CAP: i64 = 200;
```

Derivations live in the lib helpers (Task 1); `dto.rs` only *assembles*. `squad_of(role)`, the `kind→(verb,color_class)` verb map (GUI-F03), and the `mission_unit` special-case (orchestrator → "integrations") are the only GUI-presentation maps here. **Class missions** = Σ `snap.done_by_agent[a]` over agents whose `canonical_role` == class. `loadouts` = one `LoadoutDto::from(&loadout::load(workspace, class), class_missions)` for each of `BUILTIN_CLASSES` (∪ any live agent role not in the builtins). `roster_max_*` = max over the roster (≥1). No per-agent reaction is invented — `reaction_ms` is the herd-wide `avg_delivery_ms`, labelled as such by the view.

- [ ] **Step 1: Write the failing tests (includes the fixture generator + the honesty pin)**

Bottom of the new `gui/src-tauri/src/dto.rs` — reuse the deterministic `fixture_snapshot()` builder from old-plan Task 4 (fixed `now`, three agents) **extended to seven agents matching the mockup roster** (orchestrator, worker-1, coder-1, reviewer-1, coder-2, researcher-1, worker-2) with `done_by_agent` set so the honest curve is exercised (orchestrator 6, worker-1 5, coder-1 4, reviewer-1 3, coder-2 2, researcher-1 2, worker-2 1), the `throughput` set to the mockup's 60-bucket TEMPO series (peak 11), the five lane statuses represented in `tasks`, and `counts = { total:16, queued:3, claimed:3, review:2, done:6, cancelled:2 }`:

```rust
    // Seeds a throwaway workspace with real loadout YAML for the five builtin
    // classes (mirroring gui/design/BRIEF.md's LOADOUTS). `build_arena_dto` reads
    // these rich builds back, so nothing is hardcoded in the DTO layer. `runtime`
    // stays None (the DTO shows the class default); model/gear/perks/subagents/
    // doctrine drive the rarity/rune/gear/summon assertions.
    fn seed_workspace() -> tempfile::TempDir {
        use drover::loadout::Loadout;
        let dir = tempfile::tempdir().unwrap();
        let seeds = [
            Loadout {
                model: Some("opus".into()),
                doctrine: Some(
                    "Sole integrator — writing agents never share a tree; the Overlord alone merges.".into(),
                ),
                perks: vec![
                    "Runs the herd to completion — no gates".into(),
                    "Sole merge authority".into(),
                    "Spawns & nudges the herd".into(),
                ],
                gear: vec!["socraticode".into(), "lean-ctx".into()],
                subagents: vec!["code-architect".into()],
                ..Loadout::new("orchestrator")
            },
            Loadout {
                model: Some("sonnet".into()),
                doctrine: Some("Generalist executor — claim any task, deliver in an isolated worktree.".into()),
                perks: vec!["Worktree + branch isolation".into(), "No shared working tree".into()],
                gear: vec!["exa".into()],
                subagents: vec![],
                ..Loadout::new("worker")
            },
            Loadout {
                model: Some("opus".into()),
                doctrine: Some("Code-only specialist — TDD, no scope creep.".into()),
                perks: vec!["Strict red→green→commit".into(), "Code changes only".into()],
                gear: vec!["context7".into(), "socraticode".into()],
                subagents: vec![],
                ..Loadout::new("coder")
            },
            Loadout {
                model: Some("opus".into()),
                doctrine: Some("Two-lens adversarial review — refute before you approve.".into()),
                perks: vec!["Blocks on -D warnings".into(), "Independent verification".into()],
                gear: vec!["lean-ctx".into()],
                subagents: vec!["code-reviewer".into()],
                ..Loadout::new("reviewer")
            },
            Loadout {
                model: Some("sonnet".into()),
                doctrine: Some("Verify, don't fabricate — cross-validate every claim.".into()),
                perks: vec!["Cross-validates sources".into(), "Cites or it didn't happen".into()],
                gear: vec!["exa".into(), "parallel-search".into()],
                subagents: vec!["web-researcher".into()],
                ..Loadout::new("researcher")
            },
        ];
        for lo in &seeds {
            drover::loadout::save(dir.path(), lo).unwrap();
        }
        dir
    }

    #[test]
    fn roster_derives_state_squad_and_honest_levels() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let by: std::collections::HashMap<_, _> = dto.roster.iter().map(|a| (a.id.as_str(), a)).collect();
        // presence → state
        assert_eq!(by["orchestrator"].state, "DEPLOYED");
        assert_eq!(by["coder-2"].state, "HOLDING");
        assert_eq!(by["researcher-1"].state, "DOWN");
        // squad map (spec GUI-F07, computed from role — not the mockup's hand-placement)
        assert_eq!(by["orchestrator"].group, "COMMAND");
        assert_eq!(by["coder-1"].group, "OPERATIVES");
        assert_eq!(by["reviewer-1"].group, "RECON");
        // HONEST levels: 6 missions → L3 (NOT the mock's L12); 4 → L3; 1 → L2
        assert_eq!(by["orchestrator"].missions, 6);
        assert_eq!(by["orchestrator"].level, 3);
        assert_eq!(by["orchestrator"].xp_pct, 40);
        assert_eq!(by["orchestrator"].mission_unit, "integrations");
        assert_eq!(by["worker-2"].level, 2);
        // palette parity — this hex comes from Task 1's lifted `agent_hex` /
        // `worker_shade_index` (Task 1 precedes Task 4, so it is already available).
        assert_eq!(by["worker-1"].color, "#22D3EE");
    }

    #[test]
    fn loadouts_are_per_class_with_rarity_and_class_missions() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let lo: std::collections::HashMap<_, _> = dto.loadouts.iter().map(|l| (l.class.as_str(), l)).collect();
        // one loadout per builtin class, keyed by CLASS not agent (D13)
        for c in drover::loadout::BUILTIN_CLASSES { assert!(lo.contains_key(c), "missing {c}"); }
        // class missions = Σ over agents of that role: coder-1(4)+coder-2(2)=6 → L3
        assert_eq!(lo["coder"].missions, 6);
        assert_eq!(lo["coder"].level, 3);
        // rich build read back from the seeded YAML (mirrors BRIEF.md's LOADOUTS):
        assert_eq!(lo["orchestrator"].model_tier, "APEX");   // opus → APEX
        assert_eq!(lo["worker"].model_tier, "ELITE");        // sonnet → ELITE
        assert_eq!(lo["orchestrator"].gear, vec!["socraticode", "lean-ctx"]);
        assert_eq!(lo["reviewer"].subagents, vec!["code-reviewer"]);
        assert_eq!(dto.engines.known, drover::loadout::KNOWN_RUNTIMES);
    }

    #[test]
    fn objective_reads_progress_tempo_and_board_keeps_cancelled_separate() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        assert_eq!(dto.objective.done, 6);
        assert_eq!(dto.objective.total, 16);
        assert_eq!(dto.objective.tempo.len(), 60);
        assert_eq!(dto.objective.tempo_peak, 11);
        let lanes: std::collections::HashMap<_, _> = dto.board.iter().map(|l| (l.key.as_str(), l)).collect();
        assert!(lanes.contains_key("cancelled"));           // its own terminal lane
        assert!(!lanes["done"].tasks.iter().any(|t| t.title.contains("cancel")));
    }

    #[test]
    fn feed_items_map_kind_to_verb_and_color() {
        let snap = fixture_snapshot();
        let items: Vec<FeedItemDto> = snap.events.iter().map(feed_item).collect();
        let by_kind: std::collections::HashMap<_, _> = items.iter().map(|i| (i.kind.as_str(), i)).collect();
        assert_eq!(by_kind["task_done"].verb, "MISSION COMPLETE");
        assert_eq!(by_kind["task_done"].color_class, "v-green");
        assert_eq!(by_kind["task_fail"].verb, "FAILED");
        assert_eq!(by_kind["loop_break"].verb, "LOOP GUARD");
        assert_eq!(by_kind["task_claim"].verb, "CLAIMED");
    }

    /// Data-honesty pin (spec D12): nothing gamified is hardcoded — every level
    /// derives from the documented curve applied to the real missions count.
    #[test]
    fn every_level_derives_from_missions_not_a_literal() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        for a in &dto.roster {
            assert_eq!(a.level, drover::snapshot::level_of(a.missions), "{} level not derived", a.id);
            assert_eq!(a.xp_pct, drover::snapshot::xp_pct(a.missions), "{} xp not derived", a.id);
        }
        // roster maxima are real, not the mockup's 12/6
        assert_eq!(dto.roster_max_missions, 6);
        assert_eq!(dto.roster_max_level, drover::snapshot::level_of(6));
    }

    /// Asserts the committed golden fixture the Vitest suites render from is current
    /// — it does NOT rewrite the file. Deterministic: `fixture_snapshot()` pins `now`
    /// and `seed_workspace()` writes the loadouts the DTO reads, so there is no wall
    /// clock and no local-timezone string. Regenerate via the ignored test below.
    #[test]
    fn golden_fixture_is_current() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/fixtures/arena.json");
        let want = std::fs::read_to_string(&path)
            .expect("arena.json missing — regenerate with `cargo test regenerate_golden_fixture -- --ignored`");
        let got = serde_json::to_string_pretty(&serde_json::to_value(&dto).unwrap()).unwrap() + "\n";
        assert_eq!(
            want, got,
            "arena.json out of date — regenerate with `cargo test regenerate_golden_fixture -- --ignored`",
        );
    }

    /// Writes the committed golden fixture. `#[ignore]`d so a normal `cargo test` run
    /// never mutates the tree; run explicitly after an intentional DTO/fixture change:
    /// `cargo test regenerate_golden_fixture -- --ignored`.
    #[test]
    #[ignore = "writes the golden fixture; run explicitly to regenerate"]
    fn regenerate_golden_fixture() {
        let ws = seed_workspace();
        let dto = build_arena_dto(&fixture_snapshot(), ws.path());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/src/fixtures");
        std::fs::create_dir_all(&dir).unwrap();
        let next = serde_json::to_string_pretty(&serde_json::to_value(&dto).unwrap()).unwrap() + "\n";
        std::fs::write(dir.join("arena.json"), next).unwrap();
    }
```

**Fixture honesty:** every rich value in `arena.json` (opus/APEX, `socraticode`/`context7` gear, perks, summons) is read back by `build_arena_dto` from the loadout YAML `seed_workspace()` just wrote — the DTO layer hardcodes nothing, and with a pinned `now` + a `tempdir` the serialization is fully deterministic. Every fixture DTO build now uses the seeded tempdir (`ws.path()`); none use a bare `/tmp` path.

- [ ] **Step 2: Run tests to verify they fail**

Run (in `gui/src-tauri/`): `cargo test 2>&1 | tail -5` → FAIL to compile — `dto` items missing.

- [ ] **Step 3: Write the implementation**

`gui/src-tauri/src/dto.rs` (above the tests). Assemble from the lib; the only local maps are `squad_of`, the verb map, and `mission_unit`:

```rust
//! Fully-derived ArenaDto (spec D6): every state, color, level, tier, lane, and
//! ago-string is computed HERE from the lib's single honest sources so the
//! webview is a dumb renderer. No local-timezone strings — fixtures stay
//! machine-independent; the frontend renders wall clocks from `ts`/`clock_ms`.

use drover::loadout::{self, LoadoutDto};
use drover::roles::canonical_role;
use drover::snapshot::{self, Snapshot, STALE_MS};
use drover::store::{EventRecord, TaskCounts, TaskRecord};
use drover::util::fmt_ago;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

pub const BACKFILL_CAP: i64 = 200;

/// Roster rail squads (spec GUI-F07 role→squad map).
fn squad_of(role: &str) -> &'static str {
    match canonical_role(role) {
        "orchestrator" => "COMMAND",
        "worker" | "coder" => "OPERATIVES",
        _ => "RECON", // researcher, reviewer, future security
    }
}

/// Chronicle kind → (verb, color_class) — GUI-F03, mirrors arena-blend.html LOG.
fn verb_of(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "task_done" => ("MISSION COMPLETE", "v-green"),
        "task_claim" => ("CLAIMED", "v-cyan"),
        "task_fail" => ("FAILED", "v-red"),
        "loop_break" => ("LOOP GUARD", "v-amber"),
        "lease_expired" => ("LEASE EXPIRED", "v-amber"),
        "send" => ("COMMS", "v-dim"),
        "nudge" => ("NUDGE", "v-amber"),
        "agent_join" => ("DEPLOYED", "v-green"),
        "task_review" => ("REVIEW", "v-magenta"),
        _ => ("PULSE", "v-dim"), // heartbeat + anything else
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentCardDto {
    pub id: String,
    pub name: String,
    pub class: String,
    pub emblem: String,
    pub color: String,
    pub group: String,
    pub state: String,
    pub seen_ts: i64,
    pub seen_ago: String,
    pub unread: i64,
    pub missions: i64,
    pub mission_unit: String,
    pub level: i64,
    pub xp_pct: i64,
    pub branch: Option<String>,
    pub velocity_per_day: f64,
    pub contribution_pct: i64,
    pub tenure_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeedItemDto {
    pub id: i64,
    pub ts: i64,
    pub ago: String,
    pub kind: String,
    pub verb: String,
    pub color_class: String,
    pub agent: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskNodeDto { pub id: String, pub title: String, pub assignee: Option<String> }

#[derive(Debug, Clone, Serialize)]
pub struct TaskLaneDto { pub key: String, pub label: String, pub color: String, pub tasks: Vec<TaskNodeDto> }

#[derive(Debug, Clone, Serialize)]
pub struct ObjectiveDto {
    pub text: Option<String>,
    pub mode: String,
    pub live: bool,
    pub clock_ms: i64,
    pub done: i64,
    pub total: i64,
    pub counts: TaskCounts,
    pub tempo: Vec<u64>,
    pub tempo_peak: u64,
    pub reaction_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineRosterDto { pub known: Vec<String>, pub installed: Vec<String> }

#[derive(Debug, Clone, Serialize)]
pub struct ArenaDto {
    pub workspace: String,
    pub now: i64,
    pub idle: bool,
    pub activity_ago: Option<String>,
    pub objective: ObjectiveDto,
    pub roster: Vec<AgentCardDto>,
    pub loadouts: Vec<LoadoutDto>,
    pub board: Vec<TaskLaneDto>,
    pub engines: EngineRosterDto,
    pub roster_max_level: i64,
    pub roster_max_missions: i64,
}

pub fn feed_item(ev: &EventRecord) -> FeedItemDto {
    let (verb, color_class) = verb_of(&ev.kind);
    FeedItemDto {
        id: ev.id,
        ts: ev.ts,
        ago: String::new(), // filled by build_arena_dto where `now` is known
        kind: ev.kind.clone(),
        verb: verb.to_string(),
        color_class: color_class.to_string(),
        agent: ev.agent.clone(),
        detail: ev.detail.clone(),
    }
}

fn lane(key: &str, label: &str, tasks: &[TaskRecord], now_status: &str) -> TaskLaneDto {
    let nodes = tasks
        .iter()
        .filter(|t| t.status == now_status)
        .map(|t| TaskNodeDto { id: t.id.clone(), title: t.title.clone(), assignee: t.assigned_to.clone() })
        .collect();
    TaskLaneDto { key: key.into(), label: label.into(), color: snapshot::status_hex(now_status).to_string(), tasks: nodes }
}

pub fn build_arena_dto(snap: &Snapshot, workspace: &Path) -> ArenaDto {
    let now = snap.now;
    let total_missions: i64 = snap.done_by_agent.values().copied().sum::<i64>().max(1);

    // roster — keyed by agent
    let roster: Vec<AgentCardDto> = snap.agents.iter().map(|a| {
        let missions = snap.done_by_agent.get(&a.id).copied().unwrap_or(0);
        let seen_ts = a.last_seen.unwrap_or(a.joined_at);
        let state = match snapshot::presence(a.last_seen, a.joined_at, now) {
            "fresh" => "DEPLOYED", "stale" => "HOLDING", _ => "DOWN",
        };
        let role = canonical_role(&a.role);
        let tenure_ms = (now - a.joined_at).max(0);
        let tenure_days = (tenure_ms as f64 / 86_400_000.0).max(1e-6);
        AgentCardDto {
            id: a.id.clone(),
            name: drover::personas::resolve_name(&snap.personas, &a.role),
            class: role.to_string(),
            emblem: loadout::default_emblem(role).to_string(),
            color: snapshot::agent_hex(&a.id, &a.role).to_string(),
            group: squad_of(&a.role).to_string(),
            state: state.to_string(),
            seen_ts,
            seen_ago: fmt_ago(seen_ts, now),
            unread: snap.unread.get(&a.id).copied().unwrap_or(0),
            missions,
            mission_unit: if role == "orchestrator" { "integrations".into() } else { "missions".into() },
            level: snapshot::level_of(missions),
            xp_pct: snapshot::xp_pct(missions),
            branch: a.branch.clone(),
            velocity_per_day: missions as f64 / tenure_days,
            contribution_pct: (100 * missions / total_missions),
            tenure_ms,
        }
    }).collect();

    // loadouts — keyed by class (builtins ∪ live roles), class missions = Σ agent missions
    let mut classes: Vec<String> = loadout::BUILTIN_CLASSES.iter().map(|s| s.to_string()).collect();
    for a in &snap.agents {
        let r = canonical_role(&a.role).to_string();
        if !classes.contains(&r) { classes.push(r); }
    }
    let loadouts: Vec<LoadoutDto> = classes.iter().map(|class| {
        let class_missions: i64 = snap.agents.iter()
            .filter(|a| canonical_role(&a.role) == class)
            .map(|a| snap.done_by_agent.get(&a.id).copied().unwrap_or(0))
            .sum();
        let lo = loadout::load(workspace, class).unwrap_or_else(|_| loadout::Loadout::new(class));
        LoadoutDto::from(&lo, class_missions)
    }).collect();

    let board = vec![
        lane("queued", "Queued", &snap.tasks, "queued"),
        lane("claimed", "Claimed", &snap.tasks, "claimed"),
        lane("review", "In Review", &snap.tasks, "review"),
        lane("done", "Complete", &snap.tasks, "done"),
        lane("cancelled", "Cancelled", &snap.tasks, "cancelled"),
    ];

    let last_event_ts = snap.events.last().map(|e| e.ts);
    let roster_max_level = roster.iter().map(|a| a.level).max().unwrap_or(1).max(1);
    let roster_max_missions = roster.iter().map(|a| a.missions).max().unwrap_or(1).max(1);

    ArenaDto {
        workspace: workspace.display().to_string(),
        now,
        idle: last_event_ts.map(|ts| now - ts >= STALE_MS).unwrap_or(true),
        activity_ago: last_event_ts.map(|ts| fmt_ago(ts, now)),
        objective: ObjectiveDto {
            text: snap.goal.clone(),
            mode: snap.goal_mode.clone(),
            live: last_event_ts.map(|ts| now - ts < STALE_MS).unwrap_or(false),
            clock_ms: (snap.goal_set_at > 0).then(|| (now - snap.goal_set_at).max(0)).unwrap_or(0),
            done: snap.counts.done,
            total: snap.counts.total,
            counts: snap.counts,
            tempo: snap.throughput.clone(),
            tempo_peak: snap.throughput.iter().copied().max().unwrap_or(0),
            reaction_ms: snap.avg_delivery_ms,
        },
        roster,
        loadouts,
        board,
        engines: EngineRosterDto {
            known: loadout::KNOWN_RUNTIMES.iter().map(|s| s.to_string()).collect(),
            installed: loadout::installed_runtimes(),
        },
        roster_max_level,
        roster_max_missions,
    }
}
```

`build_arena_dto` fills each feed item's `ago` where it emits them (Task 6 backfill / tail) — `feed_item` leaves `ago` empty and the watcher/command sets `f.ago = fmt_ago(f.ts, now)` before emit, so the ring buffer carries a rendered age. Add `mod dto;` below the module doc in `gui/src-tauri/src/main.rs`.

- [ ] **Step 4: Run tests to verify they pass (fixture materializes)**

Run (in `gui/src-tauri/`): `cargo test 2>&1 | tail -6` → PASS; `git status --short ../ui/src/fixtures` shows `arena.json` created.
Run again `cargo test golden 2>&1 | tail -3` → still PASS (idempotent — no rewrite when unchanged).

- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/dto.rs gui/src-tauri/src/main.rs gui/ui/src/fixtures/arena.json
git commit -m "feat(gui): ArenaDto — honest per-agent gamification + per-class loadouts + golden fixture

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 5: Persona image delivery (workspace-resolved, bundled fallback)

**As old-plan Task 5, verbatim** (`2026-07-18-p3a-gui-shell.md` Task 5). Create `gui/src-tauri/src/personas.rs` with `persona_data_url(workspace, class) -> Option<String>` (resolution: workspace-relative manifest path → bundled `include_bytes!` default for the canonical role → `None`), the four tests (`bundled_defaults_cover_all_roles_and_the_security_placeholder`, `workspace_manifest_image_wins_over_bundled`, `missing_manifest_file_falls_back_to_bundled`, `unknown_role_without_bundle_is_none`), the `bundled`/`mime_for`/`data_url` helpers, and the `overlord-2.jpg` + `worker/coder/reviewer/researcher/security.png` includes. Add `mod personas;` to `main.rs`. The arena redesign changes nothing here — the ARENA splash and roster crops both consume the one art per persona over IPC (spec GUI-F06/D8).

- [ ] **Step 1:** tests — old-plan Task 5 Step 1 verbatim.
- [ ] **Step 2:** `cargo test personas 2>&1 | tail -5` → FAIL to compile.
- [ ] **Step 3:** implement — old-plan Task 5 Step 3 verbatim.
- [ ] **Step 4:** `cargo test 2>&1 | tail -5` → PASS.
- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/personas.rs gui/src-tauri/src/main.rs
git commit -m "feat(gui): persona images as data URLs with bundled include_bytes fallbacks

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 6: The watcher — EventSink + data_version poll loop emitting ArenaDto

**Files:**
- Create: `gui/src-tauri/src/watcher.rs`
- Modify: `gui/src-tauri/src/main.rs` (add `mod watcher;`)
- Test: inline in `gui/src-tauri/src/watcher.rs` (channel sink + real writer Store)

**Interfaces:** identical in shape to old-plan Task 6, only the snapshot DTO type changes:

```rust
pub trait EventSink: Send + 'static {
    fn snapshot(&self, dto: &ArenaDto);
    fn events(&self, batch: &[FeedItemDto]);
    fn error(&self, message: &str);
}
pub struct WatcherHandle { /* stop flag + join handle */ }   // stop() + Drop stops the thread
pub fn spawn_watcher(workspace: PathBuf, sink: Box<dyn EventSink>) -> WatcherHandle
pub const TAIL_BATCH: i64 = 200;
```

Semantics — **as old-plan Task 6 verbatim** (open read-only store; cursor = max existing event id; emit one snapshot immediately; loop `drover::watch::wait_for_change` up to 1s @25ms; on Change **or** timeout reload + emit a fresh `build_arena_dto` + any `events_after(cursor, TAIL_BATCH)` batch, advancing the cursor; errors emit `error(...)` + 500ms backoff; `stop()` ends promptly). The one change: `emit_all` calls `build_arena_dto` (not `build_snapshot_dto`) and, before `sink.events(&batch)`, sets each item's `ago` = `fmt_ago(ts, snap.now)`.

- [ ] **Step 1: Write the failing tests** — old-plan Task 6 Step 1 verbatim, with the `ChannelSink`/`Emitted` enum retyped to `ArenaDto`, and the two content assertions updated to the arena shape:
  - `emits_initial_snapshot_then_reacts_to_writes`: assert `first.roster.len() == 1`, then after registering `coder-1` loop until `snap.roster.len() == 2`.
  - `tails_only_new_events_with_a_monotonic_cursor`: unchanged (asserts `batch.len()==1`, `batch[0].kind=="task_fail"`, `batch[0].verb=="FAILED"`).
  - `failsafe_emits_on_an_idle_herd_and_stop_terminates`: unchanged (`b.now >= a.now`).
  - `watcher_never_advances_the_telemetry_checkpoint`: unchanged (GUI-N02).
- [ ] **Step 2:** `cargo test watcher 2>&1 | tail -5` → FAIL to compile.
- [ ] **Step 3:** implement `watcher.rs` — old-plan Task 6 Step 3 verbatim, swapping `build_snapshot_dto`→`build_arena_dto`, `SnapshotDto`→`ArenaDto`, and adding the `ago` fill in the tail branch. Add `mod watcher;` to `main.rs`.
- [ ] **Step 4:** `cargo test 2>&1 | tail -5` → PASS (watcher tests exercise real 1s failsafe ticks — a few seconds).
- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/watcher.rs gui/src-tauri/src/main.rs
git commit -m "feat(gui): data_version watcher emitting ArenaDto, own event cursor, 1s failsafe

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 7: App state (recents + selected hero) + Tauri commands

**Files:**
- Create: `gui/src-tauri/src/appstate.rs`
- Modify: `gui/src-tauri/src/main.rs` (commands, managed state, TauriSink)
- Test: inline in `gui/src-tauri/src/appstate.rs`

**Interfaces:** as old-plan Task 7, with `selected` added to prefs (GUI-N03 — selected hero is GUI-local, never in herd.db):
- `pub struct AppPrefs { recents: Vec<String>, last: Option<String>, selected: Option<String> }`, `load_prefs`/`save_prefs`/`push_recent` (dedupe, most-recent-first, cap 8).
- Commands the frontend invokes:
  - `list_recents() -> RecentsDto { recents, last_valid }` (pruned to dirs whose `.drover` exists).
  - `open_workspace(path) -> InitialPayload { workspace, arena: ArenaDto, feed: Vec<FeedItemDto> }` (validate → swap watcher → persist recents; backfill = most-recent `BACKFILL_CAP` events, each with `ago` filled).
  - `persona_image(class) -> Option<String>`.
  - `set_selected_hero(id) -> ()` (persists `selected`; app-data only).
  - Events emitted by `TauriSink`: `"snapshot"` (ArenaDto), `"events"` (Vec<FeedItemDto>), `"watcher_error"` (String).

- [ ] **Step 1: Write the failing tests** — old-plan Task 7 Step 1 verbatim (`prefs_roundtrip_and_missing_file_is_default`, `recents_cap_at_eight`, `corrupt_prefs_file_degrades_to_default`) plus:

```rust
    #[test]
    fn selected_hero_persists_but_is_gui_local_only() {
        let dir = tmp();
        let mut prefs = AppPrefs::default();
        prefs.selected = Some("coder-1".into());
        save_prefs(&dir, &prefs);
        assert_eq!(load_prefs(&dir).selected.as_deref(), Some("coder-1"));
        // it lives in the app-data json, never touching a herd db
        assert!(dir.join("prefs.json").exists());
    }
```

- [ ] **Step 2:** `cargo test appstate 2>&1 | tail -5` → FAIL to compile.
- [ ] **Step 3: Write the implementation** — `appstate.rs` as old-plan Task 7 Step 3 plus the `selected` field (default). `main.rs` as old-plan Task 7 Step 3 with: `InitialPayload.snapshot`→`arena: ArenaDto` built by `build_arena_dto`; the backfill loop fills `f.ago = fmt_ago(f.ts, arena.now)`; `TauriSink::snapshot(&ArenaDto)`; and the added command:

```rust
#[tauri::command]
fn set_selected_hero(gui: State<'_, Gui>, id: String) {
    let mut prefs = load_prefs(&gui.data_dir);
    prefs.selected = Some(id);
    save_prefs(&gui.data_dir, &prefs);
}
```

Register `set_selected_hero` in `generate_handler!` alongside `list_recents, open_workspace, persona_image`.

- [ ] **Step 4:** `cargo test 2>&1 | tail -5` → PASS. `cargo clippy --all-targets -- -D warnings 2>&1 | tail -3` → clean.
- [ ] **Step 5: Commit**

```bash
git add gui/src-tauri/src/appstate.rs gui/src-tauri/src/main.rs
git commit -m "feat(gui): recents + selected-hero prefs, open_workspace/list_recents/persona_image commands

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 8: Frontend types, zustand store (view routing + hero selection + ring buffer), Tauri glue, motion helper

**Files:**
- Create: `gui/ui/src/types.ts`, `gui/ui/src/store.ts`, `gui/ui/src/api.ts`, `gui/ui/src/lib/motion.ts`
- Test: `gui/ui/src/store.test.ts`

**Interfaces:**
- `types.ts` mirrors of `ArenaDto/AgentCardDto/LoadoutDto/FeedItemDto/TaskLaneDto/TaskNodeDto/ObjectiveDto/EngineRosterDto` field-for-field (`TaskCounts` = `{total,queued,claimed,review,done,cancelled}`; `tempo: number[]`; `reaction_ms: number|null`).
- `store.ts` zustand hook `useGui` with state `{ workspace: string|null; conn: "gate"|"live"|"stale"; view: "arena"|"armory"; selected: string|null; arena: Arena|null; feed: FeedItem[]; recents: string[]; personas: Record<string,string> }` and actions `{ applyInitial(p), applySnapshot(a), appendEvents(batch), setConn(c), setView(v), selectHero(id), setRecents(r), setPersona(class,url), reset() }`. `FEED_CAP = 500`. `selectHero(id)` sets `selected` (and calls `api.setSelectedHero(id)` fire-and-forget via a passed-in side-effect kept out of the store; the store stays pure — the wiring lives in `api.ts`). On `applyInitial`, `selected` defaults to `arena.roster[0]?.id`; `applySnapshot` preserves `selected` unless that id vanished (then falls back to first roster id — no cross-bleed).
- `api.ts` exports `initListeners()`, `openWorkspace(path)`, `listRecents()`, `personaImage(cls)`, `setSelectedHero(id)`, `pickFolder()` (the only file touching Tauri APIs — components stay mock-free). `selectHero` in the UI calls `useGui.getState().selectHero(id)` then `api.setSelectedHero(id)`.
- `lib/motion.ts` exports `const reduceMotion = window.matchMedia("(prefers-reduced-motion:reduce)").matches` and a `useReducedMotion()` hook (SSR-safe: falls back to `false`), so every component reads one source for the reduced-motion path (spec GUI-F07 full `prefers-reduced-motion`).

- [ ] **Step 1: Write the failing tests**

`gui/ui/src/store.test.ts`:

```ts
import { beforeEach, describe, expect, it } from "vitest";
import arenaFixture from "./fixtures/arena.json";
import type { Arena, FeedItem } from "./types";
import { FEED_CAP, useGui } from "./store";

const arena = arenaFixture as unknown as Arena;
const feed: FeedItem[] = arena.roster.length
  ? [{ id: 1, ts: arena.now - 3000, ago: "3s", kind: "task_done", verb: "MISSION COMPLETE", color_class: "v-green", agent: "worker-1", detail: "wire the watcher → done" }]
  : [];

describe("gui store", () => {
  beforeEach(() => useGui.getState().reset());

  it("applyInitial seeds workspace, arena, feed and selects the first hero", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed });
    const s = useGui.getState();
    expect(s.workspace).toBe("/ws");
    expect(s.arena?.roster.length).toBe(7);
    expect(s.selected).toBe(arena.roster[0].id);
    expect(s.conn).toBe("live");
    expect(s.view).toBe("arena");
  });

  it("selectHero + setView route both views", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed });
    useGui.getState().selectHero("coder-1");
    useGui.getState().setView("armory");
    expect(useGui.getState().selected).toBe("coder-1");
    expect(useGui.getState().view).toBe("armory");
  });

  it("appendEvents dedupes by id and caps the ring buffer", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed });
    useGui.getState().appendEvents(feed); // same id → no growth
    expect(useGui.getState().feed.length).toBe(1);
    const many: FeedItem[] = Array.from({ length: FEED_CAP + 50 }, (_, i) => ({ ...feed[0], id: 1000 + i }));
    useGui.getState().appendEvents(many);
    expect(useGui.getState().feed.length).toBe(FEED_CAP);
  });

  it("applySnapshot preserves the selection unless it vanished", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed });
    useGui.getState().selectHero("coder-1");
    useGui.getState().applySnapshot({ ...arena, now: arena.now + 1000 });
    expect(useGui.getState().selected).toBe("coder-1");
    useGui.getState().applySnapshot({ ...arena, roster: arena.roster.filter((a) => a.id !== "coder-1") });
    expect(useGui.getState().selected).toBe(arena.roster[0].id);
  });
});
```

- [ ] **Step 2:** `npm test 2>&1 | tail -8` → FAIL — `./types`/`./store` unresolved.
- [ ] **Step 3: Write the implementation** — `types.ts` (mirrors), `store.ts` (as specified above; `appendEvents` = dedupe-by-`id` + `slice(-FEED_CAP)`), `api.ts` (`initListeners` subscribes `snapshot`/`events`/`watcher_error` and arms a 3s stale timer as old-plan Task 8; `openWorkspace` invokes and `applyInitial`; `setSelectedHero(id)` = `invoke("set_selected_hero", { id })`), `lib/motion.ts`.
- [ ] **Step 4:** `npm test 2>&1 | tail -6` → PASS. `npm run build 2>&1 | tail -3` → OK.
- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/types.ts gui/ui/src/store.ts gui/ui/src/api.ts gui/ui/src/lib gui/ui/src/store.test.ts
git commit -m "feat(gui): frontend types, zustand store with view routing + hero selection + ring buffer

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 9: Theme shell — WorkspaceGate, TopNav (ARENA/ARMORY tabs + HUD), ObjectiveHeader, OpsTempo, view routing, keyboard nav, reduced-motion, focus

**Files:**
- Create: `gui/ui/src/components/{WorkspaceGate,TopNav,ObjectiveHeader,OpsTempo,AmbientField}.tsx`
- Modify: `gui/ui/src/App.tsx`, `gui/ui/src/theme.css` (only if a class is missing from the Task 3 port)
- Test: `gui/ui/src/components/shell.test.tsx`

**Interfaces:**
- `<WorkspaceGate onPick={(path)=>void} />` — guided empty state + recents list (pure props). A **newly-authored in-theme** GUI-F01 surface: the mockup is single-workspace and has no gate markup, so this glass card is built fresh from the arena tokens (`.chamfer`, glass panel, tier vars), not ported.
- `<TopNav />` — the `.head`: brand sigil, `[ARENA][ARMORY]` `role="tablist"` tabs bound to `useGui().view`/`setView` with `aria-selected` + visible `:focus-visible` outline, and the `.hud` cells (Mode from `objective.mode`, Herd LIVE/idle chip from `objective.live`, Mission Clock formatted `hh:mm:ss` from `objective.clock_ms`). Stale banner when `conn==="stale"`.
- `<ObjectiveHeader />` — the `.sub` bar: `OBJECTIVE` chip + goal text, the match-progress bar (`done/total`, width animated to `done/total`), the five count chips (queued/claimed/review/**done**/**cancelled** — cancelled always its own chip), and `<OpsTempo />`.
- `<OpsTempo />` — the `.tempo` sparkline: one `<i>` per `objective.tempo` bucket, `.peak` class where `v === tempo_peak`, height animated to `v/tempo_peak`; Peak + Reaction (`reaction_ms`, labelled "avg" — herd-wide, honest) labels.
- `<AmbientField />` — the `.field` + `.embers` background; embers only when `!reduceMotion` (spec GUI-F07 reduced-motion path).
- `App` wires: `initListeners()` → `listRecents()` → auto-open `last_valid`; renders `<WorkspaceGate/>` until `workspace`, else `<AmbientField/> + <TopNav/> + <ObjectiveHeader/>` and the routed body (`view==="arena" ? <Arena/> : <Armory/>` — Arena/Armory land in Tasks 10/11; here they can be empty `<section>` slots kept stable). Global keydown: `1`→arena, `2`→armory, `↑/↓` cycle `selected` through roster, `Enter`→armory (spec GUI-F07 keyboard nav) — skip when focus is in an input.

- [ ] **Step 1: Write the failing tests**

`gui/ui/src/components/shell.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import WorkspaceGate from "./WorkspaceGate";
import TopNav from "./TopNav";
import ObjectiveHeader from "./ObjectiveHeader";

const arena = arenaFixture as unknown as Arena;

describe("shell", () => {
  beforeEach(() => useGui.getState().reset());

  it("gate shows the guided empty state and recents", () => {
    useGui.getState().setRecents(["/tmp/herd-a", "/tmp/herd-b"]);
    const onPick = vi.fn();
    render(<WorkspaceGate onPick={onPick} />);
    expect(screen.getByText(/open a drover workspace/i)).toBeInTheDocument();
    fireEvent.click(screen.getByText("/tmp/herd-b"));
    expect(onPick).toHaveBeenCalledWith("/tmp/herd-b");
  });

  it("topnav routes arena/armory tabs and shows the mission clock", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [] });
    render(<TopNav />);
    const armory = screen.getByRole("tab", { name: /armory/i });
    expect(screen.getByRole("tab", { name: /arena/i })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(armory);
    expect(useGui.getState().view).toBe("armory");
    expect(screen.getByText(/CREATE/)).toBeInTheDocument(); // mode from objective
  });

  it("objective header shows progress done/total and keeps cancelled separate", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [] });
    render(<ObjectiveHeader />);
    expect(screen.getByText("6/16")).toBeInTheDocument();
    expect(screen.getByText(/cancelled/i)).toBeInTheDocument();
  });
});
```

- [ ] **Step 2:** `npm test 2>&1 | tail -8` → FAIL — modules unresolved.
- [ ] **Step 3: Write the implementation.** Port the `.head`/`.sub`/`.tempo` markup from `arena-blend.html` (lines 587–652 for the header/sub-bar; the JS `applyAccent`/`animateBars` logic becomes React effects). **`WorkspaceGate` is newly authored in-theme** — the mockup is single-workspace and ships no gate/empty-state markup, so this is a genuinely new GUI-F01 surface built from the arena glass/chamfer tokens (`.chamfer`, glass panel, tier vars), not a port. Each component reads `useGui` selectors; bars animate via a `useEffect` that sets width/height on mount (guarded by `reduceMotion`, which just sets the final value instantly). `TopNav` tabs carry `role="tab" aria-selected` + `:focus-visible` (already in the ported CSS). `App.tsx` replaces the Task 3 placeholder and wires `initListeners`/auto-open (mock `../api` in `App.test.tsx` exactly as old-plan Task 9 Step 4 note). Add the global keydown effect (`1/2/↑/↓/Enter`) calling `setView`/`selectHero`.
- [ ] **Step 4:** `npm test 2>&1 | tail -6` → PASS. `npm run build 2>&1 | tail -3` → OK.
- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/components gui/ui/src/App.tsx gui/ui/src/App.test.tsx gui/ui/src/theme.css
git commit -m "feat(gui): arena shell — gate, ARENA/ARMORY tabs, objective header, ops tempo, keys, reduced-motion

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 10: ARENA view — RosterRail (grouped) · HeroCard · HeroStage splash + LowerThird · LoadoutPreview · Chronicle + ObjectiveBoard toggle

**Files:**
- Create: `gui/ui/src/views/Arena.tsx`, `gui/ui/src/components/{RosterRail,HeroCard,HeroStage,LowerThird,LoadoutPreview,Chronicle,ObjectiveBoard}.tsx`
- Modify: `gui/ui/src/theme.css` (only if a class is missing from the Task 3 port)
- Test: `gui/ui/src/components/arena.test.tsx`

**Interfaces:**
- `<RosterRail />` — the `.rail`: agents grouped by `group` (COMMAND / OPERATIVES / RECON) with an `.rgroup` overline divider before each new group (preserve roster order); one `<HeroCard>` per agent. `role="listbox"`, cards `role="option"` with `aria-current` on the selected id and `.down` class when `state==="DOWN"`.
- `<HeroCard agent image onSelect />` — the `.rcard`: `.rport` persona crop (`personaImage(class)` from store cache, `object-position` from a per-class map mirroring `arena-blend.html` IMG.pos; fallback emblem when no image), `--rc` = `agent.color`, `.remb` emblem, `.rname` = name, `.rclass` = `agent.id`, `.rline` `LV {level}` + `.rxp` bar filled to `xp_pct`, `.rstate st-{state}` pill, `.rpip` unread badge when `unread>0`. Click → `selectHero`; double-click → `selectHero` + `setView("armory")`.
- `<HeroStage />` — the `.stage`: `.plate` blurred bg from the persona art, `.splash` cinematic render (`.down` desaturated when DOWN), `.scan/.vig/.rim/.sweep/.lockring` FX layers, the `.sigil` rank ring (`LVL {level}`), `.stage-hud` (`DRV // {ID}`), and `<LowerThird>`. Parallax via `--mx/--my` from a pointer effect (skip when `reduceMotion`). `--accent` set to the selected hero color on selection (mirrors `applyAccent`).
- `<LowerThird />` — the STRIKE lower-third: `.l3-emb`, eyebrow `CLASS · id` (collapse to just class when `class===id`, e.g. orchestrator), `LV {level}`, the massive `<h1>` name (per-character stagger spans; static when `reduceMotion`), `.statepill st-{state}` + `.seenline` (`SEEN {seen_ago} AGO · {missions} {MISSION_UNIT} · {TIER} TIER`), `.branchline` (`⌥ {branch}`).
- `<LoadoutPreview />` — the `.intel` panel for the selected hero's class loadout (looked up in `arena.loadouts` by `class`): ENGINE (runtime) + MODEL tier slot (rarity `data-tier`, `tier_pips` pips), doctrine, perk chips, gear chips (with the `GEAR_ICON` map from the mockup), summons chips; `Open Armory ▸` CTA (→ `setView("armory")`) + `↻` cycle-hero button.
- `<Chronicle />` — the `.scroller` kill-feed from `useGui().feed`, newest-first, each row `.logrow`: `.who` (agent color+emblem from roster lookup), `.verb {color_class}` + `.detail`, `.ago`. Stream-in stagger only when `!reduceMotion`.
- `<ObjectiveBoard />` — the `.lanes` board from `arena.board`: five lanes queued/claimed/review/**done**/**cancelled**, each `.obj-node` carries its assignee; cancelled rendered as its own muted terminal lane (`— objective cancelled —`), never merged into done.
- `<Arena />` — composes the body grid: `<RosterRail/>` + `<HeroStage/>` + right column (`<LoadoutPreview/>` + a `.subtabs` toggle switching `<Chronicle/>` ↔ `<ObjectiveBoard/>`).

- [ ] **Step 1: Write the failing tests**

`gui/ui/src/components/arena.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, FeedItem } from "../types";
import { useGui } from "../store";
import RosterRail from "./RosterRail";
import LowerThird from "./LowerThird";
import LoadoutPreview from "./LoadoutPreview";
import Chronicle from "./Chronicle";
import ObjectiveBoard from "./ObjectiveBoard";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}) }));
const arena = arenaFixture as unknown as Arena;
const seed = () => useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [] });

describe("arena", () => {
  beforeEach(() => { useGui.getState().reset(); seed(); });

  it("roster groups agents into COMMAND / OPERATIVES / RECON with one card each", () => {
    render(<RosterRail />);
    expect(screen.getByText("COMMAND")).toBeInTheDocument();
    expect(screen.getByText("OPERATIVES")).toBeInTheDocument();
    expect(screen.getByText("RECON")).toBeInTheDocument();
    expect(document.querySelectorAll(".rcard").length).toBe(7);
    expect(document.querySelector(".rcard.down")).toBeTruthy(); // researcher-1 is DOWN
  });

  it("lower-third shows the honest level treatment (name, LV, state, tier)", () => {
    render(<LowerThird />);
    expect(screen.getByText("OVERLORD")).toBeInTheDocument();
    // 6 missions → LV 3 (derived), NOT the mockup's illustrative LV 12
    expect(screen.getByText(/LV 3/)).toBeInTheDocument();
    expect(screen.getByText(/DEPLOYED/)).toBeInTheDocument();
    expect(screen.getByText(/APEX TIER/)).toBeInTheDocument();
    expect(screen.getByText(/6 INTEGRATIONS/)).toBeInTheDocument(); // orchestrator mission_unit
  });

  it("loadout preview shows the selected class build with rarity", () => {
    render(<LoadoutPreview />);
    expect(screen.getByText("opus")).toBeInTheDocument();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText("socraticode")).toBeInTheDocument();      // gear chip
    expect(screen.getByText("code-architect")).toBeInTheDocument();    // summon chip
  });

  it("chronicle maps kinds to verbs", () => {
    const feed: FeedItem[] = [
      { id: 1, ts: arena.now - 3000, ago: "3s", kind: "task_done", verb: "MISSION COMPLETE", color_class: "v-green", agent: "worker-1", detail: "wire the watcher → done" },
      { id: 2, ts: arena.now - 22000, ago: "22s", kind: "task_fail", verb: "FAILED", color_class: "v-red", agent: "coder-1", detail: "cargo test failed" },
    ];
    useGui.getState().appendEvents(feed);
    render(<Chronicle />);
    expect(screen.getByText("MISSION COMPLETE")).toBeInTheDocument();
    expect(document.querySelector(".v-red")).toBeTruthy();
  });

  it("objective board keeps cancelled as its own muted lane", () => {
    render(<ObjectiveBoard />);
    const done = screen.getByText("Complete").closest(".lane")!;
    expect(within(done as HTMLElement).queryByText(/cancelled/i)).toBeNull();
    expect(screen.getByText("Cancelled")).toBeInTheDocument();
  });
});
```

- [ ] **Step 2:** `npm test 2>&1 | tail -8` → FAIL — modules unresolved.
- [ ] **Step 3: Write the implementation.** Port the ARENA markup from `arena-blend.html` (lines 662–738) and the driving JS (`buildRail` 867–900, `buildChron`/`buildBoard` 915–953, `selectHero` 960–1016 stage+lower-third+intel, `buildSpark` reused via Task 9) into these React components. Persona images come from the store cache (`RosterRail` triggers `personaImage(class)` per unique class, mirroring old-plan Task 10's effect). All motion (`reveal`, `railIn` stagger, name stagger, lock-ring, parallax) is gated behind `reduceMotion`. Wire the `.subtabs` toggle to local state selecting Chronicle vs ObjectiveBoard. Selecting a hero updates BOTH views (the ARMORY reads the same `selected` from the store — Task 11).
- [ ] **Step 4:** `npm test 2>&1 | tail -6` → PASS. `npm run build 2>&1 | tail -3` → OK.
- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/views gui/ui/src/components gui/ui/src/theme.css
git commit -m "feat(gui): ARENA view — grouped roster rail, hero splash + lower-third, loadout preview, chronicle/board

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 11: ARMORY view — LevelPlate+XP · EquippedBuild · DoctrineUltimate · PassiveRunes · McpGear · Summons · CombatStats · EngineRoster · ReArmCTA (ghost)

**Files:**
- Create: `gui/ui/src/views/Armory.tsx`, `gui/ui/src/components/{ArmorySplash,LevelPlate,EquippedBuild,PassiveRunes,McpGear,Summons,CombatStats,EngineRoster,ReArmCTA}.tsx`
- Modify: `gui/ui/src/theme.css` (only if a class is missing from the Task 3 port)
- Test: `gui/ui/src/components/armory.test.tsx`

**Interfaces:** the ARMORY renders the **selected hero's class** — resolve `agent = roster.find(selected)`, `loadout = arena.loadouts.find(class===agent.class)`, and scale stat pips to `arena.roster_max_level`/`roster_max_missions` (honest, replacing the mockup's hardcoded 12/6).
- `<ArmorySplash />` — the `.arm-splash`: plate + `.fig` (`.down` when DOWN), `.arm-sig` signature class, `.arm-id` role/name/branch (name from persona, role adds `· SOLE INTEGRATOR` for orchestrator).
- `<LevelPlate />` — the `.xpblock`: `.lvlplate` (`LEVEL {level}`), `.xpmeta` `{missions} {mission_unit} complete` + `{xp_pct}% → LVL {level+1}`, `.xpbar` filled to `xp_pct` with the 5-node segmented track, `.xptrail`.
- `<EquippedBuild loadout />` — the `.equip-grid`: RUNTIME slot (`◆` + runtime), MODEL slot (`data-tier={model_tier}`, tier icon, `{model}`, `{model_tier} · {tier_sub}`, `tier_pips` pips), DOCTRINE·Ultimate slot (`⚡` + the ult verb: orchestrator→INTEGRATE, reviewer→ADJUDICATE, researcher→VERIFY, coder→COMMIT, else EXECUTE) + the `.ultcard` doctrine text.
- `<PassiveRunes loadout />` — the `.runes` list, one `.rune` per perk (`◈` glyph + text + `PASSIVE`).
- `<McpGear loadout />` — the `.inv-grid` of `.inv-cell gear` (icon from GEAR_ICON map + name + `MCP · Equipped`); `.inv-empty` when none.
- `<Summons loadout />` — the `.inv-grid` of `.inv-cell summon` (`✦` + name + `Summon · Ready`); `.inv-empty` when none.
- `<CombatStats agent />` — the `.stats` block: Missions, Level, XP-to-next (`xp_pct`), Reaction (`reaction_ms` avg — herd-wide, honestly labelled), Presence (state, colored), Unread; segmented pips scaled to roster maxima (`pip5(round(agent.level/roster_max_level*5))` etc.).
- `<EngineRoster engines loadout />` — the `.engines` chips over `arena.engines.known`, `.on` where `e===loadout.runtime` or `engines.installed.includes(e)`.
- `<ReArmCTA />` — the `.cta`: a ghosted, `aria-disabled="true"` "⚔ Re-Arm · Next Respawn" button (`NOTHING APPLIES MID-FLIGHT`; a click-flash but no write, spec D10/GUI-F08) + a `◂ Arena` back button (→ `setView("arena")`).
- `<Armory />` — composes `<ArmorySplash/>` + a `.sheet` stacking LevelPlate → EquippedBuild → PassiveRunes → McpGear → Summons → CombatStats → EngineRoster → ReArmCTA (each `.sec reveal-stagger`, static when `reduceMotion`).

- [ ] **Step 1: Write the failing tests**

`gui/ui/src/components/armory.test.tsx`:

```tsx
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Armory from "../views/Armory";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}) }));
const arena = arenaFixture as unknown as Arena;

describe("armory", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [] });
    useGui.getState().selectHero("coder-1");
    useGui.getState().setView("armory");
  });

  it("renders the selected hero's class build with honest level + rarity", () => {
    render(<Armory />);
    // coder class: opus/APEX, class missions coder-1(4)+coder-2(2)=6 → LEVEL 3
    expect(screen.getByText("LEVEL")).toBeInTheDocument();
    expect(screen.getByText("3")).toBeInTheDocument();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText(/Strict red/)).toBeInTheDocument();      // passive rune
    expect(screen.getByText("context7")).toBeInTheDocument();        // MCP gear cell
    expect(screen.getByText("COMMIT")).toBeInTheDocument();          // coder ult verb
  });

  it("renders the engine roster and a ghosted re-arm CTA", () => {
    render(<Armory />);
    for (const e of ["claude", "codex", "gemini", "droid", "devin"]) {
      expect(screen.getByText(e)).toBeInTheDocument();
    }
    const rearm = screen.getByRole("button", { name: /re-arm/i });
    expect(rearm).toHaveAttribute("aria-disabled", "true");
  });

  it("combat-stats pips scale to real roster maxima, not a hardcoded 12/6", () => {
    render(<Armory />);
    expect(screen.getByText(/Reaction/)).toBeInTheDocument();        // labelled avg (herd-wide, honest)
    expect(document.querySelectorAll(".stat .pips").length).toBeGreaterThan(0);
  });
});
```

- [ ] **Step 2:** `npm test 2>&1 | tail -8` → FAIL — modules unresolved.
- [ ] **Step 3: Write the implementation.** Port the ARMORY markup + `buildArmory` (lines 741–1113) into these React components. The `maxLvl=12/maxMsn=6` hardcodes in `buildArmory` are **replaced** by `arena.roster_max_level`/`roster_max_missions` (data-honesty). The ult-verb map, GEAR_ICON map, and pip helpers mirror the mockup. `ReArmCTA` renders inert (no write API exists). `.sec reveal-stagger` animations gated behind `reduceMotion`.
- [ ] **Step 4:** `npm test 2>&1 | tail -6` → PASS (all suites). `npm run build 2>&1 | tail -3` → OK.
- [ ] **Step 5: Commit**

```bash
git add gui/ui/src/views gui/ui/src/components gui/ui/src/theme.css
git commit -m "feat(gui): ARMORY view — level plate, equipped build, runes, gear, summons, stats, engine roster, ghost re-arm

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

---

### Task 12: Joined green gate, live smoke, docs, v0.5.0

**Files:**
- Create: `gate.sh`
- Modify: `Cargo.toml` (0.4.0 → 0.5.0), `CHANGELOG.md`, `README.md`

**Interfaces:** `./gate.sh` — the one command that proves the whole slice (spec §11): drover tests + clippy + fmt + lean build + gui crate tests/clippy/fmt + Vitest + Vite build.

- [ ] **Step 1: Write the gate script** — `gate.sh` **exactly as old-plan Task 12 Step 1** (the section headers and commands are unchanged: drover tests/clippy/fmt/lean-build, gui crate tests/clippy/fmt, ui vitest, ui vite build, final `GATE GREEN`). `chmod +x gate.sh`.
- [ ] **Step 2:** Run (repo root) `./gate.sh 2>&1 | tail -15` → every section runs, final line `GATE GREEN`. Fix anything red before proceeding.
- [ ] **Step 3: Live smoke (herd-down restore + live update + honest levels).** As old-plan Task 12 Step 3 (seed a demo workspace, `cargo tauri dev`, pick it in the gate) plus the arena-specific checks:
  - herd down → the ARENA renders the roster as heroes with `researcher`-style DOWN heroes cold/desaturated (restore works, GUI-F11/N05).
  - `drover send worker-1 "hello"` in a terminal → a CHRONICLE `COMMS` line + a snapshot tick within ~1s (GUI-F02/F03).
  - complete a task for an agent → its level plate / lower-third recompute lib-side (GUI-F04/D12 — the number was not hand-authored). Record the result in the commit body.
- [ ] **Step 4: Docs + version bump.**
  - `Cargo.toml`: `version = "0.5.0"`.
  - `CHANGELOG.md` — new top section:

```markdown
## [0.5.0] — 2026-07-18 — P3a GUI ARENA

- drover-gui (Tauri v2): read-only cinematic ARENA + ARMORY over `.drover/herd.db` —
  workspace gate with recents + session restore; grouped hero-select roster, hero splash +
  lower-third, objective header with match progress + OPS TEMPO, CHRONICLE kill-feed +
  OBJECTIVE-BOARD toggle, loadout preview; ARMORY character sheet (level plate + XP,
  equipped build, doctrine ultimate, passive runes, MCP gear, summons, combat stats,
  engine roster, ghosted re-arm).
- Honest gamification: level/XP from missions (quadratic curve), model→rarity tier
  (APEX/ELITE/SCOUT), presence→state — all derived lib-side; nothing fabricated.
- lib: Snapshot read-model lifted to `drover::snapshot` (+presence/palette-hex/severity
  +level-xp/rarity), `LoadoutDto`, `Store::open_read_only`, `find_workspace_from`.
- New joined gate: `./gate.sh` (cargo suites + clippy + fmt + lean build + Vitest + Vite build).
```

  - `README.md` — add a `## GUI (P3a — the arena)` section: prerequisites (Node ≥ 20, `cargo install tauri-cli --version "^2"`), `cd gui/src-tauri && cargo tauri dev`, what the two views show, the honest-gamification note, and the read-only guarantee (observes any workspace safely — never writes).
- [ ] **Step 5: Final gate + commit.** Run `./gate.sh 2>&1 | tail -3` → `GATE GREEN`.

```bash
git add gate.sh Cargo.toml CHANGELOG.md README.md
git commit -m "feat(gui): joined green gate, docs, v0.5.0 — P3a GUI arena complete

Live smoke: herd-down restore renders the roster; drover send visible in ~1s; levels recompute lib-side.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>"
```

(Merging `p3a-gui-arena` → master and tagging `v0.5.0` happens after the whole-branch review, per house workflow — not inside this task.)

---

## Self-Review

**Spec coverage:**
- GUI-F01 workspace gate/picker/recents/auto-open/prune → Tasks 7 (`list_recents`/`open_workspace`/prefs) + 9 (gate UI, auto-restore) ✓
- GUI-F02 snapshot pipeline 25ms/1s emitting ArenaDto → Task 6 (watcher) + Task 4 (DTO) ✓
- GUI-F03 CHRONICLE backfill + cursor + verb/color map + ring buffer → Tasks 4 (verb map), 6/7 (backfill), 8 (cap), 10 (Chronicle) ✓
- GUI-F04 loadout/gamification DTO (per-class LoadoutDto + per-agent level/xp/missions) → Task 1 (`LoadoutDto`, `level_of`/`xp_pct`) + Task 4 (assembly + honesty pin) ✓
- GUI-F05 presence/palette/rarity parity → Task 1 (lib helpers) + Task 4 (DTO) ✓
- GUI-F06 persona images (splash + roster crop from one art) → Task 5 ✓
- GUI-F07 ARENA hero-select (grouped roster, splash + big lower-third, loadout preview) → Tasks 9 (chrome) + 10 ✓
- GUI-F08 ARMORY character sheet (level plate, equipped build, runes, gear, summons, combat stats, engine roster, ghost re-arm) → Task 11 ✓
- GUI-F09 objective header + match progress + OPS TEMPO → Task 9 (ObjectiveHeader/OpsTempo) + Task 4 (ObjectiveDto) ✓
- GUI-F10 OBJECTIVE-BOARD toggle, cancelled its own muted terminal group → Task 4 (5-lane board) + Task 10 (ObjectiveBoard + toggle) ✓
- GUI-F11 session restore / herd-down / DOWN heroes cold → Tasks 4 (idle/state), 9 (live chip), 10 (`.down`), 12 (smoke) ✓
- GUI-F12 workspace switch, zero cross-bleed → Task 7 (swap watcher join-on-stop) + Task 8 (`reset`, selection re-anchor) ✓
- GUI-N01 read-only → Task 2 (`open_read_only` + `query_only=ON`); no write command exists (D10 re-arm inert) ✓
- GUI-N02 cursor isolation → Tasks 2 & 6 checkpoint-untouched tests ✓
- GUI-N03 app-data prefs incl. selected hero → Task 7 ✓ · GUI-N04 busy_timeout/WAL reader → Task 2 ✓
- GUI-N05 herd-down → watcher/store tests run with no drover process by construction + Task 12 smoke ✓
- GUI-N06 lean build unchanged → Task 1 & gate ✓ · GUI-N07 caps → Tasks 4 (BACKFILL_CAP), 6 (TAIL_BATCH), 8 (FEED_CAP) ✓
- GUI-N08 CSP local-only → Task 3 (`tauri.conf.json` csp, no remote origins; theme.css inline, persona bytes over IPC) ✓

**Data-honesty (spec D12) — the hard rule:**
- level/xp derive from the documented quadratic curve (Task 1 `level_of`/`xp_pct`, pinned by `level_and_xp_follow_the_quadratic_curve` at 0/1/3/4/6; Task 4 `every_level_derives_from_missions_not_a_literal`). The mockup's illustrative `LV 12` is explicitly NOT reproduced — the fixture and the LowerThird test assert the honest `LV 3`.
- rarity from model (Task 1 `model_tier`, T-05); class missions = Σ agent missions (Task 4 test); presence→state from 15s/120s thresholds; armory stat pips scale to `roster_max_level/missions`, not the mockup's hardcoded 12/6 (Task 11 replaces those literals). Reaction is the herd-wide `avg_delivery_ms`, honestly labelled — no faked per-agent value.

**Reuse of the old plan's backend foundation:** Tasks 2 & 5 are cited verbatim; Tasks 1, 3, 6, 7 adapt the old plan (Task 1 adds the honesty helpers + LoadoutDto; Task 3 swaps the dashboard theme tokens for the ARENA token/component CSS ported from `arena-blend.html`; Task 6 emits ArenaDto; Task 7 adds selected-hero persistence). Tasks 4 & 8–11 are the new arena/armory surface, fully specified.

**Deviations (intentional, small):**
1. Roster squads keep a **deterministic role→squad map** computed in the DTO — COMMAND = orchestrator, OPERATIVES = worker + coder, RECON = researcher + reviewer. This is the intentional, principled grouping: the mockup's hand-placement was inconsistent (it put `reviewer-1` under OPERATIVES and had *two* separate OPERATIVES sections), so the DTO's `group` is authoritative and the port renders from it. (If Albert prefers an exact mockup match, flip `reviewer`→OPERATIVES — a one-line change to `squad_of`.)
2. `theme.css` is a mechanical verbatim port of `arena-blend.html`'s `<style>` (the approved source of truth ships in-repo lockstep), with only `100vh`→`100%` height edits so it fills the Tauri window.
3. `persona_image` returns a `data:` URL string (as old-plan), consumed by CSP `img-src data:`.

**Type consistency:** `ArenaDto/AgentCardDto/LoadoutDto/FeedItemDto/TaskLaneDto/TaskNodeDto/ObjectiveDto/EngineRosterDto` (Tasks 1/4) ↔ `types.ts` mirrors (Task 8) field-for-field; `spawn_watcher/EventSink/WatcherHandle/TAIL_BATCH` match Tasks 6↔7; `presence/agent_hex/status_hex/event_severity/level_of/xp_pct/model_tier` match Tasks 1↔4; command names `list_recents/open_workspace/persona_image/set_selected_hero` match Tasks 7↔8; event names `snapshot/events/watcher_error` match Tasks 6/7↔8; the golden `arena.json` (Task 4) is the single contract every Vitest suite (Tasks 8–11) renders.

**Placeholder scan:** no TBD/TODO; every new task carries full code or a precise port reference (`arena-blend.html` line ranges + the driving JS functions) with exact commands and expected outcomes; verbatim reuses cite the exact source task.
