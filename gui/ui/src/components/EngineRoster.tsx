// The ARMORY `.engines` ENGINE ROSTER · Launchable Runtimes section — a chip per
// known engine (`arena.engines.known`), lit (`.on`) where the engine is the
// class runtime or is installed on this host (`engines.installed`). Ports
// arena-blend.html's `.engines` markup + class names and `buildArmory`'s
// `engineChips` wiring (over live engine data, not the mockup's literal list).

import type { EngineRoster as EngineRosterDto, LoadoutDto } from "../types";

export default function EngineRoster({
  engines,
  loadout,
}: {
  engines: EngineRosterDto;
  loadout: LoadoutDto;
}) {
  // No invented default: the DTO's runtime may be null. A chip lights when it is
  // the class runtime OR is installed on this host (spec: claude/installed lit).
  const runtime = loadout.runtime;

  return (
    <div className="sec reveal-stagger" style={{ "--i": 5 } as React.CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Engine Roster · Launchable Runtimes</span>
        <span className="line" />
        <span className="idx">{engines.known.length}</span>
      </div>
      <div className="engines">
        {engines.known.map((e) => {
          const on = e === runtime || engines.installed.includes(e);
          return (
            <span className={"eng" + (on ? " on" : "")} key={e}>
              {e}
            </span>
          );
        })}
      </div>
    </div>
  );
}
