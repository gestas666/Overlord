// The ARMORY `.xpblock` — the class LEVEL plate + the "MISSIONS FEED THE LEVEL"
// XP-to-next track. The level / missions / xp derive from the selected hero's
// CLASS loadout (the honest class-aggregate: Σ class missions → derived level),
// NOT the mockup's illustrative LV 12. Ports arena-blend.html's `.xpblock`
// markup + class names verbatim (the 5-node segmented `.xpbar`, the `.xptrail`).

import type { LoadoutDto } from "../types";

export default function LevelPlate({
  loadout,
  missionUnit,
}: {
  loadout: LoadoutDto;
  missionUnit: string;
}) {
  const { level, missions, xp_pct } = loadout;

  return (
    <div className="xpblock" role="group" aria-label="Level and experience">
      <div className="lvlplate">
        <span className="lk">LEVEL</span>
        <span className="ln">{level}</span>
      </div>
      <div className="xpmeta">
        <div className="top">
          <span className="m">
            {missions} <small>{missionUnit} complete</small>
          </span>
          <span className="nx">
            {xp_pct}% → LVL {level + 1}
          </span>
        </div>
        <div className="xpbar">
          <i data-xp={xp_pct} style={{ width: `${xp_pct}%` }} />
          <div className="nodes">
            <i />
            <i />
            <i />
            <i />
            <i />
          </div>
        </div>
        <div className="xptrail">
          <span>LVL {level}</span>
          <span>MISSIONS FEED THE LEVEL</span>
          <span>LVL {level + 1}</span>
        </div>
      </div>
    </div>
  );
}
