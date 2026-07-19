// The HUD main stage: portrait persona cards grouped into COMMAND/OPERATIVES/
// RECON squad bands (spec P3b Task 6). Bands are derived from each card's
// `class`; empty bands are skipped. Selection persists via the store + IPC.

import { useGui } from "../store";
import AgentGridCard from "./AgentGridCard";
import { setSelectedHero } from "../api";

const BANDS: [string, string[]][] = [
  ["COMMAND", ["orchestrator"]],
  ["OPERATIVES", ["worker", "coder"]],
  ["RECON", ["reviewer", "researcher", "security"]],
];

export default function CardGrid() {
  const roster = useGui((s) => s.arena?.roster ?? []);
  const selected = useGui((s) => s.selected);
  const select = (id: string) => {
    useGui.getState().selectHero(id);
    setSelectedHero(id);
  };
  return (
    <div className="stage">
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
                selected={selected === c.id}
                onSelect={() => select(c.id)}
              />
            ))}
          </div>
        );
      })}
    </div>
  );
}
