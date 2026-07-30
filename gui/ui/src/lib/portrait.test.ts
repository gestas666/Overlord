import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { PORTRAIT_POS, portraitPos } from "./portrait";

/** Vertical percentage of an `object-position: "<x>% <y>%"` pair. */
function posY(pos: string): number {
  return Number(pos.trim().split(/\s+/)[1].replace("%", ""));
}

describe("splash framing (lib/portrait)", () => {
  /// These values are tuned against the app at its SHIPPED window size
  /// (tauri.conf.json: 1440x900). They are not derivable from the art's aspect
  /// alone — a maximised window on an ultrawide display turns the stage into a
  /// far wider banner and crops differently — so the test pins the contract the
  /// map has to satisfy, not a re-derivation of the numbers.
  it("frames every shipped class, with a sane fallback", () => {
    for (const cls of ["orchestrator", "worker", "coder", "reviewer", "researcher"]) {
      const y = posY(portraitPos(cls));
      expect(y, cls).toBeGreaterThanOrEqual(0);
      expect(y, cls).toBeLessThanOrEqual(50); // past halfway is a torso crop
    }
  });

  it("falls back to the shape the rest of the pack actually is", () => {
    // Every class without an entry ships 1672x941 art, so an unknown/custom
    // role must land on that framing rather than on nothing.
    expect(portraitPos("security")).toBe(PORTRAIT_POS.orchestrator);
    expect(portraitPos("some-custom-role")).toBe(PORTRAIT_POS.orchestrator);
  });

  /// This map existed as THREE identical literals — HeroStage, ArmorySplash and
  /// HeroCard — and a fix to any one left the others wrong with nothing
  /// failing. The first version of this test named two of them by hand and so
  /// did not see the third, which is the same mistake one level up: a
  /// hardcoded list of writers is itself a thing that goes stale.
  ///
  /// So it SCANS instead. Any component that frames a persona must get its
  /// value from here, and no file may declare its own.
  it("is the only copy — no component redeclares it", () => {
    // vitest runs with jsdom, where `import.meta.url` is not a file: URL —
    // resolve from the project root (vitest's cwd) instead.
    const dir = join(process.cwd(), "src", "components");
    const framing = readdirSync(dir)
      .filter((f) => f.endsWith(".tsx") && !f.endsWith(".test.tsx"))
      .map((f) => [f, readFileSync(join(dir, f), "utf8")] as const)
      .filter(([, src]) => /objectPosition/.test(src));

    expect(framing.length).toBeGreaterThanOrEqual(3); // HeroStage, ArmorySplash, HeroCard
    for (const [name, src] of framing) {
      expect(src, `${name} declares its own framing map`).not.toMatch(/const\s+PORTRAIT_POS/);
      expect(src, `${name} does not use the shared framing`).toContain("portraitPos");
    }
  });
});
