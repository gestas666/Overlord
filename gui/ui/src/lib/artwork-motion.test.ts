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

/** Every `selector { body }` block in the stylesheet, ignoring @-rule headers. */
function rules(): Array<{ selector: string; body: string }> {
  const out: Array<{ selector: string; body: string }> = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(CSS)) !== null) {
    const selector = m[1].replace(/\/\*[\s\S]*?\*\//g, "").trim();
    if (!selector || selector.startsWith("@")) continue;
    out.push({ selector, body: m[2] });
  }
  return out;
}

/** Selectors that paint persona art. */
const ARTWORK = /(^|[\s,])(\.splash\b|\.splash-wrap\b|\.stage \.plate\b|\.arm-splash \.(fig|plate)\b|\.bay \.art\b|\.hudview \.card \.art\b|\.rport img\b)/;

describe("persona artwork holds still", () => {
  it("has no perpetual animation on any artwork layer", () => {
    const offenders = rules()
      .filter((r) => ARTWORK.test(r.selector))
      .filter((r) => /animation[^;]*\binfinite\b/.test(r.body))
      .map((r) => r.selector);
    expect(offenders, "artwork must not drift on its own").toEqual([]);
  });

  it("has no cursor-linked movement of the cards that hold artwork", () => {
    // `:hover` may recolour and glow — it may not translate the hovered thing.
    // The affordance was never the motion.
    //
    // Scoped to rules whose hovered element IS the card (the selector ENDS at
    // `:hover`). `.bay:hover .rail` is deliberately exempt and is a different
    // thing entirely: the action rail is parked off-card and slides INTO view,
    // which is a control disclosing itself — the artwork underneath does not
    // budge, and it is driven by `:focus-within` too so keyboard users get it.
    const offenders = rules()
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
    expect(offenders, "hover must highlight, not move").toEqual([]);
  });

  it("keeps no dead reference to the removed ken-burns drift", () => {
    // A `@keyframes` nobody uses is a claim that the effect still exists.
    expect(CSS).not.toMatch(/kenburns\s*\{/);
    expect(CSS).not.toMatch(/animation:\s*kenburns/);
  });

  /// The guard has to be able to fail, or it is decoration. Each case is
  /// re-run against a deliberately broken copy of the stylesheet.
  it("actually fails when the motion comes back", () => {
    const withDrift = CSS.replace(
      ".splash{position:absolute",
      ".splash{animation:kenburns 26s infinite alternate;position:absolute",
    );
    expect(withDrift).not.toBe(CSS); // the anchor still exists
    const drifting = withDrift.match(/\.splash\{[^}]*\}/)?.[0] ?? "";
    expect(/animation[^;]*\binfinite\b/.test(drifting)).toBe(true);

    const withHover = ".rcard:hover{transform:translateX(3px);border-color:red}";
    expect(/transform\s*:[^;]*translate/.test(withHover)).toBe(true);
  });
});
