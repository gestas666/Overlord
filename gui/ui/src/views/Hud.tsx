// The live flow-graph HUD view root (spec P3b). Scaffolded in Task 5; Task 6
// mounts the CardGrid squad-band stage; Task 7 overlays FlowTracks. HudPanel
// lands in Tasks 9–10. Uses the distinct `.hudview` class (not `.hud`, which the
// TopNav header already owns) so ported HUD CSS never collides with the header
// status cells.

import { createContext, useEffect, useMemo, useState } from "react";
import { useGui } from "../store";
import CardGrid from "../components/CardGrid";
import FlowTracks from "../components/FlowTracks";
import HudPanel from "../components/HudPanel";

/** A short-lived target-card flash: the agent id to light up plus the burst
 *  color (green=task_done, red=task_fail, else source edge color). HUD-local
 *  ephemeral presentation state only (spec HUD-N02 — never domain state); set by
 *  FlowTracks on each live feed burst and read by AgentGridCard via this context
 *  (context, not a prop, so CardGrid stays a pure passthrough). */
export interface Flash {
  id: string;
  color: string;
}
export const FlashCtx = createContext<{
  flash: Flash | null;
  setFlash: (f: Flash | null) => void;
}>({ flash: null, setFlash: () => {} });

/** Selection-emphasis state shared with the stage (spec P3b Task 10). Emphasis
 *  gates on `mode === "agent"` — NOT the bare coerced `selected` (which the store
 *  re-anchors to roster[0], so overview would otherwise always light a card; see
 *  reconciliations Finding 2). `adjacent` is the id set incident to `selected`
 *  via `arena.graph.edges`, so non-adjacent cards dim (`.stage.hassel`). */
export const HudSelCtx = createContext<{
  mode: "overview" | "agent";
  setMode: (m: "overview" | "agent") => void;
  selected: string | null;
  adjacent: Set<string>;
}>({ mode: "overview", setMode: () => {}, selected: null, adjacent: new Set() });

/** True when a keystroke should be left to the focused element, not hijacked. */
function isTypingTarget(t: EventTarget | null): boolean {
  const el = t as HTMLElement | null;
  if (!el) return false;
  return (
    el.tagName === "INPUT" ||
    el.tagName === "TEXTAREA" ||
    el.isContentEditable === true
  );
}

export default function Hud() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const edges = useGui((s) => s.arena?.graph.edges ?? []);
  const [flash, setFlash] = useState<Flash | null>(null);
  // Overview-vs-inspector is a HUD-local mode (default "overview"), NOT the
  // coerced `selected` (the store re-anchors it to roster[0], so it is never
  // null — see p3b reconciliations Finding 2). HudPanel flips it to "agent" on
  // select; the mockup's `.panel[data-mode]` grammar renders from it.
  const [mode, setMode] = useState<"overview" | "agent">("overview");

  // Esc returns to overview (mockup's `clearSel`). Guarded so it never steals a
  // keystroke from a focused text field.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !isTypingTarget(e.target)) setMode("overview");
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // Ids incident to the selected hero (mockup's `neighborsOf`).
  const adjacent = useMemo(() => {
    const s = new Set<string>();
    if (selected) {
      for (const e of edges) {
        if (e.from === selected) s.add(e.to);
        if (e.to === selected) s.add(e.from);
      }
    }
    return s;
  }, [edges, selected]);

  if (!arena) return null;
  return (
    <FlashCtx.Provider value={{ flash, setFlash }}>
      <HudSelCtx.Provider value={{ mode, setMode, selected, adjacent }}>
        <div className="hudview" data-testid="hud-root">
          {/* FlowTracks appends its SVG overlay into the CardGrid `.stage`, sitting
              UNDER the persona bands (`.tracks` z-index below `.band`). */}
          <CardGrid />
          <FlowTracks />
          <HudPanel mode={mode} setMode={setMode} />
        </div>
      </HudSelCtx.Provider>
    </FlashCtx.Provider>
  );
}
