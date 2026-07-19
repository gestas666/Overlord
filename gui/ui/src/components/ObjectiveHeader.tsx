// The `.sub` bar — OBJECTIVE chip + goal text, the match-progress meter
// (`done/total`, width animated on mount), the five count chips (queued /
// claimed / review / done / cancelled — cancelled ALWAYS its own chip, never
// folded into done), and the OPS TEMPO meter. Ports the mockup sub-bar markup +
// class names verbatim so the ported theme.css styles it identically.

import { useEffect, useRef } from "react";
import { useGui } from "../store";
import { reduceMotion } from "../lib/motion";
import OpsTempo from "./OpsTempo";

export default function ObjectiveHeader() {
  const objective = useGui((s) => s.arena?.objective);
  const barRef = useRef<HTMLElement>(null);

  const done = objective?.done ?? 0;
  const total = objective?.total ?? 0;
  const pct = total > 0 ? (done / total) * 100 : 0;

  useEffect(() => {
    const bar = barRef.current;
    if (!bar) return;
    const paint = () => {
      bar.style.width = `${pct}%`;
    };
    if (reduceMotion) paint();
    else requestAnimationFrame(paint);
  }, [pct]);

  if (!objective) return null;
  const c = objective.counts;

  return (
    <div className="sub">
      <div className="obj">
        <span className="mode">OBJECTIVE</span>
        <span className="otitle">{objective.text ?? "—"}</span>
      </div>

      <div className="progress" title={`${done} of ${total} missions complete`}>
        <span className="overline" style={{ color: "var(--faint)" }}>
          Progress
        </span>
        <div className="bar">
          <i ref={barRef} style={{ width: 0 }} />
        </div>
        <span className="pct mono">
          {done}/{total}
        </span>
      </div>

      <div className="counts" aria-label="task counts">
        <span className="cchip q">
          <span className="n">{c.queued}</span>
          <span className="l">Queued</span>
        </span>
        <span className="cchip c">
          <span className="n">{c.claimed}</span>
          <span className="l">Claimed</span>
        </span>
        <span className="cchip r">
          <span className="n">{c.review}</span>
          <span className="l">Review</span>
        </span>
        <span className="cchip d">
          <span className="n">{c.done}</span>
          <span className="l">Done</span>
        </span>
        <span className="cchip x">
          <span className="n">{c.cancelled}</span>
          <span className="l">Cancelled</span>
        </span>
      </div>

      <OpsTempo />
    </div>
  );
}
