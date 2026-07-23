// The `.lanes` objective board from `arena.board` — five lanes queued / claimed /
// review / done / cancelled, each `.obj-node` carrying its assignee. Cancelled is
// rendered as its own muted terminal lane (`— objective cancelled —`), never
// merged into done. Ports the mockup's `buildBoard` markup + class names.

import type { CSSProperties } from "react";
import { useGui } from "../store";

export default function ObjectiveBoard() {
  const board = useGui((s) => s.arena?.board ?? []);

  return (
    <div className="scroller" id="board">
      <div className="lanes">
        {board.map((lane) => (
          <div className="lane" key={lane.key}>
            <div className="lhead">
              <span className="lt" style={{ color: lane.color }}>
                {lane.label}
              </span>
              <span className="cn">{lane.tasks.length}</span>
              <span className="line" />
            </div>
            {lane.tasks.map((task) => {
              const cancel = lane.key === "cancelled";
              const done = lane.key === "done";
              const label = cancel ? "— objective cancelled —" : task.title;
              const style = { "--lc": lane.color } as CSSProperties;
              return (
                <div
                  className={"obj-node" + (done ? " done" : "") + (cancel ? " cancel" : "")}
                  key={task.id}
                  style={style}
                >
                  <span className="dot" />
                  <span>{label}</span>
                  {task.assignee ? <span className="owner">{task.assignee}</span> : null}
                  {!task.assignee && task.target_role ? (
                    <span className="pool">⇢ {task.target_role}</span>
                  ) : null}
                </div>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}
