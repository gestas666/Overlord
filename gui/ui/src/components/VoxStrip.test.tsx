import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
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

  it("the strip is a keyboard-reachable button that opens the log on Enter/Space", async () => {
    const onOpenLog = vi.fn();
    render(<VoxStrip onOpenLog={onOpenLog} />);
    const el = strip();
    expect(el).toHaveAttribute("role", "button");
    expect(el).toHaveAttribute("tabindex", "0");
    expect(el).toHaveAccessibleName();

    el.focus();
    expect(el).toHaveFocus();

    await userEvent.keyboard("{Enter}");
    expect(onOpenLog).toHaveBeenCalledTimes(1);

    await userEvent.keyboard(" ");
    expect(onOpenLog).toHaveBeenCalledTimes(2);
  });

  it("Enter/Space on the mute button toggles mute without also opening the log", async () => {
    const onOpenLog = vi.fn();
    render(<VoxStrip onOpenLog={onOpenLog} />);
    const btn = screen.getByRole("button", { name: /mute announcer/i });
    btn.focus();
    await userEvent.keyboard("{Enter}");
    expect(setAnnouncerMuted).toHaveBeenCalledWith(true);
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
});
