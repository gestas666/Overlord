// The VOX announcer strip (spec VOX-F01/D4) — global chrome, present in all
// four views so mute is reachable the instant something speaks that the
// operator did not want spoken.
//
// Markup and class names are ported verbatim from gui/design/vox-strip.html so
// the ported theme.css styles it identically. This component renders state and
// text it is GIVEN; it composes no utterance and plays no audio (spec D3).

import { useEffect } from "react";
import { useGui } from "../store";
import { announcerStatus, personaImage, setAnnouncerMuted } from "../api";
import type { VoxState } from "../types";

/** Reserved persona_image key for the announcer's face (spec D6). */
const VOX_AVATAR_KEY = "__vox__";

const STATE_LABEL: Record<VoxState, string> = {
  ready: "READY",
  speaking: "SPEAKING",
  muted: "MUTED",
  offline: "OFFLINE",
};

export default function VoxStrip({ onOpenLog }: { onOpenLog?: () => void }) {
  const state = useGui((s) => s.voxState);
  const line = useGui((s) => s.voxLine);
  const muted = useGui((s) => s.voxMuted);
  const reason = useGui((s) => s.voxReason);
  const face = useGui((s) => s.personas[VOX_AVATAR_KEY]);
  const workspace = useGui((s) => s.workspace);

  // Probe the backend once on mount, never on a timer (VOX-N05): a missing
  // binary must not become a retry storm.
  useEffect(() => {
    void announcerStatus().catch(() => {});
  }, []);

  // Fetch the face once per workspace (same cache-guarded pattern as
  // RosterRail/SquadGrid's persona warms): `persona_image` resolves against
  // the *persisted* last-opened workspace, which can still be unset the
  // instant this mounts if the strip is ever hoisted above the
  // WorkspaceGate. Re-running this when `workspace` lands recovers the face
  // instead of caching a permanent empty chip for the rest of the session.
  useEffect(() => {
    if (!useGui.getState().personas[VOX_AVATAR_KEY]) {
      void personaImage(VOX_AVATAR_KEY).catch(() => {});
    }
  }, [workspace]);

  const title = state === "offline" && reason ? `VOX offline — ${reason}` : "Open the voice log";

  return (
    <div
      className="vox"
      data-state={state}
      data-muted={String(muted)}
      title={title}
      role="button"
      tabIndex={0}
      aria-label="Open voice log"
      onClick={onOpenLog}
      onKeyDown={(e) => {
        // Ignore keydowns that bubbled up from the mute button — it already
        // handles its own activation, and firing onOpenLog too would open
        // the log every time the operator mutes/unmutes from the keyboard.
        if (e.target !== e.currentTarget) return;
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        onOpenLog?.();
      }}
    >
      <div className="face">
        {/* A missing asset degrades to the styled empty chip, never a broken
            image (spec VOX-F09). */}
        {face ? <img src={face} alt="" /> : null}
        <div className="eyes" />
      </div>
      <div className="body">
        <div className="lab">
          VOX <span className="state">{STATE_LABEL[state]}</span>
        </div>
        {/* aria-live so the announcer is usable with sound off (VOX-N08). */}
        <div className="line" aria-live="polite">
          {line ?? "— standing by"}
        </div>
      </div>
      <div className="wave" aria-hidden="true">
        <i /><i /><i /><i /><i />
      </div>
      <button
        className="mute"
        aria-label={muted ? "Unmute announcer" : "Mute announcer"}
        aria-pressed={muted}
        onClick={(e) => {
          e.stopPropagation(); // don't also open the log
          void setAnnouncerMuted(!muted).catch(() => {});
        }}
      >
        <svg className="on" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 9v6h4l5 4V5L8 9H4z" />
          <path d="M16.5 8.5a5 5 0 0 1 0 7" />
          <path d="M19.5 5.5a9 9 0 0 1 0 13" />
        </svg>
        <svg className="off" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 9v6h4l5 4V5L8 9H4z" />
          <path d="M17 9.5l4 5" />
          <path d="M21 9.5l-4 5" />
        </svg>
      </button>
    </div>
  );
}
