import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { PORTRAIT_POS, portraitPos } from "./portrait";

/** Vertical percentage of an `object-position: "<x>% <y>%"` pair. */
function posY(pos: string): number {
  return Number(pos.trim().split(/\s+/)[1].replace("%", ""));
}

describe("splash framing (lib/portrait)", () => {
  /// The defect, stated as a rule. `cover` crops by the difference between the
  /// surface's aspect and the ART's, and the pack is not one shape: the square
  /// Overlord (1024x1024) and drover's portrait (1122x1402) overflow a wide
  /// stage far more than the 1.78:1 pieces do, so the same percentage that
  /// frames a worker's head cuts the Overlord's off at the jaw.
  it("frames the tall art nearer the top than the wide art", () => {
    const wide = posY(portraitPos("worker"));
    for (const cls of ["orchestrator", "drover"]) {
      expect(posY(portraitPos(cls))).toBeLessThan(wide);
    }
    // And near enough the top to keep a head in frame at all — at the old 30%
    // the Overlord splash began below its own jaw.
    expect(posY(portraitPos("orchestrator"))).toBeLessThanOrEqual(10);
    expect(posY(portraitPos("drover"))).toBeLessThanOrEqual(10);
  });

  it("falls back to the shape the rest of the pack actually is", () => {
    // Every class without an entry ships 1672x941 art, so the default must be
    // the 1.78:1 framing, not the old 30% that was tuned for nothing.
    expect(portraitPos("security")).toBe(PORTRAIT_POS.worker);
    expect(portraitPos("some-custom-role")).toBe(PORTRAIT_POS.worker);
  });

  /// This map existed as two identical literals — one in HeroStage, one in
  /// ArmorySplash — and a fix to either would have left the other wrong with
  /// nothing failing. That is the duplicated-writer shape this repo keeps
  /// re-learning, so the single source is asserted at the source level: a
  /// render test would only prove the two agree for whichever class the
  /// fixture happens to select.
  it("is the only copy — neither splash component redeclares it", () => {
    for (const f of ["../components/HeroStage.tsx", "../components/ArmorySplash.tsx"]) {
      const src = readFileSync(new URL(f, import.meta.url), "utf8");
      expect(src).toContain("portraitPos");
      expect(src).not.toMatch(/const\s+PORTRAIT_POS/);
    }
  });
});
