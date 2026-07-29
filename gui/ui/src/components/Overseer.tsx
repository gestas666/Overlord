// The supervisor, rendered as the arena's overseer rather than as a crew bay.
//
// `drover up` registers the supervisor as an agent row so it can act (publish
// the goal, nudge silent agents, break loops, prod momentum, reclaim leases) —
// but it is NOT a crew member and showing it as one was wrong in three ways
// measured during the E2E-01 run:
//
//   · it ran no AI runtime at all — `drover agents` tags every crew member with
//     its runtime (`[claude]`) and the supervisor with nothing, because it
//     spends no tokens and reasons about nothing;
//   · it never claims a task, so the bay card's "idle — awaiting task" was
//     true forever and told the operator nothing;
//   · bay order is `ORDER BY joined_at`, so the one unit the operator never
//     composed kept winning the race for BAY 01.
//
// It is present by default in every herd — you do not pick it — so it belongs
// in the arena's chrome, watching over the crew, not in the grid beside them.
import { useEffect } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";
import type { AgentCard } from "../types";

/** The role name the supervisor registers under (`drover up`). */
export const OVERSEER_CLASS = "drover";

// The split itself lives in `dto.rs:build_arena_dto`, which partitions the
// supervisor out of `roster` into `ArenaDto.overseer`. It was briefly a
// client-side `splitOverseer` here, and that was the weaker half of the idea: a
// filter in one view leaves every other consumer — the HUD flow-graph, the
// roster rail, the engine roster — still holding a roster with the supervisor
// in it, and the first one that forgets to filter puts it back among the crew.
// This const is what the two sides agree on, checked by `overseer.test.tsx`.

export default function Overseer({ card, watching }: {
  card: AgentCard;
  watching: number;
}) {
  const art = useGui((s) => s.personas[card.class]);

  // Same fetch-on-demand pattern as the roster rail; render never blocks on it.
  useEffect(() => {
    if (!art) void personaImage(card.class);
  }, [art, card.class]);

  // DOWN is the only supervisor state an operator must act on: with the
  // supervisor gone nothing nudges, nothing reclaims, and the herd can stall
  // in silence — which is the exact property v0.19.0 exists to prevent.
  const down = card.state === "DOWN";

  return (
    <aside
      className={`overseer${down ? " down" : ""}`}
      data-testid="overseer"
      aria-label="Overseer — the supervisor"
    >
      <div className="overseer-art">
        {art ? (
          <img src={art} alt="" aria-hidden="true" />
        ) : (
          <div className="overseer-art-fallback" aria-hidden="true" />
        )}
      </div>
      <div className="overseer-meta">
        <span className="overseer-kicker">OVERSEER</span>
        <span className="overseer-name">{card.name}</span>
        <span className="overseer-state">
          {down
            ? "down — nothing is watching the herd"
            : `watching ${watching} ${watching === 1 ? "unit" : "units"}`}
        </span>
        <span className="overseer-note">
          nudges · loop-break · momentum · lease reclaim
        </span>
      </div>
    </aside>
  );
}
