// GUI-F01 workspace gate — a NEWLY-AUTHORED in-theme surface. The mockup is
// single-workspace and ships no gate markup, so this glass card is built fresh
// from the arena tokens (`.chamfer`, glass panel, tier vars) rather than ported.
// Pure props: it renders the guided empty state + a recents list and reports the
// chosen path (or "" to trigger the native folder picker) via `onPick`.

import { useGui } from "../store";

interface WorkspaceGateProps {
  /** Chosen workspace path, or "" to request the native folder picker. */
  onPick: (path: string) => void;
}

export default function WorkspaceGate({ onPick }: WorkspaceGateProps) {
  const recents = useGui((s) => s.recents);

  return (
    <div className="gate">
      <div className="gate-card chamfer">
        <div className="gate-sig" aria-hidden="true">♛</div>
        <h1 className="gate-title">Open a DROVER workspace</h1>
        <p className="gate-sub">
          Point the arena at a herd directory to summon the roster.
        </p>

        <div className="gate-actions">
          <button className="btn gate-open" onClick={() => onPick("")}>
            Choose folder ▸
          </button>
        </div>

        {recents.length > 0 && (
          <div className="gate-recents">
            <div className="gate-recents-head">
              <span className="overline">Recent</span>
              <span className="line" />
            </div>
            <ul className="gate-recent-list">
              {recents.map((path) => (
                <li key={path}>
                  <button className="gate-recent" onClick={() => onPick(path)}>
                    <span className="gate-recent-em" aria-hidden="true">◈</span>
                    <span className="gate-recent-path">{path}</span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
      </div>
    </div>
  );
}
