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

  // Deliberately a plain div, matching the brief and gui/design/vox-strip.html
  // verbatim: NOT role="button". WAI-ARIA specifies the button role as
  // "Children Presentational: True", so promoting this element would prune
  // the nested mute <button> (name, role, aria-pressed) and the aria-live
  // .line region out of the accessibility tree — the exact regression a prior
  // review-fix pass introduced. Keyboard access to opening the log is the
  // consumer's responsibility (Task 15/16 wiring), same as the mockup, which
  // is mouse-only here too.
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
      {/* Named "txt", not the mockup's bare "body" (gui/design/vox-strip.html
          has no global `.body` rule so it looked fine there): theme.css's
          app-shell rule `.body{grid-area:body;display:grid;grid-template-
          columns:246px 1fr}` (theme.css:171) matches ANY element with class
          "body" on the page, not just the shell's own body column. With this
          div named "body" it silently became a 2-column grid — the .lab
          column pinned to 246px (overflowing its parent) and the .line
          column collapsed to 0px, i.e. invisible — at every width narrower
          than ~1600px. Renaming sidesteps the collision entirely rather than
          trying to out-specificity a rule this component doesn't own. */}
      <div className="txt">
        <div className="lab">
          VOX <span className="state">{STATE_LABEL[state]}</span>
        </div>
        {/* aria-live so the announcer is usable with sound off (VOX-N08). */}
        <div className="line" aria-live="polite">
          {line ?? "— standing by"}
        </div>
      </div>
      {/* A real, focusable <button> — not the mockup's aria-hidden div — so
          the Voice Log has a keyboard/AT path to open (review finding, Task
          16): the outer .vox is deliberately a role-less div (see the note
          above), so its onClick was mouse-only. A sibling <button> (not a
          nested one — .mute is also a button, and buttons cannot nest) adds
          Tab-reachability without reintroducing the presentational-children
          prune. stopPropagation keeps a click here from also firing the
          outer div's onClick and toggling the log twice. */}
      <button className="wave" aria-label="Open voice log" onClick={(e) => {
        e.stopPropagation();
        onOpenLog?.();
      }}>
        <i /><i /><i /><i /><i />
      </button>
      <button
        className="mute"
        aria-label={muted ? "Unmute announcer" : "Mute announcer"}
        aria-pressed={muted}
        onClick={(e) => {
          e.stopPropagation(); // don't also open the log
          void setAnnouncerMuted(!muted).catch(() => {
            // A rejected mute call means the IPC (or the backend behind it)
            // may have gone away; re-probe so a stale "available" status
            // doesn't linger — same on-failure re-probe contract as the
            // announce_done listener in api.ts.
            void announcerStatus().catch(() => {});
          });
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
