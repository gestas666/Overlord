// The HUD deep AGENT INSPECTOR (spec P3b Task 10). Markup/CSS ported verbatim
// from `gui/design/hud-flow.html`'s `renderInspector`, but EVERY value binds to
// the real DTO — the selected `AgentCard` (+ its `task`/`comms`/`branch`), the
// matching `LoadoutDto` (tier/runtime/model/gear/summons/doctrine) and the live
// `feed` client-filtered to this agent (recent activity). Nothing is hardcoded
// from the mockup sample (data honesty, spec HUD-N05/D11). The panel flips to
// `data-mode="agent"` and renders this on select; `Esc`/close returns to
// overview.

import { type CSSProperties } from "react";
import { useGui } from "../store";
import type { AgentCard, FeedItem, LoadoutDto } from "../types";

/** Mockup's statepill class by lifecycle state. */
function statepillCls(state: string): string {
  return state === "DEPLOYED" ? "sp-dep" : state === "HOLDING" ? "sp-hold" : "sp-down";
}

/** Mockup's task-status → swatch hex (`statusHex`). */
function statusHex(s: string): string {
  const map: Record<string, string> = {
    claimed: "#22d3ee",
    review: "#e879f9",
    queued: "#64748b",
    done: "#4ade80",
    integrating: "#f59e0b",
    idle: "#64748b",
    down: "#72839a",
  };
  return map[s] ?? "#64748b";
}

/** Lease bar fill color by remaining fraction (mockup thresholds). */
function leaseColor(pct: number): string {
  return pct < 0.2 ? "var(--danger)" : pct < 0.4 ? "var(--warn)" : "var(--ok)";
}

export default function AgentInspector({
  card,
  loadout,
  activity,
  onClose,
}: {
  card: AgentCard;
  loadout: LoadoutDto | undefined;
  activity: FeedItem[];
  onClose: () => void;
}) {
  const persona = useGui((s) => s.personas[card.class]);
  const tier = loadout?.model_tier ?? "";
  const runtimeModel = [loadout?.runtime, loadout?.model].filter(Boolean).join(" · ");
  const gear = loadout?.gear ?? [];
  const summons = loadout?.subagents ?? [];
  const doctrine = loadout?.doctrine;
  const lease = card.task?.lease_pct ?? null;

  return (
    <div className="insp" style={{ "--nc": card.color } as CSSProperties}>
      <div className="ihead">
        <img className="iav" src={persona || undefined} alt={card.id} />
        <div className="who">
          <span className="n">{card.id}</span>
          <span className="cls">
            <span className="em">{card.emblem}</span> {card.class} · {card.group}
          </span>
          <span className={`statepill2 ${statepillCls(card.state)}`}>
            <span className="sd" />
            {card.state}
          </span>
        </div>
        <span className="iclose" onClick={onClose}>
          esc ✕
        </span>
      </div>

      <div className="irow">
        <span className="k">Current task</span>
        {card.task ? (
          <>
            <div className="taskline">
              <span className="tt">{card.task.title}</span>
              <span className="tid">{card.task.id}</span>
              <span className="stpill" style={{ background: statusHex(card.task.status) }}>
                {card.task.status}
              </span>
            </div>
            {lease != null ? (
              <>
                <div className="lease">
                  <i style={{ width: `${Math.round(lease * 100)}%`, background: leaseColor(lease) }} />
                </div>
                <span className="leaselbl">lease {Math.round(lease * 100)}%</span>
              </>
            ) : null}
          </>
        ) : (
          <div className="taskline">
            <span className="tt" style={{ color: "var(--dim)" }}>
              {card.state === "DOWN" ? "Offline — no active task" : "Idle — awaiting assignment"}
            </span>
          </div>
        )}
      </div>

      <div className="irow">
        <span className="k">Loadout</span>
        <div className="chips">
          <span className={`tierbadge tier-${tier}`}>{tier}</span>
          {runtimeModel ? (
            <span className="chip">
              <span className="di">◆</span>
              {runtimeModel}
            </span>
          ) : null}
          {card.branch ? (
            <span className="chip">
              <span className="di">⑂</span>
              {card.branch}
            </span>
          ) : null}
        </div>
        <div className="chips">
          <span className="k" style={{ width: "34px" }}>
            Gear
          </span>
          {gear.length ? (
            gear.map((g) => (
              <span className="chip gear" key={g}>
                <span className="di">▪</span>
                {g}
              </span>
            ))
          ) : (
            <span className="chip" style={{ opacity: 0.5 }}>
              none
            </span>
          )}
        </div>
        <div className="chips">
          <span className="k" style={{ width: "34px" }}>
            Summons
          </span>
          {summons.length ? (
            summons.map((s) => (
              <span className="chip summon" key={s}>
                <span className="di">✦</span>
                {s}
              </span>
            ))
          ) : (
            <span className="chip" style={{ opacity: 0.5 }}>
              none
            </span>
          )}
        </div>
        {doctrine ? <div className="doctrine">“{doctrine}”</div> : null}
      </div>

      <div className="irow">
        <span className="k">Recent comms</span>
        {card.comms.length ? (
          card.comms.map((c, i) => (
            <div className={`comm ${c.dir}`} key={`${c.dir}-${c.peer}-${i}`}>
              <span className="ar">{c.dir === "out" ? "▲" : "▼"}</span>
              <span className="cx">
                {c.peer} · {c.text}
              </span>
            </div>
          ))
        ) : (
          <div className="comm">
            <span className="cx" style={{ color: "var(--dim)" }}>
              no recent comms
            </span>
          </div>
        )}
      </div>

      <div className="irow">
        <span className="k">Stats</span>
        <div className="statgrid">
          <div className="stat">
            <span className="sl">Level</span>
            <span className="sv">
              <b>{card.level}</b> · {card.xp_pct}%
            </span>
          </div>
          <div className="stat">
            <span className="sl">{card.mission_unit}</span>
            <span className="sv">{card.missions}</span>
          </div>
          <div className="stat">
            <span className="sl">Contribution</span>
            <span className="sv">{card.contribution_pct}%</span>
          </div>
        </div>
      </div>

      <div className="irow">
        <span className="k">Recent activity</span>
        <div className="mini">
          {activity.map((a) => (
            <div className="m" key={a.id}>
              <span className="mt">{a.ago}</span>
              <span className="mv">
                <span className={`vb ${a.color_class}`}>{a.verb}</span> {a.detail}
              </span>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
