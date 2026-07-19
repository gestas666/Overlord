// The live flow-graph HUD view root (spec P3b). Scaffolded in Task 5; Task 6
// mounts the CardGrid squad-band stage; Task 7 overlays FlowTracks. HudPanel
// lands in Tasks 9–10. Uses the distinct `.hudview` class (not `.hud`, which the
// TopNav header already owns) so ported HUD CSS never collides with the header
// status cells.

import { useGui } from "../store";
import CardGrid from "../components/CardGrid";
import FlowTracks from "../components/FlowTracks";

export default function Hud() {
  const arena = useGui((s) => s.arena);
  if (!arena) return null;
  return (
    <div className="hudview" data-testid="hud-root">
      {/* FlowTracks appends its SVG overlay into the CardGrid `.stage`, sitting
          UNDER the persona bands (`.tracks` z-index below `.band`). */}
      <CardGrid />
      <FlowTracks />
    </div>
  );
}
