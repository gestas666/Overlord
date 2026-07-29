// One `.rcard` in the roster rail — a persona portrait crop (from the store
// cache, `object-position` per class mirroring arena-blend.html IMG.pos) with an
// emblem fallback, name, agent id, LV + xp bar, state pill and unread pip. Ports
// the mockup's `buildRail` card markup + class names verbatim. Click selects the
// hero; double-click also jumps to the armory.

import type { CSSProperties } from "react";
import type { AgentCard } from "../types";
import { portraitPos } from "../lib/portrait";


export default function HeroCard({
  agent,
  image,
  current,
  index,
  onSelect,
}: {
  agent: AgentCard;
  image: string | null;
  current: boolean;
  index: number;
  onSelect: (id: string, toArmory: boolean) => void;
}) {
  const pos = portraitPos(agent.class);
  const style = { "--rc": agent.color, "--i": index } as CSSProperties;

  return (
    <button
      type="button"
      className={"rcard" + (agent.state === "DOWN" ? " down" : "")}
      role="option"
      aria-current={current ? "true" : undefined}
      aria-label={`${agent.name} — ${agent.class}, level ${agent.level}, ${agent.state}`}
      data-id={agent.id}
      style={style}
      onClick={() => onSelect(agent.id, false)}
      onDoubleClick={() => onSelect(agent.id, true)}
    >
      <div className="rport">
        {image ? <img src={image} alt="" style={{ objectPosition: pos }} /> : null}
        <span className="remb">{agent.emblem}</span>
      </div>
      <div className="rmeta">
        <div className="rname">{agent.name}</div>
        <div className="rclass">{agent.id}</div>
        <div className="rline">
          <span className="rlvl">LV {agent.level}</span>
          <span className="rxp">
            <i data-xp={agent.xp_pct} style={{ width: `${agent.xp_pct}%` }} />
          </span>
        </div>
      </div>
      <span className={`rstate st-${agent.state}`}>
        <span className="sd" />
        {agent.state}
      </span>
      {agent.unread > 0 ? <span className="rpip">{agent.unread}</span> : null}
    </button>
  );
}
