import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";

// The artwork does not move on its own, and it does not move under the cursor.
//
// This was reported three separate times from actual use, and each time the
// cause was different, which is exactly why it needs a guard rather than a
// third fix:
//
//   1. pointer parallax on the hero stage — `pointermove` fed --mx/--my into a
//      `translate3d` with no damping, so the splash tracked the mouse 1:1
//      (removed in HeroStage.tsx)
//   2. `transform: translate*` on `:hover` for .rcard / .bay / .hudview .card /
//      the compose role rows — passing the cursor across the roster or the
//      hangar slid the art under it
//   3. `kenburns 26s ease-in-out infinite alternate` on `.splash` — a perpetual
//      zoom-and-pan that drifted the picture while you were simply looking at it
//
// A one-shot entrance (`popin`, `gate-splash-in`) is fine: it fires in response
// to the operator selecting a hero or opening the app, not of its own accord.
// What is banned here is PERPETUAL motion and CURSOR-LINKED motion on anything
// that renders persona art.

const CSS = readFileSync(join(process.cwd(), "src", "theme.css"), "utf8");

/** Every `selector { body }` block in a stylesheet, ignoring @-rule headers. */
function rules(css: string): Array<{ selector: string; body: string }> {
  const out: Array<{ selector: string; body: string }> = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(css)) !== null) {
    const selector = m[1].replace(/\/\*[\s\S]*?\*\//g, "").trim();
    if (!selector || selector.startsWith("@")) continue;
    out.push({ selector, body: m[2] });
  }
  return out;
}

/** Selectors that paint persona art. */
const ARTWORK =
  /(^|[\s,])(\.splash\b|\.splash-wrap\b|\.stage \.plate\b|\.arm-splash \.(fig|plate)\b|\.bay \.art\b|\.hudview \.card \.art\b|\.rport img\b)/;

// The two detectors are ordinary functions taking a stylesheet, so the
// self-test at the bottom can run the SAME code over a deliberately broken one.
// ⚠ They used to close over `CSS`, which made them unmutatable — so the
// "actually fails" case re-implemented the regexes inline and therefore
// exercised neither the parser nor the predicates. Review caught that: a guard
// whose self-test tests a copy of itself is decoration.

/** Artwork layers carrying an `animation` marked `infinite`. */
export function perpetualArtworkMotion(css: string): string[] {
  return rules(css)
    .filter((r) => ARTWORK.test(r.selector))
    .filter((r) => /animation[^;]*\binfinite\b/.test(r.body))
    .map((r) => r.selector);
}

/** Cards that TRANSLATE the hovered element itself.
 *
 *  Scoped to rules whose hovered element IS the card (the selector ENDS at
 *  `:hover`). `.bay:hover .rail` is deliberately exempt and is a different
 *  thing entirely: the action rail is parked off-card and slides INTO view,
 *  which is a control disclosing itself — the artwork underneath does not
 *  budge, and it answers `:focus-within` too so keyboard users get it. */
export function hoverTranslatesTheCard(css: string): string[] {
  return rules(css)
    .filter((r) => /transform\s*:[^;]*translate/.test(r.body))
    .filter((r) =>
      r.selector
        .split(",")
        .map((part) => part.trim())
        .some(
          (part) =>
            /:hover(::?[a-z-]+)?$/.test(part) &&
            /(\.rcard|\.bay|\.card|\.slot|\.rolemenu)/.test(part),
        ),
    )
    .map((r) => r.selector);
}

describe("persona artwork holds still", () => {
  it("has no perpetual animation on any artwork layer", () => {
    expect(perpetualArtworkMotion(CSS), "artwork must not drift on its own").toEqual([]);
  });

  it("has no cursor-linked movement of the cards that hold artwork", () => {
    expect(hoverTranslatesTheCard(CSS), "hover must highlight, not move").toEqual([]);
  });

  it("keeps no dead reference to the removed ken-burns drift", () => {
    // A `@keyframes` nobody uses is a claim that the effect still exists.
    expect(CSS).not.toMatch(/kenburns\s*\{/);
    expect(CSS).not.toMatch(/animation:\s*kenburns/);
  });

  /// The guard has to be able to fail, or it is decoration — and it must fail
  /// by running the REAL parser and the REAL predicates over a broken
  /// stylesheet, not by re-testing a copy of their regexes.
  describe("the guard actually bites", () => {
    it("catches a perpetual animation reintroduced on the splash", () => {
      const mutant = CSS.replace(
        ".splash{position:absolute",
        ".splash{animation:kenburns 26s ease-in-out infinite alternate;position:absolute",
      );
      expect(mutant, "anchor moved — update this mutation").not.toBe(CSS);
      expect(perpetualArtworkMotion(mutant)).toContain(".splash");
    });

    it("catches a hover translate reintroduced on the roster card", () => {
      const mutant = CSS.replace(
        ".rcard:hover{border-color:",
        ".rcard:hover{transform:translateX(3px);border-color:",
      );
      expect(mutant, "anchor moved — update this mutation").not.toBe(CSS);
      expect(hoverTranslatesTheCard(mutant)).toContain(".rcard:hover");
    });

    it("does NOT flag the action rail sliding into view", () => {
      // The documented exemption, asserted rather than asserted-about: the rail
      // is a descendant of the hovered card, so it must stay unflagged even
      // though its body translates.
      expect(CSS).toMatch(/\.bay:hover \.rail[^{]*\{[^}]*translateY/);
      expect(hoverTranslatesTheCard(CSS)).toEqual([]);
    });
  });
});
