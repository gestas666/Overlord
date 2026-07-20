// One live unit in the Command-mode hangar (spec DECK-F02). Markup/CSS ported
// verbatim from gui/design/deck.html's bayCard(), but EVERY value binds to the
// real AgentCard DTO — persona from the store cache, signature color from
// `card.color`, model tier from arena.loadouts[class].model_tier (data honesty,
// DECK-N03). The action rail is injected as children (Task 8) so this stays a
// pure presenter. Text fields truncate/ellipsize per the ported .nm/.task/.branch
// rules (DECK-N05). `data-testid="bay-<id>"`.
import type { CSSProperties, ReactNode } from "react";
import { useGui } from "../store";
import type { AgentCard } from "../types";

function statepillCls(state: string): string {
  return state === "DEPLOYED" ? "sp-dep" : state === "HOLDING" ? "sp-hold" : "sp-down";
}

export default function BayCard({ card, bay, children }: { card: AgentCard; bay: number; children?: ReactNode }) {
  const persona = useGui((s) => s.personas[card.class]);
  const tier = useGui((s) => s.arena?.loadouts.find((l) => l.class === card.class)?.model_tier ?? "");
  const hold = card.state === "HOLDING";
  const down = card.state === "DOWN";
  const taskTxt = card.task ? card.task.title : down ? "offline" : "idle — awaiting task";

  return (
    <article
      className={"bay" + (hold ? " hold" : "") + (down ? " down" : "")}
      data-testid={`bay-${card.id}`}
      data-id={card.id}
      style={{ "--nc": card.color } as CSSProperties}
      tabIndex={0}
    >
      <div className="ph" aria-hidden="true">{card.emblem}</div>
      <div className="art" style={persona ? { backgroundImage: `url('${persona}')` } : undefined} />
      <div className="scrim" />
      {!down && <div className="thrust" />}
      <div className="rim" />
      <div className="baytag">BAY {String(bay).padStart(2, "0")}</div>
      <div className="emblem">{card.emblem}</div>
      <div className={`stpill ${statepillCls(card.state)}`}><span className="sd" />{card.state}</div>
      {card.unread > 0 && <div className="pip" title={`${card.unread} unread`}>{card.unread}</div>}
      <div className="info">
        {/* name truncates: ported .bay .nm keeps it one line; the id span carries a
            title so a long id stays recoverable on hover (DECK-N05/T-17) */}
        <div className="nm"><span className="nmid" title={card.id}>{card.id}</span><span className="lv">LV {card.level}</span></div>
        {/* tier via data-tier (CSS ::before) — several cards share APEX, avoids getByText collisions (CardGrid pattern) */}
        <div className="role">{card.class} <span className="tier" data-tier={tier} /></div>
        <div className={`task${card.task ? "" : " idle"}`} title={taskTxt}>
          {card.task ? <span className="tg">▸</span> : null}
          <span className="tt">{taskTxt}</span>
        </div>
        <div className="branch" title={card.branch ?? ""}>⑂ {card.branch ?? "—"}</div>
        <div className="xp"><i style={{ width: `${card.xp_pct}%` }} /></div>
      </div>
      {children /* <ActionRail/> in Task 8 */}
    </article>
  );
}
