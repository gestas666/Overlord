// The `.intel` loadout preview for the selected hero's class build (looked up in
// `arena.loadouts` by class). ENGINE (runtime) + MODEL tier slot with rarity
// (`data-tier`, tier pips), doctrine, perk / gear / summon chips (gear carries
// the mockup's GEAR_ICON glyphs), and the CTA row (Open Armory ▸ + ↻ cycle-hero).
// Ports the mockup's `#intel` markup + `selectHero` intel wiring verbatim.

import { useGui } from "../store";
import { setSelectedHero } from "../api";
import { displayRuntime } from "../lib/loadout";

/** Gear glyphs, mirroring arena-blend.html GEAR_ICON. */
const GEAR_ICON: Record<string, string> = {
  socraticode: "⌘",
  "lean-ctx": "⧉",
  exa: "⌕",
  context7: "⛃",
  "parallel-search": "⇉",
};

export default function LoadoutPreview() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const selectHero = useGui((s) => s.selectHero);
  const setView = useGui((s) => s.setView);

  const agent = arena?.roster.find((a) => a.id === selected);
  const loadout = agent && arena?.loadouts.find((l) => l.class === agent.class);
  if (!arena || !agent || !loadout) return null;

  const tier = loadout.model_tier;

  const cycleHero = () => {
    const roster = arena.roster;
    const idx = roster.findIndex((r) => r.id === selected);
    const next = roster[(idx + 1) % roster.length];
    if (next) {
      selectHero(next.id);
      setSelectedHero(next.id);
    }
  };

  return (
    <div className="intel">
      <div className="panelhead">
        <span className="h bracket">Loadout Preview</span>
        <span className="line" />
        <span className="idx" id="intelId">
          {agent.id}
        </span>
      </div>
      <div className="build-row">
        <div className="slot">
          <div className="corner mono">ENGINE</div>
          <div className="sk">Runtime</div>
          <div className="sv">
            <span className="gi">◆</span>
            <span id="ipRuntime">{displayRuntime(loadout)}</span>
          </div>
        </div>
        <div className="slot tier" id="ipTier" data-tier={tier}>
          <div className="sk">Model Tier</div>
          <div className="sv">
            <span id="ipModel">{loadout.model ?? "—"}</span>{" "}
            <span className="tierbadge" id="ipTierBadge">
              {tier}
            </span>
          </div>
          <div className="pips" id="ipPips">
            {[0, 1, 2].map((i) => (
              <i key={i} className={i < loadout.tier_pips ? "on" : undefined} />
            ))}
          </div>
        </div>
      </div>
      <div className="doct" id="ipDoctrine">
        {loadout.doctrine}
      </div>
      <div className="chips" id="ipPerks">
        {loadout.perks.length ? (
          loadout.perks.map((p) => (
            <span className="chip" key={p}>
              <span className="di">◈</span>
              {p}
            </span>
          ))
        ) : (
          <span className="chip" style={{ opacity: 0.5 }}>
            — none —
          </span>
        )}
      </div>
      <div className="chips" id="ipGear">
        {loadout.gear.length ? (
          loadout.gear.map((g) => (
            <span className="chip gear" key={g}>
              <span className="di">{GEAR_ICON[g] ?? "▣"}</span>
              {g}
            </span>
          ))
        ) : (
          <span className="chip" style={{ opacity: 0.5 }}>
            — no gear —
          </span>
        )}
      </div>
      <div className="chips" id="ipSummons">
        {loadout.subagents.length ? (
          loadout.subagents.map((s) => (
            <span className="chip summon" key={s}>
              <span className="di">✦</span>
              {s}
            </span>
          ))
        ) : (
          <span className="chip" style={{ opacity: 0.5 }}>
            — no summons —
          </span>
        )}
      </div>
      <div className="cta">
        <button className="btn" id="openArmory" type="button" onClick={() => setView("armory")}>
          Open Armory ▸<span className="k">INSPECT LOADOUT · [⏎]</span>
        </button>
        <button
          className="btn ghost"
          id="cycleHero"
          type="button"
          title="Next hero"
          aria-label="Next hero"
          onClick={cycleHero}
        >
          ↻
        </button>
      </div>
    </div>
  );
}
