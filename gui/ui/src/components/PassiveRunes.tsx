// The ARMORY `.runes` PASSIVE RUNES · Perks section — one `.rune` per class perk
// (◈ glyph + perk text + a PASSIVE tag). Ports arena-blend.html's `.runes`
// markup + class names and `buildArmory`'s `perkRunes` wiring verbatim.

import type { LoadoutDto } from "../types";

export default function PassiveRunes({ loadout }: { loadout: LoadoutDto }) {
  return (
    <div className="sec reveal-stagger" style={{ "--i": 1 } as React.CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Passive Runes · Perks</span>
        <span className="line" />
        <span className="idx">{loadout.perks.length}</span>
      </div>
      <div className="runes">
        {loadout.perks.map((p) => (
          <div className="rune" key={p}>
            <span className="glyph">◈</span>
            <span className="rt">{p}</span>
            <span className="rp">PASSIVE</span>
          </div>
        ))}
      </div>
    </div>
  );
}
