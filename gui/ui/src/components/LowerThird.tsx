// The STRIKE lower-third: class emblem, the `CLASS · id — LV n` eyebrow with its
// hairline rule, the massive condensed hero name, the DEPLOYED/HOLDING/DOWN state
// pill and the `SEEN … · N MISSIONS · TIER` line, plus the branch line. Ports the
// mockup's `#lower` markup + `selectHero` text derivation. The honest level/tier
// come from the derived roster + loadout (NOT the mockup's illustrative LV 12).
//
// The name renders as a single text node (not per-character `.ch` spans) so it
// stays a matchable accessible label; the theme's h1 reveal still animates it.

import { useGui } from "../store";

export default function LowerThird() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);

  const agent = arena?.roster.find((a) => a.id === selected);
  if (!arena || !agent) return null;

  const loadout = arena.loadouts.find((l) => l.class === agent.class);
  const tier = loadout?.model_tier ?? "—";

  const eyebrow =
    agent.class === agent.id
      ? agent.class.toUpperCase()
      : `${agent.class} · ${agent.id}`.toUpperCase();

  return (
    <div className="lower" id="lower">
      <div className="l3-emb">{agent.emblem}</div>
      <div className="l3-eyebrow">
        <span className="l3-cls">{eyebrow}</span>
        <span className="l3-rule" />
        <span className="l3-lv">LV {agent.level}</span>
      </div>
      <h1 id="stgName">{agent.name.toUpperCase()}</h1>
      <div className="l3-status">
        <span className={`statepill st-${agent.state}`}>
          <span className="d" />
          {agent.state}
        </span>
        <span className="seenline">
          SEEN <b>{agent.seen_ago}</b> AGO · {agent.missions}{" "}
          {agent.mission_unit.toUpperCase()} · {tier} TIER
        </span>
      </div>
      <div className="branchline">⌥ {agent.branch ?? "—"}</div>
    </div>
  );
}
