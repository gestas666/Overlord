// Per-class splash framing, in ONE place.
//
// `object-fit: cover` crops by the difference between the surface's aspect and
// the art's, and the shipped pack is not one shape (the personas are 1672x941,
// the Overlord is a square 1024x1024), so the framing is per class. These
// values are the shipped design, tuned against the app at its declared window
// size (tauri.conf.json: 1440x900) — NOT re-derived here. Maximising onto a
// much wider display makes the stage a far flatter banner and crops more from
// a tall image; that is a property of the window, not a wrong constant, and
// chasing it with new numbers makes the default size worse.
//
// This lived as THREE identical literals, in HeroStage, ArmorySplash and
// HeroCard. That is the shape of defect this repo keeps re-learning: a fix
// lands in one copy, the others keep the bug, and nothing fails. One export,
// three callers, and a test that scans for a fourth.

/** Class → `object-position` for a cover-cropped splash. */
export const PORTRAIT_POS: Record<string, string> = {
  orchestrator: "50% 30%",
  worker: "50% 24%",
  coder: "50% 24%",
  reviewer: "50% 24%",
  researcher: "50% 24%",
};

/** Framing for `cls`. The fallback is the orchestrator's value, which is what
 *  all three call sites used before this module existed — kept identical so
 *  extracting them changed no pixels. */
export function portraitPos(cls: string): string {
  return PORTRAIT_POS[cls] ?? "50% 30%";
}
