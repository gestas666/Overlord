// The live flow-graph HUD view root (spec P3b). A scaffold in Task 5 — the
// CardGrid + FlowTracks + HudPanel are filled in Tasks 6–10. Uses the distinct
// `.hudview` class (not `.hud`, which the TopNav header already owns) so ported
// HUD CSS never collides with the header status cells.

import { useGui } from "../store";

export default function Hud() {
  const arena = useGui((s) => s.arena);
  if (!arena) return null;
  return <div className="hudview" data-testid="hud-root" />;
}
