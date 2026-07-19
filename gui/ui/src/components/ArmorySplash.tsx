// The ARMORY `.arm-splash` — a desaturated hero character-sheet splash: the
// blurred persona `.plate` backdrop + sharp `.fig` (grayscaled when DOWN), the
// rim / vignette / scan FX layers, the `.arm-sig` signature-class emblem, and
// the `.arm-id` role / name / branch block. Ports arena-blend.html's
// `.arm-splash` markup + class names and `buildArmory` splash wiring verbatim.
// Persona art comes from the store cache (`personas[class]`); `--accent` follows
// the selected hero. Renders the SELECTED hero (per `selectedHeroId`).

import type { CSSProperties } from "react";
import type { AgentCard } from "../types";

/** Per-class portrait framing, mirroring arena-blend.html `IMG[cls].pos`. */
const PORTRAIT_POS: Record<string, string> = {
  orchestrator: "50% 30%",
  worker: "50% 24%",
  coder: "50% 24%",
  reviewer: "50% 24%",
  researcher: "50% 24%",
};

export default function ArmorySplash({
  agent,
  image,
}: {
  agent: AgentCard;
  image: string | null;
}) {
  const pos = PORTRAIT_POS[agent.class] ?? "50% 30%";
  const down = agent.state === "DOWN";
  const role =
    agent.class.toUpperCase() + (agent.class === "orchestrator" ? " · SOLE INTEGRATOR" : "");
  const style = { "--accent": agent.color } as CSSProperties;

  return (
    <div className="arm-splash" style={style}>
      <div
        className="plate"
        id="armPlate"
        style={image ? { backgroundImage: `url('${image}')` } : undefined}
      />
      {image ? (
        <img
          className={"fig" + (down ? " down" : "")}
          id="armImg"
          alt={`${agent.name} — ${agent.class} build art`}
          src={image}
          style={{ objectPosition: pos }}
        />
      ) : null}
      <div className="scan" aria-hidden="true" />
      <div className="vig" aria-hidden="true" />
      <div className="rim" aria-hidden="true" />

      <div className="arm-sig">
        <div className="em" id="armEmblem">
          {agent.emblem}
        </div>
        <div className="rk">
          <div className="overline">Signature Class</div>
          <div
            style={{ fontSize: "16px", fontWeight: 800, letterSpacing: ".1em" }}
            id="armClass"
          >
            {agent.class.toUpperCase()}
          </div>
        </div>
      </div>
      <div className="arm-id">
        <div className="role" id="armRole">
          {role}
        </div>
        <h1 id="armName">{agent.name.toUpperCase()}</h1>
        <div className="idbranch" id="armBranch">
          {agent.branch}
        </div>
      </div>
    </div>
  );
}
