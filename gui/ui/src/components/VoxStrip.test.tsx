import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import VoxStrip from "./VoxStrip";
import { useGui } from "../store";

const setAnnouncerMuted = vi.fn(async (m: boolean) => {
  useGui.getState().setVoxMuted(m);
});
vi.mock("../api", () => ({
  setAnnouncerMuted: (m: boolean) => setAnnouncerMuted(m),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  personaImage: vi.fn(async () => "data:image/png;base64,AA"),
}));

const strip = () => document.querySelector(".vox") as HTMLElement;

describe("VoxStrip", () => {
  beforeEach(() => {
    useGui.getState().reset();
    setAnnouncerMuted.mockClear();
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
    expect(
      screen.getByRole("button", { name: /unmute announcer/i }),
    ).toHaveAttribute("aria-pressed", "true");
  });

  it("the utterance line is an aria-live region so the announcer works with sound off", () => {
    render(<VoxStrip />);
    const line = document.querySelector(".vox .line") as HTMLElement;
    expect(line.getAttribute("aria-live")).toBe("polite");
  });
});
