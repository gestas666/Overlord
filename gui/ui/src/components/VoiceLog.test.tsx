import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import VoiceLog from "./VoiceLog";
import { useGui } from "../store";
import type { Announce } from "../types";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => "data:image/jpeg;base64,AA") }));

// `id` is a required field of `Announce` (Phase D reconciliation: the
// monotonic announce/announce_done correlation id) — the brief's factory
// predates that field, so it is added here to keep this a valid `Announce`.
const row = (over: Partial<Announce>): Announce => ({
  id: 1, state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
  agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1, ...over,
});

describe("VoiceLog", () => {
  beforeEach(() => useGui.getState().reset());

  it("lists spoken rows newest-first", () => {
    useGui.getState().applyAnnounce(row({ utterance: "first" }));
    useGui.getState().applyAnnounce(row({ utterance: "second" }));
    render(<VoiceLog />);
    const rows = document.querySelectorAll(".log .row");
    expect(rows[0].textContent).toContain("second");
  });

  it("marks a suppressed row with its reason and does not present it as spoken", () => {
    useGui.getState().applyAnnounce(
      row({ state: "suppressed", suppressed_reason: "already announced (onset dedupe)" }),
    );
    render(<VoiceLog />);
    const r = document.querySelector(".log .row") as HTMLElement;
    expect(r.classList.contains("suppressed")).toBe(true);
    expect(r.textContent).toContain("already announced (onset dedupe)");
  });

  it("shows running spoken and suppressed counts", () => {
    useGui.getState().applyAnnounce(row({}));
    useGui.getState().applyAnnounce(row({ state: "suppressed", suppressed_reason: "muted" }));
    useGui.getState().applyAnnounce(row({ state: "suppressed", suppressed_reason: "muted" }));
    render(<VoiceLog />);
    expect(screen.getByText(/1 spoken · 2 suppressed/)).toBeInTheDocument();
  });

  it("renders an empty state rather than a bare panel", () => {
    render(<VoiceLog />);
    expect(screen.getByText(/nothing announced yet/i)).toBeInTheDocument();
  });
});
