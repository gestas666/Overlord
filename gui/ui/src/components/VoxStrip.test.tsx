import { readFileSync } from "node:fs";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import VoxStrip from "./VoxStrip";
import { useGui } from "../store";

const setAnnouncerMuted = vi.fn(async (m: boolean) => {
  useGui.getState().setVoxMuted(m);
});
const announcerStatus = vi.fn(async () => ({ available: true, reason: null, muted: false }));
const personaImage = vi.fn(async (_cls: string) => "data:image/png;base64,AA");
vi.mock("../api", () => ({
  setAnnouncerMuted: (m: boolean) => setAnnouncerMuted(m),
  announcerStatus: () => announcerStatus(),
  personaImage: (cls: string) => personaImage(cls),
}));

const strip = () => document.querySelector(".vox") as HTMLElement;

describe("VoxStrip", () => {
  beforeEach(() => {
    useGui.getState().reset();
    setAnnouncerMuted.mockClear();
    announcerStatus.mockClear();
    personaImage.mockClear();
  });

  it("renders READY with a standing-by placeholder", () => {
    render(<VoxStrip />);
    expect(strip().dataset.state).toBe("ready");
    expect(screen.getByText(/ready/i)).toBeInTheDocument();
  });

  it("renders SPEAKING with the live utterance", () => {
    render(<VoxStrip />);
    // Store mutations that land after the initial render (i.e. not driven by
    // a userEvent-dispatched DOM event) must be wrapped in act() so React
    // flushes the resulting re-render before the assertion below runs — a
    // bare synchronous call leaves the DOM on its pre-update snapshot.
    act(() => {
      useGui.getState().applyAnnounce({
        id: 1, state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
        agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1,
      });
    });
    expect(strip().dataset.state).toBe("speaking");
    expect(screen.getByText("Coder. Lease expired.")).toBeInTheDocument();
  });

  it("renders OFFLINE with the reason as a title", () => {
    render(<VoxStrip />);
    act(() => {
      useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    });
    expect(strip().dataset.state).toBe("offline");
    expect(strip().getAttribute("title")).toContain("agent-voice is disabled");
  });

  it("carries the live state and last utterance in the title outside OFFLINE, not a static caption (MUST-FIX 4 / VOX-N08)", () => {
    // The narrow-window collapse (theme.css, VOX-N10) visually hides `.txt`
    // below 1400px and relies on this `title` as the promised fallback —
    // jsdom has no matchMedia so the collapse itself cannot be pinned here,
    // but the title's CONTENT is plain React state and is fully testable.
    // Before the fix this was always the static "Open the voice log" text
    // outside OFFLINE, carrying neither the state word nor the utterance.
    render(<VoxStrip />);
    expect(strip().getAttribute("title")).toBe("VOX READY — standing by");

    act(() => {
      useGui.getState().applyAnnounce({
        id: 1, state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
        agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1,
      });
    });
    expect(strip().getAttribute("title")).toBe("VOX SPEAKING — Coder. Lease expired.");

    act(() => {
      useGui.getState().setVoxMuted(true);
    });
    expect(strip().getAttribute("title")).toBe("VOX MUTED — Coder. Lease expired.");
  });

  it("the mute control is a labeled aria-pressed button that round-trips", async () => {
    render(<VoxStrip />);
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    expect(btn).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(btn);
    expect(setAnnouncerMuted).toHaveBeenCalledWith(true);
    expect(strip().dataset.state).toBe("muted");
    // Pin the icon-swap hook itself, not just the derived state: theme.css
    // keys the entire speaker-on/speaker-off swap off data-muted, so a
    // regression that drops this attribute would show the un-muted icon in
    // the MUTED state (the exact misreporting VOX-N03 exists to prevent).
    expect(strip().dataset.muted).toBe("true");
    expect(
      screen.getByRole("button", { name: /unmute announcer/i }),
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("the utterance line is an aria-live region so the announcer works with sound off", () => {
    render(<VoxStrip />);
    const line = document.querySelector(".vox .line") as HTMLElement;
    expect(line.getAttribute("aria-live")).toBe("polite");
  });

  it("probes announcer status once on mount and never again on state changes (VOX-N05)", () => {
    render(<VoxStrip />);
    expect(announcerStatus).toHaveBeenCalledTimes(1);
    act(() => {
      useGui.getState().applyAnnounce({
        id: 2, state: "speaking", utterance: "hi", verb: "hi",
        agent: "coder-1", severity: "info", suppressed_reason: null, ts: 1,
      });
    });
    act(() => {
      useGui.getState().setVoxMuted(true);
    });
    act(() => {
      useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    });
    // Re-renders driven by every kind of vox state change must not re-probe —
    // a missing agent-voice binary must never become a per-tick subprocess
    // probe.
    expect(announcerStatus).toHaveBeenCalledTimes(1);
  });

  it("the strip root carries no button role, so the mute control and aria-live line are not pruned as a role=button's presentational children", () => {
    render(<VoxStrip />);
    const el = strip();
    // WAI-ARIA specifies role="button" as "Children Presentational: True" —
    // an ancestor with that role prunes its descendants (the mute button's
    // role/name/aria-pressed, and the aria-live .line region) out of the
    // accessibility tree. Testing Library's getByRole reads an element's own
    // role and does not model that pruning, so this must check the DOM
    // structure directly rather than rely on getByRole alone.
    expect(el).not.toHaveAttribute("role");
    expect(el).not.toHaveAttribute("tabindex");
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    expect(btn.closest('[role="button"]')).toBeNull();
    const line = document.querySelector(".vox .line") as HTMLElement;
    expect(line.closest('[role="button"]')).toBeNull();
  });

  it("Enter and Space on the mute button toggle mute without also opening the log", async () => {
    const onOpenLog = vi.fn();
    render(<VoxStrip onOpenLog={onOpenLog} />);
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    btn.focus();

    await userEvent.keyboard("{Enter}");
    expect(setAnnouncerMuted).toHaveBeenCalledWith(true);
    expect(onOpenLog).not.toHaveBeenCalled();

    // Space is the riskier half: a native <button> activates on keyup, unlike
    // Enter which fires on keydown, so a regression that changed how the
    // click is guarded could pass an Enter-only test and still double-fire
    // (or fail to fire) on Space.
    setAnnouncerMuted.mockClear();
    await userEvent.keyboard(" ");
    expect(setAnnouncerMuted).toHaveBeenCalledWith(false);
    expect(onOpenLog).not.toHaveBeenCalled();
  });

  it("clicking the strip opens the log", async () => {
    const onOpenLog = vi.fn();
    render(<VoxStrip onOpenLog={onOpenLog} />);
    await userEvent.click(strip());
    expect(onOpenLog).toHaveBeenCalledTimes(1);
  });

  it("the log is reachable via a focusable, keyboard-activatable control, not only a mouse click on the strip", async () => {
    // Review finding (Task 16): the outer .vox is a role-less, tabindex-less
    // div by design (see the note above the mute button on why it is not
    // role="button"), so a keyboard-only or screen-reader operator needs a
    // real, separately focusable control to reach the Voice Log.
    const onOpenLog = vi.fn();
    render(<VoxStrip onOpenLog={onOpenLog} />);
    const btn = screen.getByRole("button", { name: /open voice log/i });
    btn.focus();
    await userEvent.keyboard("{Enter}");
    // Exactly once: a click on this button also bubbles toward the outer
    // div's own onClick unless stopPropagation is honored, which would
    // double-toggle the popover (open, then immediately close) for a single
    // keypress.
    expect(onOpenLog).toHaveBeenCalledTimes(1);
  });

  it("re-fetches the announcer face when the workspace lands after mount, instead of caching a permanent empty chip", () => {
    render(<VoxStrip />);
    expect(personaImage).toHaveBeenCalledTimes(1);
    act(() => {
      useGui.setState({ workspace: "/ws" });
    });
    expect(personaImage).toHaveBeenCalledTimes(2);
  });

  it("does not re-fetch the announcer face on a workspace change once it is already cached", () => {
    render(<VoxStrip />);
    act(() => {
      useGui.getState().setPersona("__vox__", "data:image/png;base64,AA");
    });
    personaImage.mockClear();
    act(() => {
      useGui.setState({ workspace: "/ws" });
    });
    // The other workspace test never populates the cache, so it can't tell
    // the `if (!personas[VOX_AVATAR_KEY])` guard apart from no guard at all —
    // without it, this fetch would fire on every workspace change forever.
    expect(personaImage).not.toHaveBeenCalled();
  });

  it("renders the announcer face once persona_image resolves and is stored (VOX-F09)", () => {
    render(<VoxStrip />);
    act(() => {
      useGui.getState().setPersona("__vox__", "data:image/png;base64,AA");
    });
    const img = document.querySelector(".vox .face img") as HTMLImageElement | null;
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toBe("data:image/png;base64,AA");
    // alt="" is deliberate — the face is decorative chrome, its state is
    // already conveyed by the .lab text and aria-live .line.
    expect(img?.getAttribute("alt")).toBe("");
  });

  it("re-probes announcer status when a mute call fails, instead of leaving a stale status reported", async () => {
    setAnnouncerMuted.mockImplementationOnce(async () => {
      throw new Error("ipc down");
    });
    render(<VoxStrip />);
    announcerStatus.mockClear(); // isolate the post-failure call from the mount-time probe
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    await userEvent.click(btn);
    await waitFor(() => expect(announcerStatus).toHaveBeenCalledTimes(1));
  });
});

// Review findings (Task 16, Critical + Important): jsdom has no layout
// engine, so it can't reproduce the pixel-overflow the reviewer measured in
// a real browser — but jsdom's `getComputedStyle` DOES run the real CSS
// cascade (via nwsapi/cssstyle) against an actual `<style>` tag, which is
// exactly what these two bugs are: cascade/specificity defects, not layout
// defects. Loading the real, shipped theme.css (not a hand-copied excerpt,
// so a future edit to either file can't silently drift the other out of
// sync) and reading `getComputedStyle` off the real rendered component
// catches both without a browser.
describe("VoxStrip CSS regressions against the real theme.css (Task 16 review)", () => {
  const themeCss = readFileSync(path.resolve(__dirname, "../theme.css"), "utf8");
  let styleEl: HTMLStyleElement;

  beforeEach(() => {
    // Same reset the outer "VoxStrip" describe block does in its own
    // beforeEach (line 24) — that one is scoped to this file's first block
    // only, so without repeating it here this block silently depends on
    // whatever store state the last test above happened to leave behind
    // (e.g. the first test below locates the `.txt` wrapper via the
    // "standing by" placeholder, which only renders while `voxLine` is
    // still null).
    useGui.getState().reset();
    styleEl = document.createElement("style");
    styleEl.textContent = themeCss;
    document.head.appendChild(styleEl);
  });

  afterEach(() => {
    styleEl.remove();
  });

  it("the strip's text column is not named `body`, so it can never collide with the app-shell's global `.body{display:grid}` rule", () => {
    render(<VoxStrip />);
    // The literal regression: theme.css:171 defines an app-shell rule
    // `.body{grid-area:body;display:grid;grid-template-columns:246px 1fr}`
    // that matches ANY element with class "body" on the page, not just the
    // shell's own body column. VoxStrip used to render its text wrapper as
    // `<div className="body">`, which the app-shell rule silently turned
    // into a 2-column grid: the `.lab` row pinned to a rigid 246px track
    // (overflowing its parent) and `.line` — the announcer's utterance —
    // collapsed to the 0px track, i.e. invisible, below ~1600px viewport
    // width. Guard the exact fix (the rename) directly.
    expect(strip().querySelector(".body")).toBeNull();

    // And confirm the fix actually neutralises the collision mechanism, not
    // just the class name: the real text-wrapper element must resolve as a
    // normal block box, not the app-shell's grid.
    const txt = screen.getByText(/standing by/i).parentElement as HTMLElement;
    const cs = getComputedStyle(txt);
    expect(cs.display).not.toBe("grid");
    expect(cs.gridTemplateColumns).not.toBe("246px 1fr");
  });

  // A synthetic test that built `<div class="vox"><div class="body">` and
  // asserted it resolves to the app-shell's `display:grid;grid-template-
  // columns:246px 1fr` used to live here, to "prove" the collision mechanism
  // is real. Deliberately removed (review finding, round 2): it exercised no
  // production code, only the app-shell's unscoped `.body{...}` rule
  // (theme.css:171) that VoxStrip does not own. The right long-term fix for
  // that global rule is to scope it (e.g. `.app > .body`) — at which point
  // this test would fail red even though nothing is broken and VoxStrip is
  // still correctly named `.txt`. The two assertions in the test above (no
  // `.body` descendant of `.vox`, and the real `.txt` wrapper resolves as a
  // normal block box) already cover the regression this fix guards against
  // without booby-trapping a future, unrelated cleanup of that rule.

  it("the strip has no flex-grow, so it cannot swallow the tablist's auto-margin centering space at wide viewports", () => {
    render(<VoxStrip />);
    const cs = getComputedStyle(strip());
    // flex-grow is resolved before auto-margin distribution: a non-zero
    // grow here lets .vox eat 100% of the header row's free space at wide
    // viewports (measured 736px @1920, 1376px @2560 with `flex:1 1 368px`),
    // starving `.tabs{margin-left:auto;margin-right:auto}` of any space to
    // center in. 368px is the design width (gui/design/vox-strip.html); the
    // strip may still shrink (flex-shrink:1) to cure the ~80px overflow
    // measured at 1440px, it must just never grow past its preferred size.
    expect(cs.flexGrow).toBe("0");
    expect(cs.flexShrink).toBe("1");
    expect(cs.flexBasis).toBe("368px");
  });
});
