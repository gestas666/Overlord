// The HUD right rail (spec P3b Tasks 9–10). A HUD-local `mode` — NOT the coerced
// `selected` — drives the overview/inspector split (the store re-anchors
// `selected` to roster[0], so it is never null; see p3b reconciliations Finding
// 2). mode==="overview" shows SYSTEM ALERTS + HERD PULSE + the reused
// `<Chronicle/>`; mode==="agent" shows the deep AGENT INSPECTOR (landed in Task
// 10). Selecting an agent — from a card or an alert row — persists the hero and
// flips the panel to "agent".

import { useGui } from "../store";
import { setSelectedHero } from "../api";
import SystemAlerts from "./SystemAlerts";
import HerdPulse from "./HerdPulse";
import Chronicle from "./Chronicle";

export default function HudPanel({
  mode,
  setMode,
}: {
  mode: "overview" | "agent";
  setMode: (m: "overview" | "agent") => void;
}) {
  const alerts = useGui((s) => s.arena?.alerts ?? []);

  const select = (agent: string) => {
    useGui.getState().selectHero(agent);
    setSelectedHero(agent);
    setMode("agent");
  };

  return (
    <aside className="panel" data-mode={mode}>
      {mode === "overview" ? (
        <div className="overview">
          <div className="psec">
            <h4>
              System Alerts <span className="r">{alerts.length} active</span>
            </h4>
            <SystemAlerts onSelect={select} />
          </div>
          <div className="psec">
            <h4>Herd Pulse</h4>
            <HerdPulse />
          </div>
          <div className="psec feed">
            <h4>
              Chronicle <span className="r">live</span>
            </h4>
            <Chronicle />
          </div>
        </div>
      ) : (
        // AGENT INSPECTOR — filled in Task 10.
        <div className="insp" />
      )}
    </aside>
  );
}
