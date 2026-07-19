// The ARENA (STRIKE cinematic) view body: the near-full-bleed <HeroStage> splash
// with its lower-third, and the right column — the <LoadoutPreview> for the
// selected hero over a `.subtabs` toggle switching the <Chronicle> kill-feed and
// the <ObjectiveBoard> lanes. Ports the mockup's `#arena` section markup + class
// names (the persistent roster rail lives at the shell/body level so it survives
// the arena↔armory swap, matching the mockup DOM). Selecting a hero updates the
// stage, preview and armory alike through the shared store.

import { useState } from "react";
import { useGui } from "../store";
import HeroStage from "../components/HeroStage";
import LoadoutPreview from "../components/LoadoutPreview";
import Chronicle from "../components/Chronicle";
import ObjectiveBoard from "../components/ObjectiveBoard";

export default function Arena() {
  const [panel, setPanel] = useState<"chron" | "board">("chron");
  const reaction = useGui((s) => s.arena?.objective.reaction_ms ?? null);

  return (
    <>
      <HeroStage />

      <div className="rightcol">
        <LoadoutPreview />

        <div className="lower-panel">
          <div className="subtabs" role="tablist" aria-label="Feed">
            <button
              className={"subtab" + (panel === "chron" ? " on" : "")}
              role="tab"
              aria-selected={panel === "chron"}
              id="st-chron"
              type="button"
              onClick={() => setPanel("chron")}
            >
              Chronicle
            </button>
            <button
              className={"subtab" + (panel === "board" ? " on" : "")}
              role="tab"
              aria-selected={panel === "board"}
              id="st-board"
              type="button"
              onClick={() => setPanel("board")}
            >
              Objective Board
            </button>
            <span className="subhint">
              avg delivery {reaction == null ? "—" : `${Math.round(reaction)}ms`} · newest first
            </span>
          </div>
          {panel === "chron" ? <Chronicle /> : <ObjectiveBoard />}
        </div>
      </div>
    </>
  );
}
