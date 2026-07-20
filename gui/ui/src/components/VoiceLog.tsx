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

  useEffect(() => {
    void personaImage(VOX_BOOTH_KEY).catch(() => {});
  }, []);

  const spoken = log.filter((r) => r.state === "speaking").length;
  const suppressed = log.length - spoken;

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
                className={r.suppressed_reason ? "row suppressed" : "row"}
                data-sev={SEV[r.severity] ?? "warn"}
              >
                <span className="t">{stamp(r.ts)}</span>
                <span className="v">{r.verb}</span>
                {r.suppressed_reason ? (
                  <span className="why">
                    {r.utterance} — suppressed: {r.suppressed_reason}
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
