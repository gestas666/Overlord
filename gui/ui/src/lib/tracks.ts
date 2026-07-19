// Pure routing math for the HUD flow-track overlay (spec P3b Task 7). Ported
// verbatim in structure from `gui/design/hud-flow.html`'s `anchor`/`buildTracks`
// cubic-path builder: given two card rects and the stage rect, emit the SVG
// `d` string for the edge, measured relative to the stage origin. No DOM, no
// domain state — the webview only draws geometry (spec HUD-N02).

type Rect = { left: number; top: number; right: number; bottom: number; width: number; height: number };
export type Route = "down" | "up" | "leftReturn";
const rel = (r: Rect, s: Rect) => ({ l: r.left - s.left, t: r.top - s.top, r: r.right - s.left, b: r.bottom - s.top,
  cx: r.left - s.left + r.width / 2, cy: r.top - s.top + r.height / 2 });
export function routePath(a: Rect, b: Rect, route: Route, stage: Rect): string {
  const s = rel(a, stage), t = rel(b, stage);
  if (route === "down") { const my = (s.b + t.t) / 2; return `M ${s.cx} ${s.b} C ${s.cx} ${my} ${t.cx} ${my} ${t.cx} ${t.t}`; }
  if (route === "up") { const my = (s.t + t.b) / 2; return `M ${s.cx} ${s.t} C ${s.cx} ${my} ${t.cx} ${my} ${t.cx} ${t.b}`; }
  const lx = Math.min(s.l, t.l) - 26; return `M ${s.l} ${s.cy} C ${lx} ${s.cy} ${lx} ${t.cy} ${t.l} ${t.cy}`;
}
