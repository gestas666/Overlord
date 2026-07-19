// Single source for the reduced-motion path (spec GUI-F07: full
// `prefers-reduced-motion` support). Every animated component reads either the
// module constant (for one-shot mount effects) or the hook (to react live to
// the OS setting flipping). SSR/jsdom-safe: falls back to `false` when
// `matchMedia` is unavailable, so tests never crash on the query.

import { useEffect, useState } from "react";

const QUERY = "(prefers-reduced-motion:reduce)";

function matchReduced(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia(QUERY).matches;
}

/** Snapshot of the reduced-motion preference at module load. */
export const reduceMotion = matchReduced();

/** Live reduced-motion preference, updating if the OS setting changes. */
export function useReducedMotion(): boolean {
  const [reduced, setReduced] = useState<boolean>(matchReduced);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return;
    }
    const mq = window.matchMedia(QUERY);
    const onChange = () => setReduced(mq.matches);
    mq.addEventListener?.("change", onChange);
    return () => mq.removeEventListener?.("change", onChange);
  }, []);

  return reduced;
}
