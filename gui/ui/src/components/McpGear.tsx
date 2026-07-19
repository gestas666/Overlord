// The ARMORY `.inv-grid` EQUIPMENT · MCP Gear section — one `.inv-cell gear` per
// equipped MCP (GEAR_ICON glyph + name + "MCP · Equipped"), or an `.inv-empty`
// ghost cell when the class carries no gear. Ports arena-blend.html's `.inv-grid`
// markup + class names and `buildArmory`'s `gearCells` wiring verbatim.

import type { LoadoutDto } from "../types";

/** Gear glyphs, mirroring arena-blend.html GEAR_ICON. */
const GEAR_ICON: Record<string, string> = {
  socraticode: "⌘",
  "lean-ctx": "⧉",
  exa: "⌕",
  context7: "⛃",
  "parallel-search": "⇉",
};

export default function McpGear({ loadout }: { loadout: LoadoutDto }) {
  const gear = loadout.gear;

  return (
    <div className="sec reveal-stagger" style={{ "--i": 2 } as React.CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Equipment · MCP Gear</span>
        <span className="line" />
        <span className="idx">{gear.length}</span>
      </div>
      <div className="inv-grid">
        {gear.length ? (
          gear.map((g) => (
            <div className="inv-cell gear" key={g}>
              <span className="ii">{GEAR_ICON[g] ?? "▣"}</span>
              <div>
                <div className="in">{g}</div>
                <div className="is">MCP · Equipped</div>
              </div>
            </div>
          ))
        ) : (
          <div className="inv-empty">＋ no gear equipped</div>
        )}
      </div>
    </div>
  );
}
