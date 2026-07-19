// The `.tempo` OPS TEMPO meter — a 60-bucket sparkline of herd activity. One
// `<i>` per bucket; the bucket equal to `tempo_peak` gets the `.peak` class.
// Bar heights start at the CSS floor and animate up in a mount effect (the
// mockup's `animateBars`), so the reveal reads as a rising meter. Reduced
// motion sets the final height instantly. Peak + Reaction (herd-wide average,
// labelled honestly) sit alongside.

import { useEffect, useRef } from "react";
import { useGui } from "../store";
import { reduceMotion } from "../lib/motion";

/** Pixel height of the `.spark` track (matches theme.css `.tempo .spark`). */
const SPARK_H = 26;

export default function OpsTempo() {
  const objective = useGui((s) => s.arena?.objective);
  const sparkRef = useRef<HTMLDivElement>(null);

  const tempo = objective?.tempo ?? [];
  const peak = objective?.tempo_peak ?? 1;

  useEffect(() => {
    const spark = sparkRef.current;
    if (!spark) return;
    const bars = spark.querySelectorAll<HTMLElement>("i");
    const paint = () => {
      bars.forEach((bar) => {
        const ratio = Number(bar.dataset.h) || 0;
        bar.style.height = `${Math.max(2, ratio * SPARK_H)}px`;
      });
    };
    if (reduceMotion) paint();
    else requestAnimationFrame(paint);
  }, [tempo, peak]);

  if (!objective) return null;

  return (
    <div className="tempo">
      <div
        className="spark"
        ref={sparkRef}
        aria-label={`ops tempo, ${tempo.length} buckets, peak ${peak}`}
      >
        {tempo.map((v, i) => (
          <i
            key={i}
            className={peak > 0 && v === peak ? "peak" : undefined}
            data-h={peak > 0 ? v / peak : 0}
            style={{ height: 2 }}
          />
        ))}
      </div>
      <div className="tlabel">
        <div className="k">Ops Tempo · Peak</div>
        <div className="v">{peak}</div>
      </div>
      <div className="tlabel">
        <div className="k">Reaction · avg</div>
        <div className="v" style={{ color: "var(--ok)" }}>
          {objective.reaction_ms == null ? "—" : `${Math.round(objective.reaction_ms)}ms`}
        </div>
      </div>
    </div>
  );
}
