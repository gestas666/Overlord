// The ARMORY `.cta` row — a GHOSTED, inert "Re-Arm · Next Respawn" button and a
// "◂ Arena" back button. Re-Arm is `aria-disabled` and writes nothing: P3a is
// read-only (spec D10 / GUI-F08 — "NOTHING APPLIES MID-FLIGHT"; loadout changes
// arm on the next respawn). The click gives a harmless visual flash but never
// calls an API. Back returns to the ARENA view. Ports arena-blend.html's `.cta`
// markup + class names.

import { useRef, useState } from "react";
import { useGui } from "../store";

export default function ReArmCTA() {
  const setView = useGui((s) => s.setView);
  const [flash, setFlash] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // Inert: no write API exists in P3a. Just a visual acknowledgement.
  const onRearm = (e: React.MouseEvent) => {
    e.preventDefault();
    setFlash(true);
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setFlash(false), 240);
  };

  return (
    <div className="cta" style={{ marginTop: "6px" }}>
      <button
        className="btn"
        id="rearmBtn"
        type="button"
        aria-disabled="true"
        title="Reads-only in P3a"
        style={flash ? { filter: "brightness(1.35)" } : undefined}
        onClick={onRearm}
      >
        ⚔ Re-Arm · Next Respawn<span className="k">NOTHING APPLIES MID-FLIGHT</span>
      </button>
      <button
        className="btn ghost"
        id="backArena"
        type="button"
        onClick={() => setView("arena")}
      >
        ◂ Arena
      </button>
    </div>
  );
}
