// Runtime-measured SVG flow-track overlay for the HUD stage (spec P3b Task 7).
// Structure ported verbatim from `gui/design/hud-flow.html`'s `buildTracks` /
// `anchor` / `spawnParticle` + the glow `<filter>`: it measures each persona
// card's rect relative to the stage, draws one cubic `<path>` per real edge via
// the pure `routePath` math, and appends 4 ambient `<animateMotion>` dots on
// message edges (faint dashed, no dots, for `assign`). Every value is DTO-
// derived — edges, colors and band routing all come from `arena.graph.edges`
// and `arena.roster` (data honesty, spec D11); nothing is hardcoded from the
// mockup. Rebuilds on a debounced stage `ResizeObserver` and when the edge list
// identity changes. The overlay sits UNDER the grid (`.tracks` z-index below the
// bands) inside the stage.

import { useContext, useEffect, useRef } from "react";
import { useGui } from "../store";
import { FlashCtx, HudSelCtx } from "../views/Hud";
import { routePath, type Route } from "../lib/tracks";
import { useReducedMotion } from "../lib/motion";

const SVGNS = "http://www.w3.org/2000/svg";
/** Squad band order (COMMAND=0, OPERATIVES=1, RECON=2) drives route selection. */
const BAND_INDEX: Record<string, number> = { COMMAND: 0, OPERATIVES: 1, RECON: 2 };

/** `#rrggbb` → `rgba(r,g,b,a)` (ported from the mockup's `hexA`). */
function hexA(hex: string, a: number): string {
  const n = parseInt(hex.replace("#", ""), 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}

/** Route by band index: same-band-below→down, below→above→up, RECON→COMMAND→leftReturn. */
function routeFor(from: number, to: number): Route {
  if (from === BAND_INDEX.RECON && to === BAND_INDEX.COMMAND) return "leftReturn";
  return from < to ? "down" : "up";
}

/** One bright, one-shot particle riding track `#trackId` (ported from the
 *  mockup's non-loop `spawnParticle`: `repeatCount=1, fill=freeze, dur~1.15s`,
 *  self-removing shortly after it lands). Fired on a live feed burst, not the
 *  ambient loop. */
function spawnBurst(svg: SVGSVGElement, trackId: string, color: string) {
  const c = document.createElementNS(SVGNS, "circle");
  c.setAttribute("r", "3.6");
  c.setAttribute("fill", color);
  c.setAttribute("filter", "url(#trk-glow)");
  const an = document.createElementNS(SVGNS, "animateMotion");
  an.setAttribute("dur", "1.15s");
  an.setAttribute("begin", "0s");
  an.setAttribute("rotate", "auto");
  an.setAttribute("repeatCount", "1");
  an.setAttribute("fill", "freeze");
  const mp = document.createElementNS(SVGNS, "mpath");
  mp.setAttribute("href", `#${trackId}`);
  mp.setAttributeNS("http://www.w3.org/1999/xlink", "href", `#${trackId}`);
  an.appendChild(mp);
  c.appendChild(an);
  svg.appendChild(c);
  setTimeout(() => c.remove(), 1150 + 400);
}

export default function FlowTracks() {
  const edges = useGui((s) => s.arena?.graph.edges ?? []);
  const roster = useGui((s) => s.arena?.roster ?? []);
  const { setFlash } = useContext(FlashCtx);
  const { mode, selected } = useContext(HudSelCtx);
  // Reduced-motion (spec HUD-N06/GUI-F07): tracks still DRAW; only the moving
  // particles (ambient loop + live bursts) are suppressed when the OS asks.
  const reduced = useReducedMotion();
  // The last feed item's id: a new value means a live event just arrived.
  const lastId = useGui((s) => s.feed[s.feed.length - 1]?.id);
  const primed = useRef(false);

  // On each NEW feed item, find the edge the actor drives, fire a one-shot
  // particle down it, and flash the target card (`.hit`). Every value is DTO-
  // derived (edge/color/target) — nothing from the mockup sample (spec D11).
  useEffect(() => {
    // Skip the first run (initial paint): only post-mount appends are "live".
    if (!primed.current) {
      primed.current = true;
      return;
    }
    if (lastId == null) return;
    const st = useGui.getState();
    const item = st.feed[st.feed.length - 1];
    if (!item || !item.agent) return;
    const es = st.arena?.graph.edges ?? [];
    // Prefer the outgoing edge (from===actor) so a send rides toward the
    // recipient; else the incoming edge (to===actor). The flashed card is chosen
    // by kind below (recipient for comms, actor otherwise).
    const edge = es.find((e) => e.from === item.agent) ?? es.find((e) => e.to === item.agent);
    if (!edge) return;
    // Event kind → burst color (mockup mapping): green done, red fail, else the
    // source-colored edge. Assign edges carry no color (`""`), so fall back to the
    // actor's real DTO color for a visible, honestly-colored burst.
    const color =
      item.kind === "task_done"
        ? "#4ade80"
        : item.kind === "task_fail"
          ? "#f87171"
          : edge.color || st.arena?.roster.find((a) => a.id === item.agent)?.color || edge.color;
    const svg = document.querySelector<SVGSVGElement>(".hudview .stage svg.tracks");
    const path = svg?.querySelector<SVGPathElement>(
      `path[data-from="${edge.from}"][data-to="${edge.to}"]`,
    );
    // Motion suppressed under reduced-motion: no burst particle rides the track.
    if (!reduced && svg && path && path.id) spawnBurst(svg, path.id, color);
    // Attribution (spec HUD-F06 "by agent + kind"): comms (`send`) flash the
    // RECIPIENT (edge.to); every other actor-centric kind flashes the ACTOR who
    // drove the event — not the message recipient.
    const flashId = item.kind === "send" ? edge.to : item.agent;
    setFlash({ id: flashId, color });
    const t = setTimeout(() => setFlash(null), 900);
    return () => clearTimeout(t);
  }, [lastId, setFlash, reduced]);

  useEffect(() => {
    const found = document.querySelector<HTMLElement>(".hudview .stage");
    if (!found) return;
    const stage: HTMLElement = found;

    // Band index per agent id, derived honestly from each card's DTO `group`.
    const band: Record<string, number> = {};
    roster.forEach((c) => { band[c.id] = BAND_INDEX[c.group] ?? BAND_INDEX.OPERATIVES; });

    const svg = document.createElementNS(SVGNS, "svg");
    svg.setAttribute("class", "tracks");
    svg.setAttribute("id", "tracks");
    svg.setAttribute("preserveAspectRatio", "none");
    svg.setAttribute("aria-hidden", "true");
    const defs = document.createElementNS(SVGNS, "defs");
    defs.innerHTML =
      `<filter id="trk-glow" x="-140%" y="-140%" width="380%" height="380%">` +
      `<feGaussianBlur stdDeviation="2.2" result="b"/>` +
      `<feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>`;
    svg.appendChild(defs);
    stage.appendChild(svg);

    const cardEl = (id: string) => stage.querySelector<HTMLElement>(`.card[data-id="${id}"]`);

    /** One glowing ambient dot riding track `#trk-i` (looping). */
    function spawnParticle(color: string, i: number, r: number, dur: number, begin: number) {
      const c = document.createElementNS(SVGNS, "circle");
      c.setAttribute("r", String(r));
      c.setAttribute("fill", color);
      c.setAttribute("filter", "url(#trk-glow)");
      const an = document.createElementNS(SVGNS, "animateMotion");
      an.setAttribute("dur", `${dur}s`);
      an.setAttribute("begin", `${begin}s`);
      an.setAttribute("rotate", "auto");
      an.setAttribute("repeatCount", "indefinite");
      const mp = document.createElementNS(SVGNS, "mpath");
      mp.setAttribute("href", `#trk-${i}`);
      mp.setAttributeNS("http://www.w3.org/1999/xlink", "href", `#trk-${i}`);
      an.appendChild(mp);
      c.appendChild(an);
      svg.appendChild(c);
    }

    /** 4 ambient dots per message edge. Isolated so Task 11 can gate this
        single call behind a reduced-motion guard without touching build(). */
    function spawnAmbient(color: string, i: number) {
      for (let k = 0; k < 4; k++) spawnParticle(color, i, 2.6, 2.8, (k / 4) * 2.8);
    }

    function build() {
      [...svg.querySelectorAll("path,circle")].forEach((e) => e.remove());
      const sref = stage.getBoundingClientRect();
      svg.setAttribute("viewBox", `0 0 ${sref.width} ${sref.height}`);
      edges.forEach((e, i) => {
        const aEl = cardEl(e.from), bEl = cardEl(e.to);
        if (!aEl || !bEl) return;
        const route = routeFor(band[e.from] ?? BAND_INDEX.OPERATIVES, band[e.to] ?? BAND_INDEX.OPERATIVES);
        const d = routePath(aEl.getBoundingClientRect(), bEl.getBoundingClientRect(), route, sref);
        const p = document.createElementNS(SVGNS, "path");
        p.setAttribute("id", `trk-${i}`);
        p.setAttribute("d", d);
        p.setAttribute("fill", "none");
        if (e.kind === "assign") {
          p.setAttribute("stroke", "rgba(130,148,170,.46)");
          p.setAttribute("stroke-width", "1.5");
          p.setAttribute("stroke-dasharray", "3 7");
        } else {
          p.setAttribute("stroke", hexA(e.color, 0.52));
          p.setAttribute("stroke-width", "2.2");
        }
        p.dataset.from = e.from;
        p.dataset.to = e.to;
        p.dataset.kind = e.kind;
        svg.appendChild(p);
        // Ambient particles ride message edges only (assign stays dashed/quiet).
        // Suppressed under reduced-motion — the track path still draws.
        if (e.kind === "msg" && !reduced) spawnAmbient(e.color, i);
      });
    }

    build();
    let rz: ReturnType<typeof setTimeout>;
    // Debounced rebuild on stage resize. Guarded for non-DOM test environments
    // (jsdom lacks ResizeObserver); the prod webview always provides it.
    const ro = typeof ResizeObserver !== "undefined"
      ? new ResizeObserver(() => { clearTimeout(rz); rz = setTimeout(build, 150); })
      : null;
    ro?.observe(stage);
    return () => { ro?.disconnect(); clearTimeout(rz); svg.remove(); };
  }, [edges, roster, reduced]);

  // Selection emphasis (mockup's `applyHighlight`/`clearSel`): when a hero is
  // inspected (mode==="agent"), raise incident edges and mute the rest; overview
  // resets every edge. Re-runs after any rebuild (shares `edges`/`roster` deps).
  useEffect(() => {
    const svg = document.querySelector<SVGSVGElement>(".hudview .stage svg.tracks");
    if (!svg) return;
    const active = mode === "agent" && selected != null;
    svg.querySelectorAll<SVGPathElement>("path[data-from]").forEach((p) => {
      const inc = active && (p.dataset.from === selected || p.dataset.to === selected);
      p.style.opacity = active ? (inc ? "1" : "0.12") : "1";
      if (p.dataset.kind === "msg") {
        p.setAttribute("stroke-width", active && inc ? "2.4" : "2.2");
      }
    });
  }, [mode, selected, edges, roster]);

  return null;
}
