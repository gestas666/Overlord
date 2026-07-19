// The live flow-graph HUD view root (spec P3b). Scaffolded in Task 5; Task 6
// mounts the CardGrid squad-band stage; Task 7 overlays FlowTracks. HudPanel
// lands in Tasks 9–10. Uses the distinct `.hudview` class (not `.hud`, which the
// TopNav header already owns) so ported HUD CSS never collides with the header
// status cells.

import { createContext, useState } from "react";
import { useGui } from "../store";
import CardGrid from "../components/CardGrid";
import FlowTracks from "../components/FlowTracks";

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

export default function Hud() {
  const arena = useGui((s) => s.arena);
  const [flash, setFlash] = useState<Flash | null>(null);
  if (!arena) return null;
  return (
    <FlashCtx.Provider value={{ flash, setFlash }}>
      <div className="hudview" data-testid="hud-root">
        {/* FlowTracks appends its SVG overlay into the CardGrid `.stage`, sitting
            UNDER the persona bands (`.tracks` z-index below `.band`). */}
        <CardGrid />
        <FlowTracks />
      </div>
    </FlashCtx.Provider>
  );
}
