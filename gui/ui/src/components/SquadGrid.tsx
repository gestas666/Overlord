// The Command-mode bay grid (spec DECK-F02/N03). Configurable 2/4/6/8 grid.
// Attention-first ordering applies ONLY on overflow (DOWN → HOLDING → unread →
// healthy), reserving one cell for an OFF-DECK tile that counts EVERY hidden
// unit by state and opens a scrollable list of all of them (never hides a unit,
// DECK-N03). When the roster fits, the spare cell is an OPEN-BAY tile routing to
// Compose. Zero agents → an empty state prompting Compose. Ports gui/design/
// deck.html renderCommand()/overflowTile()/openBay().
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";
import BayCard from "./BayCard";
import type { AgentCard } from "../types";

const COLS: Record<number, number> = { 2: 2, 4: 2, 6: 3, 8: 4 };
const SIZES = [2, 4, 6, 8] as const;

/** Attention-first priority: DOWN(0) → HOLDING(1) → unread(2) → healthy(3). */
function priority(a: AgentCard): number {
  return a.state === "DOWN" ? 0 : a.state === "HOLDING" ? 1 : a.unread > 0 ? 2 : 3;
}

/** Split the roster for the selected grid size: full when it fits, else
 *  attention-first with the last cell reserved for the OFF-DECK tile. */
function layout(roster: AgentCard[], size: number): { shown: AgentCard[]; hidden: AgentCard[] } {
  if (size >= roster.length) return { shown: roster, hidden: [] };
  const sorted = [...roster].sort((x, y) => priority(x) - priority(y)); // stable → bay order within a tier
  const cap = size - 1;
  return { shown: sorted.slice(0, cap), hidden: sorted.slice(cap) };
}

export default function SquadGrid({ renderRail, control, cards, gridSize, onGridSize }: {
  renderRail?: (card: AgentCard) => ReactNode;
  control?: ReactNode;              // Task 9 docks <MissionControlBar/> here
  cards?: AgentCard[];              // defaults to the store roster
  gridSize: number;                 // Deck-owned (shared with Compose) — NO internal size state (R6)
  onGridSize: (n: number) => void;
}) {
  const storeRoster = useGui((s) => s.arena?.roster ?? []);
  const roster = cards ?? storeRoster;
  const setDeckMode = useGui((s) => s.setDeckMode);
  const [overflowOpen, setOverflowOpen] = useState(false);

  // Fetch any uncached class personas (RosterRail pattern); render never blocks.
  const classes = useMemo(() => [...new Set(roster.map((a) => a.class))], [roster]);
  useEffect(() => {
    for (const c of classes) if (!useGui.getState().personas[c]) void personaImage(c);
  }, [classes]);

  // Esc closes the off-deck overflow panel (a11y/T-18) — the panel surfaces an
  // "esc ✕" affordance, so honor the key too (matches ConfirmModal's handler).
  useEffect(() => {
    if (!overflowOpen) return;
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") setOverflowOpen(false); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [overflowOpen]);

  if (roster.length === 0) {
    return (
      <div className="deck" data-testid="deck-empty">
        <div className="ec">
          <div className="plus" aria-hidden="true">+</div>
          <div className="et">NO UNITS DEPLOYED</div>
          <button type="button" className="es" onClick={() => setDeckMode("compose")}>
            Compose a squad →
          </button>
        </div>
      </div>
    );
  }

  const { shown, hidden } = layout(roster, gridSize);

  return (
    <>
      <div className="control">
        <div className="ctitle"><span className="em" aria-hidden="true">▦</span><b>HANGAR DECK</b></div>
        <div className="gridsel">
          <span className="gl">BAYS</span>
          <div className="opts" role="group" aria-label="Grid size">
            {SIZES.map((s) => (
              <button key={s} type="button" aria-pressed={gridSize === s} onClick={() => onGridSize(s)}>{s}</button>
            ))}
          </div>
        </div>
        {control /* Task 9 docks the <MissionControlBar/> here (herd-wide orders) */}
      </div>

      <div className="deck">
        <div className="baygrid" style={{ gridTemplateColumns: `repeat(${COLS[gridSize]}, 1fr)` }}>
          {shown.map((c, i) => (
            <BayCard key={c.id} card={c} bay={i + 1}>{renderRail?.(c)}</BayCard>
          ))}
          {hidden.length > 0 ? (
            <button type="button" className="bay overflow" data-testid="off-deck"
              aria-label={`${hidden.length} units off-deck — show all`} onClick={() => setOverflowOpen(true)}>
              <div className="ofc">
                <div className="ofn">+{hidden.length}</div>
                <div className="oft">UNITS OFF-DECK</div>
                <div className="ofs">
                  {[["down", "DOWN"], ["holding", "HOLDING"], ["deployed", "DEPLOYED"]]
                    .map(([lbl, st]) => [lbl, hidden.filter((h) => h.state === st).length] as const)
                    .filter(([, n]) => n > 0)
                    .map(([lbl, n]) => `${n} ${lbl}`)
                    .join(" · ")}
                </div>
                <div className="ofhint">show all →</div>
              </div>
            </button>
          ) : (
            <button type="button" className="bay empty" data-testid="open-bay"
              aria-label="Open bay — compose a new unit" onClick={() => setDeckMode("compose")}>
              <div className="ec"><div className="plus" aria-hidden="true">+</div>
                <div className="et">OPEN BAY</div><div className="es">deploy a unit</div></div>
            </button>
          )}
        </div>
      </div>

      {overflowOpen && (
        <div className="modalscrim on" onClick={() => setOverflowOpen(false)}>
          <div className="overflow-panel" data-testid="overflow-list" role="dialog" aria-label="Off-deck units"
            onClick={(e) => e.stopPropagation()}>
            <h4>OFF-DECK UNITS <button type="button" onClick={() => setOverflowOpen(false)}>esc ✕</button></h4>
            <div className="overflow-scroll">
              {hidden.map((h) => (
                <div key={h.id} className="overflow-unit" data-testid={`overflow-unit-${h.id}`}>
                  <span className="emblem">{h.emblem}</span>
                  <span className="nm">{h.id}</span>
                  <span className={`stpill ${h.state === "DOWN" ? "sp-down" : h.state === "HOLDING" ? "sp-hold" : "sp-dep"}`}>{h.state}</span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </>
  );
}
