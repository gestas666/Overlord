// GUI-F01 workspace gate — a NEWLY-AUTHORED in-theme surface. The mockup is
// single-workspace and ships no gate markup, so this glass card is built fresh
// from the arena tokens (`.chamfer`, glass panel, tier vars) rather than ported.
// Pure props: it renders the guided empty state + a recents list and reports the
// chosen path (or "" to trigger the native folder picker) via `onPick`.

import { useEffect } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";
import { OVERSEER_CLASS } from "../lib/overseer";

interface WorkspaceGateProps {
  /** Chosen workspace path, or "" to request the native folder picker. */
  onPick: (path: string) => void;
}

export default function WorkspaceGate({ onPick }: WorkspaceGateProps) {
  const recents = useGui((s) => s.recents);
  // The overseer's full portrait is the intro splash (Albert, 2026-07-29). He is
  // part of the arena by default rather than a unit you field, so he is what the
  // app opens on — before any workspace, before any roster. The Deck chip crops
  // the same art to 46px; this is the only place it is shown whole.
  const art = useGui((s) => s.personas[OVERSEER_CLASS]);
  useEffect(() => {
    // Swallowed on purpose. The splash is decorative and this is the ONLY way
    // into the app — a rejected IPC must cost the portrait, never the folder
    // picker. `shell.test.tsx` renders this gate without mocking the api
    // module, so the bare `void personaImage(...)` this replaces surfaced as an
    // unhandled rejection and failed the gate while every test still "passed".
    if (!art) void personaImage(OVERSEER_CLASS).catch(() => {});
  }, [art]);

  return (
    <div className="gate">
      {art && (
        <div className="gate-splash" data-testid="gate-splash" aria-hidden="true">
          <img src={art} alt="" />
        </div>
      )}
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
