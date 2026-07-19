// The ambient backdrop (spec GUI-F07): the drifting `.field` gradient plus the
// floating `.embers`. Embers are a pure decoration — they only mount when the
// viewer has NOT asked for reduced motion, matching the mockup's `buildEmbers`
// early-return. `useReducedMotion` keeps this reactive if the OS setting flips.

import { useMemo } from "react";
import { useReducedMotion } from "../lib/motion";

/** Number of drifting embers in the mockup's `buildEmbers`. */
const EMBER_COUNT = 26;

interface Ember {
  left: number;
  size: number;
  dur: number;
  delay: number;
}

export default function AmbientField() {
  const reduced = useReducedMotion();

  const embers = useMemo<Ember[]>(() => {
    if (reduced) return [];
    return Array.from({ length: EMBER_COUNT }, () => {
      const dur = 9 + Math.random() * 12;
      return {
        left: Math.random() * 100,
        size: 1 + Math.random() * 2.4,
        dur,
        delay: -Math.random() * dur,
      };
    });
  }, [reduced]);

  return (
    <>
      <div className="field" aria-hidden="true" />
      <div className="embers" id="embers" aria-hidden="true">
        {embers.map((e, i) => (
          <i
            key={i}
            className="ember"
            style={{
              left: `${e.left}%`,
              width: `${e.size}px`,
              height: `${e.size}px`,
              animationDuration: `${e.dur}s`,
              animationDelay: `${e.delay}s`,
            }}
          />
        ))}
      </div>
    </>
  );
}
