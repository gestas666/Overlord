// The HUD main stage: portrait persona cards grouped into COMMAND/OPERATIVES/
// RECON squad bands (spec P3b Task 6). Bands are derived from each card's DTO
// `group` field (HUD-F02) — matching FlowTracks' `BAND_INDEX[c.group]` source, so
// custom-role agents (group RECON, novel class) still render; empty bands are
// skipped. Selection persists via the store + IPC.

import { useContext } from "react";
import { useGui } from "../store";
import AgentGridCard from "./AgentGridCard";
import { setSelectedHero } from "../api";
import { HudSelCtx } from "../views/Hud";

const BANDS = ["COMMAND", "OPERATIVES", "RECON"] as const;

export default function CardGrid() {
  const roster = useGui((s) => s.arena?.roster ?? []);
  const selected = useGui((s) => s.selected);
  // Selection emphasis gates on `mode === "agent"` (Finding 2): overview shows no
  // card lit even though the store keeps a coerced `selected`.
  const { mode, setMode, adjacent } = useContext(HudSelCtx);
  // Clicking a card selects the hero AND flips the panel to the inspector
  // (Finding 2) — overview never emphasizes a card, so the flip is what lights it.
  const select = (id: string) => {
    useGui.getState().selectHero(id);
    setSelectedHero(id);
    setMode("agent");
  };
  // No agents in this workspace → a single honest empty-state node instead of
  // an empty stage (spec HUD-N07). Bands/tracks render nothing to route.
  if (roster.length === 0) {
    return (
      <div className={`stage${mode === "agent" ? " hassel" : ""}`}>
        <div data-testid="hud-empty" className="hud-empty">No agents in this workspace</div>
      </div>
    );
  }
  return (
    <div className={`stage${mode === "agent" ? " hassel" : ""}`}>
      {BANDS.map((squad) => {
        const cards = roster.filter((c) => c.group === squad);
        if (cards.length === 0) return null;
        return (
          <div className="band" key={squad}>
            {/* The HUD is full-page (App hides the arena RosterRail in hud view),
                so the band owns its squad label as a plain-text node — no longer
                a RosterRail collision to dodge. */}
            <span className="bandtag">{squad}</span>
            {cards.map((c) => (
              <AgentGridCard
                key={c.id}
                card={c}
                selected={mode === "agent" && selected === c.id}
                adjacent={mode === "agent" && adjacent.has(c.id)}
                onSelect={() => select(c.id)}
              />
            ))}
          </div>
        );
      })}
    </div>
  );
}
