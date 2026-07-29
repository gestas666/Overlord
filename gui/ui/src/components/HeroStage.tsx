// The `.stage` — a near-full-bleed cinematic persona splash with rim-light /
// vignette / scan / sweep / lock-ring FX layers, the `.sigil` rank ring, the
// `DRV // {ID}` stage HUD and the STRIKE <LowerThird>. Ports the mockup's
// `#stage` markup and `selectHero` stage wiring. The persona art comes from the
// store cache (blurred `.plate` backdrop + sharp `.splash`, desaturated when the
// hero is DOWN). `--accent` follows the selected hero; pointer parallax feeds
// `--mx/--my` unless reduced motion is requested.

import { useEffect, useRef } from "react";
import type { CSSProperties } from "react";
import { useGui } from "../store";
import { reduceMotion } from "../lib/motion";
import LowerThird from "./LowerThird";

const PORTRAIT_POS: Record<string, string> = {
  orchestrator: "50% 30%",
  worker: "50% 24%",
  coder: "50% 24%",
  reviewer: "50% 24%",
  researcher: "50% 24%",
};

export default function HeroStage() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const personas = useGui((s) => s.personas);
  const stageRef = useRef<HTMLDivElement>(null);

  const agent = arena?.roster.find((a) => a.id === selected);

  // Pointer parallax → --mx/--my (skipped under reduced motion).
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage || reduceMotion) return;
    // Replay the signature motion on hero switch (full-motion only): restart
    // the stage reveal sweep/popin and re-arm the STRIKE lock-in ring. Removing
    // the class + forcing a reflow (`void offsetWidth`) before re-adding makes
    // the CSS animation run again instead of staying settled at its end state.
    stage.classList.remove("reveal");
    void stage.offsetWidth;
    stage.classList.add("reveal");
    const lockring = stage.querySelector<HTMLElement>("#lockring");
    if (lockring) {
      lockring.classList.remove("go");
      void lockring.offsetWidth;
      lockring.classList.add("go");
    }
    // There WAS a pointer parallax here, feeding --mx/--my off pointermove.
    // It is gone. Undamped, it moved the splash 1:1 with the cursor, and on a
    // large display the stage is most of the window — so simply moving the
    // mouse across the screen dragged the artwork with it, with no transition
    // to soften it. Reported from actual use as "the image moves when the
    // cursor goes over it", which is exactly what it did. The reveal sweep and
    // the ken-burns drift stay: those are the stage's own motion, on the
    // stage's own timing, and neither asks the operator to hold still to look
    // at a picture. --mx/--my remain defined (theme.css :root) at 0.
  }, [selected]);

  if (!arena || !agent) return null;

  const image = personas[agent.class] ?? null;
  const pos = PORTRAIT_POS[agent.class] ?? "50% 30%";
  const down = agent.state === "DOWN";
  const style = { "--accent": agent.color } as CSSProperties;

  return (
    <div className={"stage" + (reduceMotion ? "" : " reveal")} id="stage" ref={stageRef} style={style}>
      <div
        className="plate"
        id="stagePlate"
        style={image ? { backgroundImage: `url('${image}')` } : undefined}
      />
      <div className="splash-wrap">
        {image ? (
          <img
            className={"splash" + (down ? " down" : "")}
            id="splashImg"
            alt={`${agent.name} — ${agent.class} splash art`}
            src={image}
            style={{ objectPosition: pos }}
          />
        ) : null}
      </div>
      <div className="scan" aria-hidden="true" />
      <div className="vig" aria-hidden="true" />
      <div className="rim" aria-hidden="true" />
      <div className="sweep" aria-hidden="true" />
      <div className="lockring" id="lockring" aria-hidden="true" />

      <div className="sigil">
        <div className="ring">
          <b id="sigilEmblem">{agent.emblem}</b>
        </div>
        <div className="rk">
          <div className="k">Rank</div>
          <div className="v" id="sigilRank">
            LVL {agent.level}
          </div>
        </div>
      </div>
      <div className="stage-hud" id="stageHud">
        DRV // {agent.id.toUpperCase()}
      </div>

      <LowerThird />
    </div>
  );
}
