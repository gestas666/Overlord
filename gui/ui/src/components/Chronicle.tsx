// The `.scroller` Chronicle — the event kill-feed from the store's ring buffer,
// newest-first. Each `.logrow`: the `.who` (agent color + emblem resolved from
// the roster), the `.verb {color_class}` + `.detail`, and the relative `.ago`.
// Ports the mockup's `buildChron` markup + class names. Stream-in stagger is
// applied via animationDelay only when motion is allowed.

import { useGui } from "../store";
import { reduceMotion } from "../lib/motion";

export default function Chronicle() {
  const feed = useGui((s) => s.feed);
  const roster = useGui((s) => s.arena?.roster ?? []);

  const byId = new Map(roster.map((r) => [r.id, r]));
  const rows = [...feed].reverse(); // newest-first

  return (
    <div className="scroller" id="chron">
      {rows.map((l, i) => {
        const agent = l.agent ? byId.get(l.agent) : undefined;
        const color = agent?.color ?? "#94a3b8";
        const emb = agent?.emblem ?? "";
        return (
          <div
            className="logrow"
            key={l.id}
            style={reduceMotion ? undefined : { animationDelay: `${i * 45}ms` }}
          >
            <span className="who" style={{ color }}>
              <span className="e">{emb}</span>
              {l.agent}
            </span>
            <span className="lgbody">
              <span className={`verb ${l.color_class}`}>{l.verb}</span>
              <span className="detail">{l.detail}</span>
            </span>
            <span className="ago">{l.ago}</span>
          </div>
        );
      })}
    </div>
  );
}
