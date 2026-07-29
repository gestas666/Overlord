// Per-class splash framing, in ONE place.
//
// `object-fit: cover` on a wide surface crops by the difference between the
// surface's aspect and the ART's aspect — and the shipped pack is not one
// shape, so how much is lost depends entirely on which class is on screen:
//
//   worker/coder/reviewer/researcher  1672x1402 → 1672x941  (1.78:1)
//   orchestrator (overlord-2.jpg)     1024x1024             (1.00:1)
//   drover                            1122x1402             (0.80:1)
//
// On the Arena stage (~2.26:1) that means ~21% of the 1.78:1 art overflows
// vertically against ~56% of the square Overlord and ~65% of drover's portrait.
// One number therefore cannot serve them: at the old 30% the Overlord splash
// lost its top 17%, so the frame began at the figure's jaw and the head — the
// one part of a splash that identifies the character — was gone entirely.
//
// This lived as two identical literals, in HeroStage and ArmorySplash. That is
// the shape of defect this repo keeps re-learning: a fix lands in one copy, the
// other keeps the bug, and nothing fails. One export, two callers.

/** Class → `object-position` for a cover-cropped splash. */
export const PORTRAIT_POS: Record<string, string> = {
  orchestrator: "50% 7%",
  drover: "50% 6%",
  worker: "50% 24%",
  coder: "50% 24%",
  reviewer: "50% 24%",
  researcher: "50% 24%",
};

/** Framing for `cls`, defaulting to the 1.78:1 case — the shape of the shipped
 *  art for every class that is not one of the two exceptions above. */
export function portraitPos(cls: string): string {
  return PORTRAIT_POS[cls] ?? "50% 24%";
}
