// The `.rail` — the herd roster, grouped into COMMAND / OPERATIVES / RECON with
// an `.rgroup` overline before each group (groups in first-appearance order,
// roster order preserved within each). One <HeroCard> per agent. Persona images
// are fetched once per unique class into the store cache (mirroring the mockup's
// per-class IMG map); cards fall back to their emblem tile until an image lands.
// Selecting a hero updates the shared store — the stage, loadout preview and the
// armory all read the same `selected`.

import { Fragment, useEffect } from "react";
import { useGui } from "../store";
import { personaImage, setSelectedHero } from "../api";
import HeroCard from "./HeroCard";

export default function RosterRail() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const personas = useGui((s) => s.personas);
  const selectHero = useGui((s) => s.selectHero);
  const setView = useGui((s) => s.setView);

  // Warm the persona cache: one fetch per unique class not already cached.
  useEffect(() => {
    const st = useGui.getState();
    const classes = Array.from(new Set((st.arena?.roster ?? []).map((r) => r.class)));
    for (const cls of classes) {
      if (!st.personas[cls]) void personaImage(cls);
    }
  }, [arena]);

  if (!arena) return null;
  const roster = arena.roster;

  const groups: string[] = [];
  for (const r of roster) if (!groups.includes(r.group)) groups.push(r.group);

  const handleSelect = (id: string, toArmory: boolean) => {
    selectHero(id);
    setSelectedHero(id);
    if (toArmory) setView("armory");
  };

  let index = 0;
  return (
    <aside
      className="rail"
      id="rail"
      role="listbox"
      aria-label="Roster — the herd"
      tabIndex={0}
    >
      {groups.map((g) => (
        <Fragment key={g}>
          <div className="rgroup">
            <span className="overline">{g}</span>
            <span className="line" />
          </div>
          {roster
            .filter((r) => r.group === g)
            .map((r) => (
              <HeroCard
                key={r.id}
                agent={r}
                image={personas[r.class] ?? null}
                current={r.id === selected}
                index={index++}
                onSelect={handleSelect}
              />
            ))}
        </Fragment>
      ))}
    </aside>
  );
}
