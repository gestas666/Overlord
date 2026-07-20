import { beforeEach, describe, expect, it, vi } from "vitest";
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
