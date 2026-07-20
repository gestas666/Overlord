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

/** Reserved persona_image key for the announcer's face (spec D6). */
const VOX_AVATAR_KEY = "__vox__";

const STATE_LABEL: Record<string, string> = {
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

  // Probe the backend once on mount, and fetch the face. Never on a timer
  // (VOX-N05): a missing binary must not become a retry storm.
  useEffect(() => {
    void announcerStatus().catch(() => {});
    void personaImage(VOX_AVATAR_KEY).catch(() => {});
  }, []);

  const title = state === "offline" && reason ? `VOX offline — ${reason}` : "Open the voice log";

  return (
    <div
      className="vox"
      data-state={state}
      data-muted={String(muted)}
      title={title}
      onClick={onOpenLog}
    >
      <div className="face">
        {/* A missing asset degrades to the styled empty chip, never a broken
            image (spec VOX-F09). */}
        {face ? <img src={face} alt="" /> : null}
        <div className="eyes" />
      </div>
      <div className="body">
        <div className="lab">
          VOX <span className="state">{STATE_LABEL[state] ?? "READY"}</span>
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
          void setAnnouncerMuted(!muted);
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
