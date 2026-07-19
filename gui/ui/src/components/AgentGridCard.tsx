// A single portrait persona card in the HUD squad grid (spec P3b Task 6).
// Markup/CSS ported verbatim from `gui/design/hud-flow.html`'s card template,
// but EVERY value is bound to the real `AgentCard` DTO — no hardcoded mockup
// samples (data honesty, spec D11). Persona art is read from the store's cached
// `personas` map (async/Tauri-only in prod); render never blocks on it.

import { useContext, type CSSProperties } from "react";
import { useGui } from "../store";
import { FlashCtx } from "../views/Hud";
import type { AgentCard } from "../types";

/** Mockup's statepill class by lifecycle state. */
function statepillCls(state: string): string {
  return state === "DEPLOYED" ? "sp-dep" : state === "HOLDING" ? "sp-hold" : "sp-down";
}

export default function AgentGridCard({
  card,
  selected,
  adjacent,
  onSelect,
}: {
  card: AgentCard;
  selected: boolean;
  adjacent: boolean;
  onSelect: () => void;
}) {
  const persona = useGui((s) => s.personas[card.class]);
  const tier = useGui((s) =>
    s.arena?.loadouts.find((l) => l.class === card.class)?.model_tier ?? "",
  );
  // The agent's alert (if any) drives both the `flagged` ring and the badge
  // caption — the reason is honest/DTO-derived, not a static "FLAGGED" literal.
  const alert = useGui((s) => (s.arena?.alerts ?? []).find((a) => a.agent === card.id));
  const flagged = !!alert;

  // A live event burst targeting this card lights it up (`.hit` animates the
  // `.flash` overlay via `--fc`); the color is DTO-derived by FlowTracks.
  const { flash } = useContext(FlashCtx);
  const flashColor = flash && flash.id === card.id ? flash.color : null;

  const cls =
    "card" +
    (card.group === "COMMAND" ? " cmd" : "") +
    (card.state === "DOWN" ? " down" : "") +
    (flagged ? " flagged" : "") +
    (selected ? " sel" : "") +
    (adjacent ? " adj" : "") +
    (flashColor ? " hit" : "");

  const taskTxt = card.task
    ? card.task.title
    : card.state === "DOWN"
      ? "offline"
      : "idle — awaiting task";

  return (
    // The wrapper carries the generic `agent-card` testid (display:contents so
    // it never affects the band's flex layout); the styled `.card` carries the
    // id-specific testid and all state classes.
    <div data-testid="agent-card" style={{ display: "contents" }}>
      <div
        className={cls}
        data-testid={`agent-card-${card.id}`}
        data-id={card.id}
        style={{ "--nc": card.color, ...(flashColor ? { "--fc": flashColor } : {}) } as CSSProperties}
        onClick={onSelect}
      >
        <div
          className="art"
          style={persona ? { backgroundImage: `url('${persona}')` } : undefined}
        />
        <div className="scrim" />
        <div className="rim" />
        <div className="abadge">! {(alert?.kind ?? "flagged").toUpperCase()}</div>
        <div className="top">
          <span className="emblem">{card.emblem}</span>
          <span className={`statepill ${statepillCls(card.state)}`}>
            <span className="sd" />
            {card.state}
          </span>
        </div>
        <div className="lvtag">LV {card.level}</div>
        <div className="body">
          <div className="nm">{card.name}</div>
          {/* Group label via CSS `::before content:attr(data-group)` — see
              CardGrid: the persistent RosterRail already renders each group as a
              plain-text overline, so emitting `card.group` as a text node here
              would multiply the getByText matches. The data-attr keeps it
              visible and DTO-derived without a colliding text node; the tier
              stays real text (it never collides with a squad word). */}
          <div className="sub" data-group={card.group}>
            {/* Tier via CSS `::before content:attr(data-tier)` — see CardGrid's
                group/bandtag pseudo-content pattern: several cards share the same
                APEX/ELITE/SCOUT tier, so emitting it as a text node would
                multiply getByText matches (and collide with the inspector's real
                tier badge). The data-attr keeps it visible + DTO-derived. */}
            <span className="tier" data-tier={tier} />
          </div>
          {/* Task label via CSS `::before content:attr(data-task)` — same
              pseudo-content pattern as group/tier above: the inspector renders
              the very same `card.task.title` as a real text node, so emitting it
              here too would double the getByText match. The data-attr keeps it
              visible + DTO-derived without a colliding text node. */}
          <div className={`task${card.task ? "" : " idle"}`}>
            {card.task ? <span className="tg">▸</span> : null}
            <span className="tt" data-task={taskTxt} />
          </div>
          <div className="xp">
            <i style={{ width: `${card.xp_pct}%` }} />
          </div>
        </div>
        <div className="flash" />
      </div>
    </div>
  );
}
