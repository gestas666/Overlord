# fireworks-tech-graph — Verified Research (feeds P3 HUD design)

> Researched 2026-07-17 after Albert asked to "implement this or something like
> it because you get the visual of the flow":
> https://github.com/yizhiyanhua-ai/fireworks-tech-graph

## Bottom line

The repo exists and is popular (8.8k★, MIT, active, v1.2.0 2026-07-17) but it
is **not a live flow visualizer and has no fireworks/particle effect**.
"Fireworks" is the publisher's brand — the Chinese 一支烟花 ("a firework") AI
community. It is an agent skill + Python CLI that generates **static technical
diagrams** (SVG / 1920px PNG, a scripted 5.75s build-in GIF, and an offline
pan/zoom HTML export) from natural-language prompts via a JSON diagram IR with
a validation loop. "Multi-agent" appears only as a static diagram template
topic. No instrumentation, no event ingestion, nothing real-time. Python core
emits inline SVG directly — no D3/Three.js/WebGL; not a JS library, so there
is no runtime engine to embed in Tauri (only its static outputs embed).

## What Albert actually wants → P3 HUD centerpiece: live herd flow graph

Recreating "the visual of the flow" for a running herd means a real-time
animated flow graph in the Tauri webview:

- **Graph/nodes/edges:** React Flow (`@xyflow/react`, MIT) — controlled
  node/edge state, custom agent-node components (persona image, status,
  spinner), built-in + custom animated edges.
- **Message particles along edges:** custom React Flow edge using SVG
  `animateMotion` or a rAF loop moving dots along the edge path; for dense
  traffic / glow trails, overlay a **PixiJS** (WebGL 2D) particle layer keyed
  to edge geometry.
- **Auto-layout:** `dagre`/`elkjs` for orchestrator→worker hierarchies, or
  `d3-force` for organic motion.
- **Data feed:** Rust core emits agent-lifecycle/message/task events via
  Tauri's event system (`app.emit` → JS `listen`); graph state updates drive
  node status and spawn edge particles. Fully local, CSP-friendly.

drover's `events` table is already the spine — every mutation logs an event —
so the HUD feed is a tail of that table (or the P2 OTLP stream).

## Alternatives (maintained, embeddable)

- **React Flow / xyflow** (MIT) — de-facto node-graph UI; best fit for Tauri+React.
- **AntV G6** (MIT) — built-in edge flow animations (marching dashes, running
  circles) and force layouts out of the box.
- **Cytoscape.js** (MIT) — mature dynamic-network canvas library; strong
  layouts, scales past a few hundred nodes.

## Repo vitals (verified via GitHub API 2026-07-17)

8,784★ / 757 forks · MIT · created 2026-04-10 · Python ~75% + some JS ·
distributed via `npx -y skills add …` or git-clone into `~/.claude/skills` ·
org: yizhiyanhua-ai (Chinese Claude-Code/agent-skills community).

Could not verify: exact npm runtime deps (package.json showed scripts/bin,
no dependencies block).
