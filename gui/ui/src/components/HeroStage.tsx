// The `.stage` — a near-full-bleed cinematic persona splash with rim-light /
// vignette / scan / sweep / lock-ring FX layers, the `.sigil` rank ring, the
// `DRV // {ID}` stage HUD and the STRIKE <LowerThird>. Ports the mockup's
// `#stage` markup and `selectHero` stage wiring. The persona art comes from the
// store cache (blurred `.plate` backdrop + sharp `.splash`, desaturated when the
// hero is DOWN). `--accent` follows the selected hero. Splash framing is
// per-class (`lib/portrait.ts`) because the art pack is not one aspect ratio.
// There is NO pointer parallax — see the note in the effect below.

import { useEffect, useRef } from "react";
import type { CSSProperties } from "react";
import { useGui } from "../store";
import { reduceMotion } from "../lib/motion";
import { portraitPos } from "../lib/portrait";
import LowerThird from "./LowerThird";


export default function HeroStage() {
  const arena = useGui((s) => s.arena);
  const selected = useGui((s) => s.selected);
  const personas = useGui((s) => s.personas);
  const stageRef = useRef<HTMLDivElement>(null);

  const agent = arena?.roster.find((a) => a.id === selected);

  // Replay the stage's signature motion when the selected hero changes.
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
    // cursor goes over it", which is exactly what it did. The ken-burns drift
    // that this comment originally said would stay is gone too — it was the
    // third report of the same symptom, and the third distinct cause. What
    // remains is the reveal sweep and `popin`, which fire only when the
    // operator selects a different hero: a response to an action rather than
    // motion of the stage's own accord. --mx/--my remain defined
    // (theme.css :root) at 0. `lib/artwork-motion.test.ts` now enforces all of
    // this against the stylesheet.
  }, [selected]);

  if (!arena || !agent) return null;

  const image = personas[agent.class] ?? null;
  const pos = portraitPos(agent.class);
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
