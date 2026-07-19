// The ARMORY `.stats` COMBAT STATS block — segmented pip bars for the selected
// hero: Missions, Level, XP-to-next (mono track), Reaction (the herd-wide avg
// delivery, honestly labelled), Presence (state-coloured) and Unread Comms. The
// Missions / Level pips scale to the REAL roster maxima (`roster_max_missions` /
// `roster_max_level`) — replacing the mockup's hardcoded 12 / 6 literals so the
// bars stay honest. Ports arena-blend.html's `.stats` markup + class names.

import type { CSSProperties } from "react";
import type { AgentCard } from "../types";

/** Five clip-path pips, `.on` for the first `n` — mirrors `buildArmory`'s pip5. */
function Pips({ n }: { n: number }) {
  return (
    <div className="pips">
      {[0, 1, 2, 3, 4].map((i) => (
        <i key={i} className={i < n ? "on" : undefined} />
      ))}
    </div>
  );
}

const presenceColor = (state: string): string =>
  state === "DEPLOYED"
    ? "var(--ok)"
    : state === "HOLDING"
      ? "var(--warn)"
      : "var(--faint)";

export default function CombatStats({
  agent,
  rosterMaxLevel,
  rosterMaxMissions,
  reactionMs,
}: {
  agent: AgentCard;
  rosterMaxLevel: number;
  rosterMaxMissions: number;
  reactionMs: number | null;
}) {
  // Honest stat pips: scaled to the live roster maxima (never a hardcoded 12/6).
  const msnPips = Math.max(1, Math.round((agent.missions / Math.max(1, rosterMaxMissions)) * 5));
  const lvlPips = Math.max(1, Math.round((agent.level / Math.max(1, rosterMaxLevel)) * 5));
  const presPips = agent.state === "DEPLOYED" ? 5 : agent.state === "HOLDING" ? 2 : 0;
  const unreadPips = agent.unread ? Math.min(5, agent.unread + 1) : 0;

  return (
    <div className="sec reveal-stagger" style={{ "--i": 4 } as CSSProperties}>
      <div className="panelhead">
        <span className="h bracket">Combat Stats</span>
        <span className="line" />
        <span className="idx">{agent.state}</span>
      </div>
      <div className="stats">
        <div className="stat">
          <div className="top">
            <span className="sn">Missions</span>
            <span className="sval">{agent.missions}</span>
          </div>
          <Pips n={msnPips} />
        </div>
        <div className="stat">
          <div className="top">
            <span className="sn">Level</span>
            <span className="sval">
              {agent.level}/{rosterMaxLevel}
            </span>
          </div>
          <Pips n={lvlPips} />
        </div>
        <div className="stat mono-track">
          <div className="top">
            <span className="sn">XP to next</span>
            <span className="sval">{agent.xp_pct}%</span>
          </div>
          <div className="track">
            <i data-xp={agent.xp_pct} style={{ width: `${agent.xp_pct}%` }} />
          </div>
        </div>
        <div className="stat">
          <div className="top">
            <span className="sn">Reaction · avg</span>
            <span className="sval">{reactionMs == null ? "—" : `${Math.round(reactionMs)}ms`}</span>
          </div>
        </div>
        <div className="stat">
          <div className="top">
            <span className="sn">Presence</span>
            <span className="sval" style={{ color: presenceColor(agent.state) }}>
              {agent.state}
            </span>
          </div>
          <Pips n={presPips} />
        </div>
        <div className="stat">
          <div className="top">
            <span className="sn">Unread Comms</span>
            <span className="sval">{agent.unread}</span>
          </div>
          <Pips n={unreadPips} />
        </div>
      </div>
    </div>
  );
}
