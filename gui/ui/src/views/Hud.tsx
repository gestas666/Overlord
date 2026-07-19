// The live flow-graph HUD view root (spec P3b). Scaffolded in Task 5; Task 6
// mounts the CardGrid squad-band stage. FlowTracks + HudPanel land in Tasks
// 7–10. Uses the distinct `.hudview` class (not `.hud`, which the TopNav header
// already owns) so ported HUD CSS never collides with the header status cells.

import { useGui } from "../store";
import CardGrid from "../components/CardGrid";

export default function Hud() {
  const arena = useGui((s) => s.arena);
  if (!arena) return null;
  return (
    <div className="hudview" data-testid="hud-root">
      <CardGrid />
    </div>
  );
}
