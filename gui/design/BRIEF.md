# drover — THE ARENA — master brief (single source of truth)

## What you're building
A **AAA game-grade command interface** for **drover**, a system that drives a *herd* of autonomous AI
coding agents. The client rejected a "glorified kanban dashboard." He wants a **modern gamified arena**:
the feel of a **hero-shooter / MOBA / action-RPG hero-select + loadout screen** — Valorant agent select,
League of Legends champion select, Overwatch hero gallery, Destiny 2 character/subclass screen, Apex
legend select, Diablo character sheet. Cinematic. Dramatic. "Lock in." It must look like a shipped AAA
game front-end, not a web dashboard with rounded rectangles.

drover's own code already frames this world in action-RPG terms (this is REAL product vocabulary — use it):
- Agents are **classes/heroes**. Roles: **orchestrator, worker, coder, reviewer, researcher** (+ future security).
- Each class has a **loadout** = its build you **equip**: **runtime** (which AI engine), **model** (power tier),
  **doctrine** (role directive / ultimate), **perks** (standing buffs), **gear** (MCP servers = equipment),
  **subagents** (summons). "Equip its build… nothing applies mid-flight; the next spawn/respawn arms with it."
- **"Missions completed feed each class's level."** → real LEVELING. Agents **deploy**, **respawn**, run in
  **isolated worktrees**. The Overlord is the sole integrator/merge authority.

## TWO VIEWS ARE REQUIRED (both fully realized — the client explicitly asked "how will the loadout screen look")
1. **ARENA / HERO SELECT** (the landing): a cinematic hero-select. A large feature **hero splash** of the
   selected/hovered agent (full persona art, dramatic vignette + role-colored rim light, name/class/level
   lower-third, DEPLOYED status). A **roster rail** of selectable hero cards (the herd). An **objective bar**
   (the mission) and a **combat-log** feed (events as a kill-feed). Selecting a hero updates the feature and
   can open their loadout.
2. **LOADOUT / ARMORY** (character sheet): the selected hero's full build screen — big splash on one side, and
   on the other the **equipped build**: RUNTIME slot, MODEL tier gauge, DOCTRINE (ultimate), PERKS (passive
   chips), GEAR slots (MCP equipment), SUBAGENTS (summons), a **LEVEL + XP bar** (from missions completed), and
   combat STATS. Give it "EQUIP / ARM / respawn" energy even though P3a reads-only.
Provide a clear way to move between the two (tabs like [ARENA] [ARMORY], and/or clicking a hero opens their loadout).

## THE PERSONA ART — USE THE REAL IMAGES (this was a hard client requirement he called out)
Cinematic full-body character splash art, dark cyber server-temple, moody lighting, holographic accents.
Reference them by RELATIVE URL (they sit beside your output file). Do NOT base64-embed (keep it fast):
- `personas/overlord-2.jpg` — **Overlord (orchestrator)** — 1024×1024 square. A menacing red-eyed armored
  dark-lord/king in ornate black-red armor + cape on a throne dais. RED/crimson accent. Boss/commander.
- `personas/worker.png` — **Worker** — 1672×941. Cyberpunk operative, long coat, holding a laptop, green holo screens.
- `personas/coder.png` — **Coder** — 1672×941. Hooded coder with laptop, green code holograms, dark crypt.
- `personas/reviewer.png` — **Reviewer** — 1672×941. Figure with glasses + tablet inspecting green holo panels.
- `personas/researcher.png` — **Researcher** — 1672×941. Hooded scout/rogue, blue scarf + cloak, explorer vibe.
- `personas/security.png` — **Security** — 1672×941. Tactical operative with green security holo (locks/shields). (future class)
Framing tips: the 1672×941 arts are landscape with the character roughly centered — for the big **feature
splash** use them near-full-bleed with a heavy bottom vignette + rim light; for **roster cards** crop to a
tall portrait focusing the character (e.g. `object-fit:cover; object-position: 50% 28%`). Overlord is square.
Let the art's own atmosphere shine; use the role color for rim light, frame, badges, bars.

## PALETTE (drover role colors = the UI chrome accents; each hero gets a signature color)
Orchestrator/command **#F59E0B amber** · Reviewer **#E879F9 magenta** · worker/coder/researcher cyan-blue family
(**#22D3EE #60A5FA #2DD4BF #7DD3FC #38BDF8**) · OK/done/deployed **#4ADE80 green** · warn **#FBBF24** · danger/down **#F87171**
· status queued **#94A3B8** claimed **#22D3EE** review **#E879F9** done **#4ADE80** cancelled **#475569**
· text **#E2E8F0** dim **#64748B** faint **#475569** · deep base **#05070D / #0B1120**.
Model tier / rarity: **OPUS = APEX** (gold/amber, legendary) · **SONNET = ELITE** (violet/cyan, epic) · **HAIKU = SCOUT** (green, rare).

## THE DATA (render EXACTLY this — every number on screen must derive from here; NO invented totals)
OBJECTIVE (the match): text "ship the glassmorphic P3a dashboard" · mode CREATE · herd LIVE · mission clock 01:42:17 ·
progress 6 done / 16 total. Counts: total 16 · queued 3 · claimed 3 · review 2 · done 6 · cancelled 2. avg delivery 84 ms.
Throughput / OPS TEMPO — 60 buckets, peak 11:
[0,0,1,0,0,2,1,0,3,1,0,0,2,4,1,0,2,1,3,2,0,1,5,3,2,4,1,0,2,6,3,1,4,2,5,3,2,7,4,2,1,3,6,4,8,5,3,2,6,9,5,4,7,3,6,4,8,5,7,11]

ROSTER (7 deployed agents; presence → state DEPLOYED=fresh / HOLDING=stale / DOWN=dead):
| id | class | persona | emblem | color | state | seen | unread | missions | level | xp% | branch |
| orchestrator | orchestrator | Overlord | ♛ | #F59E0B | DEPLOYED | 2s | 0 | 6 integrations | 12 | 60 | (master · sole integrator) |
| reviewer-1 | reviewer | Reviewer | ◉ | #E879F9 | DEPLOYED | 8s | 1 | 3 | 7 | 45 | drover/reviewer-1 |
| coder-1 | coder | Coder | λ | #60A5FA | DEPLOYED | 5s | 0 | 4 | 8 | 70 | drover/coder-1 |
| coder-2 | coder | Coder | λ | #38BDF8 | HOLDING | 38s | 0 | 2 | 5 | 30 | drover/coder-2 |
| worker-1 | worker | Worker | ⚔ | #22D3EE | DEPLOYED | 3s | 2 | 5 | 9 | 85 | drover/worker-1 |
| worker-2 | worker | Worker | ⚔ | #2DD4BF | HOLDING | 52s | 0 | 1 | 3 | 20 | drover/worker-2 |
| researcher-1 | researcher | Researcher | ✦ | #7DD3FC | DOWN | 6m | 0 | 2 | 4 | 40 | drover/researcher-1 |

LOADOUTS (per class — the equipped build):
- orchestrator: runtime **claude** · model **opus** (APEX) · doctrine "Sole integrator — writing agents never share a tree; the Overlord alone merges." · perks ["Runs the herd to completion — no gates","Sole merge authority","Spawns & nudges the herd"] · gear ["socraticode","lean-ctx"] · subagents ["code-architect"]
- worker: runtime **claude** · model **sonnet** (ELITE) · doctrine "Generalist executor — claim any task, deliver in an isolated worktree." · perks ["Worktree + branch isolation","No shared working tree"] · gear ["exa"] · subagents []
- coder: runtime **claude** · model **opus** (APEX) · doctrine "Code-only specialist — TDD, no scope creep." · perks ["Strict red→green→commit","Code changes only"] · gear ["context7","socraticode"] · subagents []
- reviewer: runtime **claude** · model **opus** (APEX) · doctrine "Two-lens adversarial review — refute before you approve." · perks ["Blocks on -D warnings","Independent verification"] · gear ["lean-ctx"] · subagents ["code-reviewer"]
- researcher: runtime **claude** · model **sonnet** (ELITE) · doctrine "Verify, don't fabricate — cross-validate every claim." · perks ["Cross-validates sources","Cites or it didn't happen"] · gear ["exa","parallel-search"] · subagents ["web-researcher"]
Known runtimes drover can launch (show as the engine roster): claude, codex, gemini, opencode, grok, agy, droid, pi, omp, devin.

TASKS (the objective board — optional secondary panel; keep if it fits the arena, styled as objectives not a plain kanban):
queued: "index the events table", "wire the OTLP exporter", "add busy_timeout guard"
claimed: "build persona cards"(worker-1), "lift Snapshot read-model"(coder-1), "generate golden fixtures"(coder-2)
review: "review kanban lanes"(reviewer-1), "scaffold drover-gui crate"(reviewer-1)
done: "watcher poll loop","presence thresholds","palette hex map","read-only Store","DTO derivation","recents persistence"
cancelled: 2 (its own muted terminal state — NOT mixed into done)

COMBAT LOG (events, newest first — style as a kill-feed; map kinds to verbs, keep the real agent+detail+ago):
task_done→"MISSION COMPLETE"(green) · task_claim→"CLAIMED"(cyan) · task_fail→"FAILED"(red) · loop_break→"LOOP GUARD"(amber) ·
lease_expired→"LEASE EXPIRED"(amber) · send→"COMMS"(dim) · nudge→"NUDGE"(amber) · agent_join→"DEPLOYED"(green) · task_review→"REVIEW"(magenta) · heartbeat→"PULSE"(dim)
1 worker-1 MISSION COMPLETE "wire the watcher → done" 3s · 2 orchestrator COMMS "→ coder-1: lift Snapshot read-model" 6s ·
3 coder-2 CLAIMED "generate golden fixtures" 14s · 4 coder-1 FAILED "cargo test failed: 2 assertions" 22s ·
5 worker-2 LOOP GUARD "loop guard tripped (3 cycles)" 40s · 6 reviewer-1 REVIEW "review requested: scaffold crate" 58s ·
7 orchestrator NUDGE "nudged worker-2 (stalled 45s)" 1m · 8 researcher-1 LEASE EXPIRED "lease expired: index events" 2m ·
9 coder-1 MISSION COMPLETE "read-only Store → done" 3m · 10 reviewer-1 COMMS "→ orchestrator: 2 changes requested" 4m ·
11 worker-2 DEPLOYED "worker-2 joined the herd" 5m · 12 worker-1 MISSION COMPLETE "presence thresholds → done" 6m ·
13 worker-1 CLAIMED "build persona cards" 7m · 14 coder-1 PULSE "coder-1 alive" 8m

## GAMIFICATION (make it feel like a game — but keep numbers honest, no fabrication)
Levels/XP come from missions completed (real product concept). Present DEPLOYED/HOLDING/DOWN as glowing status
states (DOWN = desaturated/cold ember). Model tier as a rarity gauge (APEX/ELITE/SCOUT). Class emblems + role
color as each hero's signature. Rank sigils, XP bars, tier frames, "eliminations = missions", "reaction = avg
delivery". Objective progress as a match progress bar (6/16). OPS TEMPO as a momentum meter. Unread as an alert
pip. It should feel competitive and alive — but do NOT invent numbers that aren't in the data above.

## MOTION (cinematic — this must feel ALIVE, it's the whole point)
Hero splash parallax / slow ken-burns drift; selection transition when switching heroes; holographic scan lines
on the feature; XP/tempo bars that animate to value on load; ambient particles/embers; a "deploy" pulse on live
heroes; combat-log entries that stream in. An orchestrated boot reveal. Spend boldness on ONE signature moment
(e.g. the hero splash reveal) and keep the rest disciplined. **Full `@media (prefers-reduced-motion:reduce)`
path** that freezes drift/particles/pulse and renders everything statically.

## HARD CONSTRAINTS
- ONE self-contained `.html`. ALL CSS + JS inline. The ONLY external references allowed are the `personas/*.png|jpg`
  images by relative URL — no CDNs, no web fonts, no other remote resources. System font stacks only (heavy weights +
  uppercase tracking for the display type to get a game feel — e.g. system-ui/-apple-system Black; ui-monospace/"SF Mono"
  for stats). It must survive CSP `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'`.
- Desktop-first **1440×900** (the app window). No horizontal PAGE scroll; internal panels scroll. Degrade gracefully narrower.
- Accessibility floor: visible keyboard focus, WCAG-AA text contrast on all text, honor prefers-reduced-motion.
- Every displayed number derives from THE DATA above. Zero invented totals. Zero placeholder/lorem.
- Static declared CSS (no runtime <style> injection). Clean structure, no console errors.

## THE BAR
9 of 10 AI UIs are lifeless slop to this client, and he already rejected one "cool but glorified kanban" from us.
This is the redo that proves capability. Make it mindblowing, dopamine-inducing, addictive — a screen he'd screenshot
and show people. Ground every choice in the subject (driving a herd of AI agents) and the real persona art. Build the
best game-front-end of your career.
