# DROVER HERO-SELECT + LOADOUT — Buildable Patterns Doc

Build-ready spec for a hero-select + loadout screen using real cinematic persona splash art and a real loadout model (runtime / model / doctrine / perks / gear / subagents + missions-completed LEVELING). Merged from four AAA references (Valorant, Overwatch 2, LoL/Dota champ select, Destiny 2, Diablo IV, Apex). The "AAA feel" is ~70% typography + dark-field-with-surgical-glow — **not** exotic assets. Drive every per-hero color from one CSS var `--accent`.

---

## 1. HERO-SELECT ANATOMY (regions · grid · focal hierarchy)

3-zone horizontal split over a full-bleed dark stage, thin header, thin footer log. 12-col mental model at 1440–1920 wide.

- **A · Roster rail** — left edge, **16–22% width**. Vertical scrolling column of small square persona portraits, grouped/sortable by role/class (e.g. Duelist/Initiator/Controller/Sentinel → for drover: your agent classes). Locked/unavailable personas dimmed + desaturated (`grayscale(1) brightness(.5)`). Always visible; this is "the hand."
- **B · Feature splash stage** — center, **45–58% width**. The big cinematic persona render, full-height, art **bleeds off top and bottom**. Eye lands here first (largest, brightest, highest-contrast, rim-lit on dark). Push it **slightly off-center (rule-of-thirds)**, eyeline on the left third-line, so the right gutter breathes for panel C. Never dead-center — reads flat/cheap. Persona name in huge condensed caps at the base.
- **C · Detail / loadout panel** — right, **26–34% width**. Semi-opaque dark glass panel floating over the stage edge: name, role tag, ability/kit rows, stats, gear/perk slots, level+XP, LOCK-IN CTA.
- **D · Header / objective bar** — full width, **48–64px**, top. Left = mission/map name + thumbnail chip; center = phase title ("SELECT YOUR AGENT") + **countdown timer** (big tabular numerals, second focal point — pulses/reddens under 10s); right = mode/round info.
- **E · Footer / squad log** — thin strip, bottom (optional). Horizontal row of **team slots** that fill with each teammate's persona as they hover, then flash **green + "LOCKED"** on lock-in. Empty slots = angular outlined frames. Also holds prompt hints (`[F] Lock In` `[ESC] Back`).

**Focal hierarchy / eye path:** (1) big splash → (2) persona name → (3) timer/CTA → (4) ability + stat rows → (5) roster rail → (6) squad log. Build the contrast ladder to match: the splash is the **only** fully-saturated, fully-lit object; everything else is desaturated chrome. Spend the motion/glow budget in this exact priority order.

**Copyable grid skeleton:**
```css
.select{display:grid;height:100vh;
  grid-template-columns: 20% 1fr 30%;   /* rail · stage · detail */
  grid-template-rows: 56px 1fr 96px;     /* header · body · log */
  grid-template-areas:"header header header" "roster stage detail" "log log log";}
```
Stage = layered absolute divs: `bg-location → vignette → splash → scrim → name`.

---

## 2. LOADOUT / CHARACTER-SHEET ANATOMY (panel C, stacked top→bottom)

The right panel is the reusable pattern. Map drover's model onto it:

1. **Identity block** — persona name (huge, uppercase), **role/class tag + icon**, one-line doctrine descriptor.
2. **Build slots (the drover kit)** — `runtime · model · doctrine` as **framed equip slots** (distinct beveled frame = "equipped," not innate). Fixed-ratio squares, angular clipped corners, corner keybind/tier tab, small level/power number bottom-right. Empty = dim outline + ghost icon + dashed border + faint `+`; filled = icon inside a **rarity-colored frame**.
3. **Ability / kit rows** — one row per ability: `[square icon] Ability Name … [keybind chip] [cost/cooldown]`. Icon left, name+desc center, keybind/cost right. 1px hairline dividers between rows. Hover expands description / plays preview (OW2 pattern).
4. **Perk fork (tiered build)** — two-tier branching selector (OW2 model): **Minor tier** (2 option cards side-by-side, thin neutral frame, small upgrade chips) → **Major tier** (2 bigger "meta-defining" cards, thicker accent frame + inner glow). Shape = **2×2 / branch fork**: pick 1-of-2 at each tier. Selected card gets accent border + glow.
5. **Subagents** — a small square grid of subagent tiles (like an inventory row / squad chips), each a portrait cell with rarity frame + a count/status badge.
6. **Stat block** — 4–6 named stats as **segmented pip bars** (`● ● ● ○ ○`) preferred over smooth bars (reads more "game"); or labeled numeric rows with thin fill track. Show green ↑ / red ↓ delta arrows vs. current when hovering a replacement (Destiny pattern).
7. **Level + XP (missions-completed leveling)** — thin horizontal XP bar (2–4px) pinned under the name or across the panel bottom; **level number in a chamfered plate / circular badge** at the left end, "next unlock" ghost at the right. Battle-pass-style **segmented track** of mission nodes is on-trend. Fill = bright accent gradient with a **brighter leading edge**.
8. **LOCK-IN CTA** — full-width primary button, bottom-anchored, angular, high-saturation accent fill. The **loudest element only after a persona is chosen** — disabled/ghosted before.

**Tier / rarity frame language** (encode with frame color + inner glow + textured backing, keep item art neutral): Common gray · Uncommon green · Rare blue · Epic/Legendary purple → gold. Higher tier = color on the item-name text, slot border, tooltip header, + a drop beam. Legendary/gold = slow animated conic/`background-position` shimmer. Every inventory cell **identical size** (D4's cleanest structural decision — no Tetris grid).

---

## 3. FRAMING & COMPOSITION of character art

- **Feature splash = full-bleed, un-framed.** Persona as a cutout PNG (or render) composited over a dimmed **location-relevant background** (cheap depth vs flat color). Crop at knees/thighs (or waist-up for portrait framing); bleed off top+bottom so it feels bigger than the screen. Head near the top third.
- **Roster/squad portraits = tight bust crop** (shoulders-up), square/hex tiles, centered, high-contrast, single-color rim, consistent framing so the grid reads as a system. **Ship two crops per persona: one wide feature splash + one square face crop** (mirror LoL's `splash` vs `loading` assets).
- **Vignette (mandatory):** radial dark gradient edges→corners keeps the persona spotlit and the corners readable for UI text.
- **Rim / edge light — the single biggest "AAA vs cheap" tell:** fake a colored back-glow in the persona's signature color hugging the silhouette to separate it from the dark stage. On a cutout PNG use a layered `drop-shadow` filter (tight + wide).
- **Legibility over art — never body text on busy art.** Use: (a) panel C = semi-opaque dark glass (`rgba(8,12,18,.72)` + `backdrop-filter: blur`); (b) bottom-up gradient scrim behind any text on the splash; (c) subtle dark `text-shadow` on light art areas. Text lives in the dark side gutters where the vignette is heaviest.
- **Depth via parallax layers:** background plate (far) / persona (mid) / UI panels + FX (near), each moving at a different rate on pointer-move. Paperdoll/build view keeps the persona cooler/desaturated so colorful gear slots pop.

---

## 4. TYPOGRAPHY (AAA feel with system/free fonts only)

The feel comes from **case + tracking + weight contrast**, not the typeface. Pair one condensed display face + one neutral UI sans.
- **Display face (Tungsten/Beaufort role):** Oswald, Saira Condensed, Bebas Neue, Teko, or Barlow Condensed. **UI body:** Barlow, Rajdhani, Chakra Petch (tactical FUI), or system Inter/Roboto.
- **Persona names / titles:** 700–900 weight, **UPPERCASE**, condensed, **huge (48–96px)**, tight or slightly-negative tracking on the big display.
- **Micro-labels** ("SELECT YOUR AGENT", "ABILITIES", role names, keybinds): tiny (10–13px), UPPERCASE, **wide tracking `0.15–0.25em`**, medium weight, reduced opacity (60–75%). This tiny-wide-tracked-caps overline is **the single biggest cheap AAA tell.** Add a thin rule or corner bracket beside it = instant tactical readout.
- **Body / descriptions:** sentence case, regular weight, 13–16px, `line-height 1.4`, muted (~70% white).
- **Numbers (timer/stats):** `font-variant-numeric: tabular-nums` so they don't jitter.
- **Scale contrast is the system:** dramatic jump between huge display and small labels; avoid mid-size type and mid-weights. Only two cases (wide-tracked caps + sentence), two–three weights.

---

## 5. COLOR & LIGHT

- **Base:** near-black desaturated cool charcoal/navy, **never pure `#000`** (`#0A0E14`–`#141821`). ~90% of screen stays neutral so accents pop.
- **Signature-color-per-hero:** each persona owns one accent driving **everything** — rim light, ability icon glow, selection frame, underline bars, name accent, XP fill, ambient bg glow, CTA. Store as `--accent` on the stage element and swap on selection → free "bespoke per persona" with zero extra art.
- **Faction/state tints:** ally/self = blue/cyan, enemy = red, **lock state = green**.
- **Holographic / scanline / glow — premium not gaudy:**
  - Glows are **tight and low-alpha, layered** (small crisp inner + wide faint outer), never a fat blurry neon smear. Glow only the **one focal/selected** element.
  - Scanlines very low opacity (2–6%), fine — texture, not decoration.
  - Accent used surgically: edges, 1px rules, key icons, CTA. Saturation cap ~80%; no pure-white backgrounds — off-white/dark surfaces only.
  - Thin 1px lines, decorative corner brackets, tick marks, small index numbers = "operating something powerful," cheaply.
- **Premium rule:** desaturate everything except the accent; thin bright lines beat big colored fills; let glow bleed onto dark bg, never onto white. Gaudy = many saturated fills competing + uniform glow everywhere.

---

## 6. MOTION (expensive vs cheap)

**Expensive — build these:**
- **Splash reveal (on hover/select):** art fades + scales `1.04→1.0`, slides up ~12px, 350–500ms `cubic-bezier(.16,1,.3,1)` (ease-out-expo); a one-shot **light-sweep** (diagonal gradient band) crosses the figure; name **staggers in** 60–120ms after the art.
- **Selection swap:** old persona slides/fades out one way, new in from the other; `--accent` transitions (bg/border/glow together, ~200ms); panel rows **stagger-cascade** (fade-up 16px, 40–60ms apart). **Stagger is the key juice — never animate a block as one lump.**
- **Lock-in (the money moment, loudest animation):** squad slot flashes green; a **ring/pulse expands** out of the portrait; portrait snaps to full color + **scale-pop `1.0→1.06→1.0`**; brief screen-edge accent flash. Sound-synced "clunk" feel.
- **XP / perk-bar fill:** eased width transition, **brighter leading edge**, soft pulse + **tier-unlock flash** on complete; segmented bars fill pip-by-pip with tiny stagger; numbers can roll up.
- **Ambient / idle:** slow mouse-reactive parallax (bg moves less than persona, ±6–8px), drifting particles/dust, breathing glow on the selected accent (opacity .7↔1.0 over 3–4s), faint scanline drift. Tiny amplitude.
- **Timer:** subtle scale-punch each second; under 10s shift red + faster pulse.

**Timing cheat-sheet:** hover/press 50–100ms · UI feedback 100–200ms · panel transitions 200–300ms · splash reveal 400–600ms · lock-in 500–800ms. Enter = ease-out, exit = ease-in, drawers = ease-in-out.

**Cheap — avoid:** uniform linear fades at one duration everywhere; whole-page/whole-block fades with no stagger; bouncy overshoot on *everything* (spice, not base); slow (>800ms) transitions on frequent interactions; spinning loaders; rainbow/animated-gradient idle borders; letter-by-letter typewriter on body; jittery non-tabular numbers; layout-shifting/reflow animations. Animate only `transform`/`opacity`/`filter`; respect `prefers-reduced-motion` (kill sweeps, keep instant state changes).

---

## 7. CONCRETE CSS RECIPES

```css
:root{
  --bg:#0a0d12; --panel:rgba(18,22,30,.72); --line:rgba(255,255,255,.08);
  --ink:#e8ecf2; --muted:rgba(232,236,242,.6);
  --accent:#ff7a2f;                        /* swap per persona */
  --ease:cubic-bezier(.16,1,.3,1);
}

/* Vignette + bottom text scrim over splash */
.stage::after{content:"";position:absolute;inset:0;pointer-events:none;
  background:
    radial-gradient(120% 90% at 52% 40%, transparent 42%, rgba(0,0,0,.85) 100%),
    linear-gradient(to top, rgba(6,10,16,.92) 0%, transparent 45%);}
.stage{box-shadow:inset 0 0 200px rgba(0,0,0,.9);}

/* Rim-light / accent halo on cutout PNG (tight + wide = real rim, not a blob) */
.hero-cutout{filter:drop-shadow(0 0 24px var(--accent)) drop-shadow(0 0 4px var(--accent));}

/* Angular / chamfered sci-fi frame (notched corners) */
.panel,.slot,.tile{--n:14px;
  clip-path:polygon(var(--n) 0,100% 0,100% calc(100% - var(--n)),
                    calc(100% - var(--n)) 100%,0 100%,0 var(--n));}
.panel{background:var(--panel);backdrop-filter:blur(10px);border:1px solid var(--line);}

/* Tier/rarity frame (border + inner glow + backing, all from one var) */
.item[data-tier]{--t:#888;border:1px solid var(--t);
  box-shadow:inset 0 0 12px color-mix(in srgb,var(--t) 30%,transparent),
             0 0 8px color-mix(in srgb,var(--t) 25%,transparent);
  background:radial-gradient(circle at 50% 30%,color-mix(in srgb,var(--t) 18%,transparent),transparent 70%),#12151d;}
.item[data-tier="common"]{--t:#8a8f98}   .item[data-tier="rare"]{--t:#4aa3ff}
.item[data-tier="epic"]{--t:#a06bff}     .item[data-tier="legendary"]{--t:#f0a924}

/* Scanline / holo overlay */
.holo::after{content:"";position:absolute;inset:0;pointer-events:none;opacity:.05;
  background:repeating-linear-gradient(0deg,#fff 0 1px,transparent 1px 3px);
  mix-blend-mode:overlay;}

/* Focal-only glow (crisp ring + soft near + faint far) */
.selected{box-shadow:0 0 0 1px var(--accent),
  0 0 24px color-mix(in srgb,var(--accent) 45%,transparent),
  0 0 60px -8px var(--accent);}
.accent{color:var(--accent);text-shadow:0 0 8px color-mix(in srgb,var(--accent) 60%,transparent);}

/* Segmented stat pips (flex of divs; filled get accent) */
.pips{display:flex;gap:3px}
.pip{flex:1;height:6px;background:rgba(255,255,255,.12);
  clip-path:polygon(3px 0,100% 0,calc(100% - 3px) 100%,0 100%)}
.pip.on{background:var(--accent);box-shadow:0 0 6px var(--accent)}

/* XP bar with bright leading edge */
.xp{height:3px;background:rgba(255,255,255,.1)}
.xp>i{display:block;height:100%;width:var(--pct);
  background:linear-gradient(90deg,color-mix(in srgb,var(--accent) 50%,transparent),var(--accent));
  box-shadow:0 0 8px var(--accent);transition:width .8s var(--ease)}

/* Corner bracket (TL) — cheap pseudo-element */
.bracket::before{content:"";position:absolute;top:0;left:0;width:12px;height:12px;
  border-top:1px solid var(--accent);border-left:1px solid var(--accent)}

/* Staggered reveal (set --i per child) */
.row{opacity:0;transform:translateY(14px);
  animation:fadeUp .4s var(--ease) forwards;animation-delay:calc(var(--i)*45ms)}
@keyframes fadeUp{to{opacity:1;transform:none}}

/* Light-sweep on reveal */
.reveal::before{content:"";position:absolute;inset:0;pointer-events:none;
  background:linear-gradient(105deg,transparent 40%,rgba(255,255,255,.22) 50%,transparent 60%);
  transform:translateX(-120%);animation:sweep .6s ease-out}
@keyframes sweep{to{transform:translateX(120%)}}

/* Lock-in ring pulse (on .locked) */
.locked::after{content:"";position:absolute;inset:0;border-radius:inherit;
  border:2px solid var(--accent);animation:ring .5s ease-out forwards}
@keyframes ring{from{transform:scale(1);opacity:1}to{transform:scale(2.4);opacity:0}}

/* Parallax (JS sets --mx/--my from pointer, rAF-throttled) */
.layer-bg{transform:translate3d(calc(var(--mx)*-6px),calc(var(--my)*-4px),0)}
.layer-hero{transform:translate3d(calc(var(--mx)*-14px),calc(var(--my)*-10px),0) scale(1.05)}

/* Roster hover-lift / unavailable */
.roster-tile{transition:140ms ease-out}
.roster-tile:hover{transform:translateY(-4px) scale(1.03);border-color:var(--accent);filter:brightness(1.1)}
.roster-tile[aria-disabled]{filter:grayscale(1) brightness(.5)}

@media(prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}
```
Angular stroked border: stack two clipped boxes (outer accent, inner bg, 1–2px offset). Glass panel: `--panel` + `backdrop-filter:blur(10px)` + 1px `--line`.

---

## 8. DO / DON'T — reading AAA vs "web dashboard with rounded rectangles"

**DO**
- Near-black desaturated base; ~90% neutral, one glowing accent per persona via `--accent`.
- Vignette + colored rim-light on the splash (the biggest premium tell).
- Tiny UPPERCASE labels with wide tracking + thin rules/corner brackets.
- Condensed heavy display type, huge scale, dramatic size jump to small labels.
- `clip-path` chamfered/notched frames on slots, panels, buttons, CTA.
- Segmented pip stat bars; rarity carried by frame color + inner glow + backing.
- Ship two crops per persona (wide splash + square face); legibility via gradient scrims, never opaque boxes.
- Stagger every multi-element reveal; spend motion budget on splash reveal + lock-in.
- Tabular numerals; animate only transform/opacity/filter; honor `prefers-reduced-motion`.
- Off-center the hero splash (rule-of-thirds).

**DON'T**
- Rounded corners everywhere, drop-shadow cards floating on light gray, pure `#000` or pure `#fff` fills.
- Body text directly on busy art; opaque boxes instead of scrims.
- Many saturated colors competing; fat blurry neon glow bloom on hover; glow on everything.
- Mid-weight, mid-size type; sentence-case labels; no letter-spacing.
- `transition: all .3s` linear on everything; uniform whole-block fades; bouncy overshoot as the base; spinners; rainbow idle borders; typewriter body text.
- Dead-center symmetric hero shot (symmetry only for the paperdoll/build view).
- Rarity badge slapped on top of the item art (put it beside/below).

**Build priorities if you ship one thing:** dark near-mono base + one `--accent` var · vignette + rim-light splash · tiny wide-tracked caps · chamfered slots with rarity border/glow · segmented pips · staggered reveal + focal-only glow + a punchy lock-in. That combo reproduces the AAA feel with no art pipeline or exotic fonts.
