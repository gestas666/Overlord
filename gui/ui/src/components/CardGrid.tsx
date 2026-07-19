// The HUD main stage: portrait persona cards grouped into COMMAND/OPERATIVES/
// RECON squad bands (spec P3b Task 6). Bands are derived from each card's
// `class`; empty bands are skipped. Selection persists via the store + IPC.

import { useContext } from "react";
import { useGui } from "../store";
import AgentGridCard from "./AgentGridCard";
import { setSelectedHero } from "../api";
import { HudSelCtx } from "../views/Hud";

const BANDS: [string, string[]][] = [
  ["COMMAND", ["orchestrator"]],
  ["OPERATIVES", ["worker", "coder"]],
  ["RECON", ["reviewer", "researcher", "security"]],
];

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
      {BANDS.map(([squad, classes]) => {
        const cards = roster.filter((c) => classes.includes(c.class));
        if (cards.length === 0) return null;
        return (
          <div className="band" key={squad}>
            {/* Label rendered via CSS `::before content:attr(data-squad)` — the
                persistent RosterRail already carries a plain-text COMMAND/
                OPERATIVES/RECON overline for the same groups, so emitting the
                squad word as a text node here would collide with it. The
                data-attr keeps the band label visible (and DTO-derived) without
                a duplicate text node. */}
            <span className="bandtag" data-squad={squad} />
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
