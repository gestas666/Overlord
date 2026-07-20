// The Voice Log (spec VOX-F08) — what VOX said, AND what it suppressed with the
// reason. That second half is the point: without it a silent announcer is
// indistinguishable from a broken one.
//
// Markup/classes ported from gui/design/vox-strip.html (.panel/.log/.row).

import { useEffect } from "react";
import { useGui } from "../store";
import { personaImage } from "../api";

/** Reserved persona_image key for the booth backdrop (spec D6). */
const VOX_BOOTH_KEY = "__vox_booth__";

function stamp(ts: number): string {
  const d = new Date(ts);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** Severity → the row's stripe class. Taken from the DTO, never inferred from
 *  the wording of the utterance (spec VOX-N03). */
const SEV: Record<string, string> = { danger: "danger", warn: "warn", ok: "ok" };

export default function VoiceLog({ onClose }: { onClose?: () => void }) {
  const log = useGui((s) => s.voxLog);
  const booth = useGui((s) => s.personas[VOX_BOOTH_KEY]);
  // Running session totals (spec VOX-F08: "running spoken/suppressed
  // counts"), NOT derived from `log` — `log` is a 200-entry ring
  // (VOX_LOG_CAP) that evicts old rows, so counting over it would make the
  // header silently shrink instead of running.
  const spoken = useGui((s) => s.voxSpokenCount);
  const suppressed = useGui((s) => s.voxSuppressedCount);

  useEffect(() => {
    // Same cache-guarded pattern as VoxStrip's own persona warm: the popover
    // toggles this component's mount/unmount, so an unguarded fetch here
    // re-reads and re-encodes the booth JPEG on every open.
    if (!useGui.getState().personas[VOX_BOOTH_KEY]) {
      void personaImage(VOX_BOOTH_KEY).catch(() => {});
    }
  }, []);

  return (
    <section className="panel voicelog">
      {booth ? <div className="bg" style={{ backgroundImage: `url(${booth})` }} /> : null}
      <div className="inner">
        <div className="ph">
          <h2>Voice Log</h2>
          <span className="cnt">
            {spoken} spoken · {suppressed} suppressed
          </span>
          {onClose ? (
            <button className="close" aria-label="Close voice log" onClick={onClose}>
              ✕
            </button>
          ) : null}
        </div>
        {log.length === 0 ? (
          <p className="empty">Nothing announced yet — VOX speaks only on alerts and failures.</p>
        ) : (
          <div className="log">
            {log.map((r, i) => (
              <div
                key={`${r.ts}-${i}`}
                className={
                  r.suppressed_reason ? "row suppressed" : r.failed ? "row failed" : "row"
                }
                data-sev={SEV[r.severity] ?? "warn"}
              >
                <span className="t">{stamp(r.ts)}</span>
                <span className="v">{r.verb}</span>
                {r.suppressed_reason ? (
                  <span className="why">
                    <span className="u">{r.utterance}</span> — suppressed: {r.suppressed_reason}
                  </span>
                ) : r.failed ? (
                  // Logged as spoken the instant the verdict was announced,
                  // but agent-voice then failed — nothing was actually heard
                  // (VOX-N03). Struck through and labeled, not silently left
                  // to read as a successful utterance.
                  <span className="why">
                    <span className="u">{r.utterance}</span> — not spoken:{" "}
                    {r.failedReason ?? "playback failed"}
                  </span>
                ) : (
                  <span className="u">{r.utterance}</span>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
