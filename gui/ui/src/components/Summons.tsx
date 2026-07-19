// The ARMORY `.inv-grid` SUMMONS · Subagents section — one `.inv-cell summon`
// per bound subagent (✦ + name + "Summon · Ready"), or a dashed `.inv-empty`
// ghost slot when the class binds none. Ports arena-blend.html's `.inv-grid`
// markup + class names and `buildArmory`'s `summCells` wiring verbatim.

import type { LoadoutDto } from "../types";

export default function Summons({ loadout }: { loadout: LoadoutDto }) {
  const summons = loadout.subagents;

  return (
    <div className="sec reveal-stagger" style={{ "--i": 3 } as React.CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Summons · Subagents</span>
        <span className="line" />
        <span className="idx">{summons.length}</span>
      </div>
      <div className="inv-grid">
        {summons.length ? (
          summons.map((s) => (
            <div className="inv-cell summon" key={s}>
              <span className="ii">✦</span>
              <div>
                <div className="in">{s}</div>
                <div className="is">Summon · Ready</div>
              </div>
            </div>
          ))
        ) : (
          <div className="inv-empty">＋ no summons bound</div>
        )}
      </div>
    </div>
  );
}
