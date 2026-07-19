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

import { useEffect } from "react";
import { useGui } from "../store";
import { routePath, type Route } from "../lib/tracks";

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

export default function FlowTracks() {
  const edges = useGui((s) => s.arena?.graph.edges ?? []);
  const roster = useGui((s) => s.arena?.roster ?? []);

  useEffect(() => {
    const found = document.querySelector<HTMLElement>(".hudview .stage");
    if (!found) return;
    const stage: HTMLElement = found;

    // Band index per agent id, derived honestly from each card's DTO `group`.
    const band: Record<string, number> = {};
    roster.forEach((c) => { band[c.id] = BAND_INDEX[c.group] ?? BAND_INDEX.OPERATIVES; });

    const svg = document.createElementNS(SVGNS, "svg");
    svg.setAttribute("class", "tracks");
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
        if (e.kind === "msg") spawnAmbient(e.color, i);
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
  }, [edges, roster]);

  return null;
}
