// The ARMORY `.equip-grid` EQUIPPED BUILD section + the ULTIMATE·DOCTRINE card.
// Three slots — RUNTIME (◆ launch engine), MODEL (rarity `data-tier` gauge with
// the tier star/◈/✧ icon + APEX/ELITE/SCOUT pips), and DOCTRINE·Ultimate (⚡ + the
// role ult-verb) — over the `.ultcard` doctrine text. Ports arena-blend.html's
// `.equip-grid` / `.ultcard` markup + class names and `buildArmory` wiring.

import type { LoadoutDto } from "../types";
import { displayRuntime } from "../lib/loadout";

/** Role → ultimate verb, mirroring arena-blend.html `ultVerb`. */
function ultVerb(cls: string): string {
  switch (cls) {
    case "orchestrator":
      return "INTEGRATE";
    case "reviewer":
      return "ADJUDICATE";
    case "researcher":
      return "VERIFY";
    case "coder":
      return "COMMIT";
    default:
      return "EXECUTE";
  }
}

/** Tier glyph, mirroring arena-blend.html's `tier.label` icon ternary. */
function tierIcon(tier: string): string {
  if (tier === "APEX") return "★";
  if (tier === "ELITE") return "◈";
  return "✧";
}

export default function EquippedBuild({
  loadout,
  agentId,
}: {
  loadout: LoadoutDto;
  agentId: string;
}) {
  const tier = loadout.model_tier;

  return (
    <div className="sec reveal-stagger" style={{ "--i": 0 } as React.CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Equipped Build</span>
        <span className="line" />
        <span className="idx">{agentId}</span>
      </div>
      <div className="equip-grid">
        <div className="eslot" style={{ "--i": 0 } as React.CSSProperties}>
          <span className="kb">01</span>
          <div className="ek">Runtime · Weapon</div>
          <div className="eicon">◆</div>
          <div className="ev">{displayRuntime(loadout)}</div>
          <div className="es">launch engine</div>
        </div>
        <div
          className="eslot rare"
          data-tier={tier}
          style={{ "--i": 1 } as React.CSSProperties}
        >
          <span className="kb">02</span>
          <div className="ek">Model · Tier</div>
          <div className="eicon">{tierIcon(tier)}</div>
          <div className="ev">{loadout.model ?? "—"}</div>
          <div className="es">
            <span className="tt">{tier}</span> · {loadout.tier_sub}
          </div>
          <div className="pips">
            {[0, 1, 2].map((i) => (
              <i key={i} className={i < loadout.tier_pips ? "on" : undefined} />
            ))}
          </div>
        </div>
        <div className="eslot ult" style={{ "--i": 2 } as React.CSSProperties}>
          <span className="kb">R</span>
          <div className="ek">Doctrine · Ultimate</div>
          <div className="eicon">⚡</div>
          <div className="ev">{ultVerb(loadout.class)}</div>
          <div className="es">role directive</div>
        </div>
      </div>
      <div className="ultcard">
        <div className="ut">⚡ Ultimate — Doctrine</div>
        <div className="ud">{loadout.doctrine}</div>
      </div>
    </div>
  );
}
