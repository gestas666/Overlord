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
import AgentInspector from "./AgentInspector";

export default function HudPanel({
  mode,
  setMode,
}: {
  mode: "overview" | "agent";
  setMode: (m: "overview" | "agent") => void;
}) {
  const alerts = useGui((s) => s.arena?.alerts ?? []);
  const roster = useGui((s) => s.arena?.roster ?? []);
  const loadouts = useGui((s) => s.arena?.loadouts ?? []);
  const selected = useGui((s) => s.selected);
  const feed = useGui((s) => s.feed);

  const select = (agent: string) => {
    useGui.getState().selectHero(agent);
    setSelectedHero(agent);
    setMode("agent");
  };

  // The inspected card is the coerced `selected` hero (never null — the store
  // re-anchors to roster[0]); its loadout and this-agent activity are filtered
  // client-side (spec HUD-N02) from the DTO, nothing derived.
  const card = roster.find((c) => c.id === selected);
  const loadout = card ? loadouts.find((l) => l.class === card.class) : undefined;
  const activity = card
    ? feed.filter((f) => f.agent === card.id).slice(-5).reverse()
    : [];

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
      ) : card ? (
        <AgentInspector
          card={card}
          loadout={loadout}
          activity={activity}
          onClose={() => setMode("overview")}
        />
      ) : null}
    </aside>
  );
}
