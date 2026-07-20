// The ARMORY (ASCENSION character-sheet) view body: the desaturated
// <ArmorySplash> hero splash over a scrolling `.sheet` that stacks the class
// loadout — <LevelPlate> → <EquippedBuild> → <PassiveRunes> → <McpGear> →
// <Summons> → <CombatStats> → <EngineRoster> → the live class-scoped
// <LoadoutEditor> (the shared RE-ARM surface, DECK-F08). Renders
// the SELECTED hero's CLASS: `agent = roster.find(selected)`, `loadout =
// loadouts.find(class === agent.class)`, read from the shared store so ARENA and
// ARMORY track the same selection. Ports arena-blend.html's `#armory` section +
// `buildArmory` markup / class names; stat pips scale to the live roster maxima.

import { useGui } from "../store";
import ArmorySplash from "../components/ArmorySplash";
import LevelPlate from "../components/LevelPlate";
import EquippedBuild from "../components/EquippedBuild";
import PassiveRunes from "../components/PassiveRunes";
import McpGear from "../components/McpGear";
import Summons from "../components/Summons";
import CombatStats from "../components/CombatStats";
import EngineRoster from "../components/EngineRoster";
import LoadoutEditor from "../components/LoadoutEditor";

export default function Armory() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const personas = useGui((s) => s.personas);

  const agent = arena?.roster.find((a) => a.id === selected);
  const loadout = agent && arena?.loadouts.find((l) => l.class === agent.class);
  if (!arena || !agent || !loadout) return null;

  const image = personas[agent.class] ?? null;

  return (
    <>
      <ArmorySplash agent={agent} image={image} />

      <div className="sheet" id="sheet">
        <LevelPlate loadout={loadout} missionUnit={agent.mission_unit} />
        <EquippedBuild loadout={loadout} agentId={agent.id} />
        <PassiveRunes loadout={loadout} />
        <McpGear loadout={loadout} />
        <Summons loadout={loadout} />
        <CombatStats
          agent={agent}
          rosterMaxLevel={arena.roster_max_level}
          rosterMaxMissions={arena.roster_max_missions}
          reactionMs={arena.objective.reaction_ms}
        />
        <EngineRoster engines={arena.engines} loadout={loadout} />
        {/* key={agent.class} forces a remount (and re-seed of the six useState
            initializers) when App's ↑/↓ switches the selected hero to a DIFFERENT
            class while the Armory stays mounted — without it SAVE would persist the
            previous class's build under the new class (silent loadout corruption). */}
        <LoadoutEditor key={agent.class} class={agent.class} scope="class" />
      </div>
    </>
  );
}
