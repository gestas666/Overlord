import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import VoiceLog from "./VoiceLog";
import { useGui, VOX_LOG_CAP } from "../store";
import type { Announce } from "../types";

const personaImage = vi.fn(async (_key: string) => "data:image/jpeg;base64,AA");
vi.mock("../api", () => ({ personaImage: (key: string) => personaImage(key) }));

// `id` is a required field of `Announce` (Phase D reconciliation: the
// monotonic announce/announce_done correlation id) — the brief's factory
// predates that field, so it is added here to keep this a valid `Announce`.
const row = (over: Partial<Announce>): Announce => ({
  id: 1, state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
  agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1, ...over,
});

describe("VoiceLog", () => {
  beforeEach(() => {
    useGui.getState().reset();
    personaImage.mockClear();
  });

  it("lists spoken rows newest-first", () => {
    useGui.getState().applyAnnounce(row({ utterance: "first" }));
    useGui.getState().applyAnnounce(row({ utterance: "second" }));
    render(<VoiceLog />);
    const rows = document.querySelectorAll(".log .row");
    expect(rows[0].textContent).toContain("second");
  });

  it("marks a suppressed row with its reason and does not present it as spoken", () => {
    // "cooldown coalesced" (not "onset dedupe" — MUST-FIX 3 removed that
    // reason as unreachable dead code; this fixture must only use a reason
    // string that can actually ship, see announcer.rs's Suppress enum).
    useGui.getState().applyAnnounce(
      row({ state: "suppressed", suppressed_reason: "cooldown coalesced" }),
    );
    render(<VoiceLog />);
    const r = document.querySelector(".log .row") as HTMLElement;
    expect(r.classList.contains("suppressed")).toBe(true);
    expect(r.textContent).toContain("cooldown coalesced");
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

  it("strikes through the suppressed utterance itself, not just dims the row (dead CSS selector fix)", () => {
    useGui.getState().applyAnnounce(
      row({ state: "suppressed", suppressed_reason: "muted", utterance: "Coder. Lease expired." }),
    );
    render(<VoiceLog />);
    // `.voicelog .row.suppressed .u{text-decoration:line-through}` only ever
    // matched if a `.u` span exists inside a `.suppressed` row — it didn't,
    // so the strike-through VOX-F08 specifies never rendered.
    const u = document.querySelector(".log .row.suppressed .u") as HTMLElement | null;
    expect(u).not.toBeNull();
    expect(u?.textContent).toBe("Coder. Lease expired.");
  });

  it("does not count or render a failed utterance as spoken (VOX-N03)", () => {
    // A row is logged with state:"speaking" the instant the verdict is
    // announced; if agent-voice then fails, nothing was actually heard.
    useGui.getState().applyAnnounce(row({ id: 9, utterance: "Coder. Agent down." }));
    useGui.getState().announceDone(9, "agent-voice say exited 1: voice_disabled=true");
    render(<VoiceLog />);
    const r = document.querySelector(".log .row") as HTMLElement;
    expect(r.classList.contains("failed")).toBe(true);
    expect(r.classList.contains("suppressed")).toBe(false);
    expect(r.textContent).toContain("not spoken");
    expect(screen.getByText(/0 spoken · 0 suppressed/)).toBeInTheDocument();
  });

  it("keeps running spoken/suppressed totals beyond the 200-entry log ring cap (VOX-F08)", () => {
    for (let i = 0; i < VOX_LOG_CAP + 10; i++) {
      useGui.getState().applyAnnounce(row({ id: i, utterance: `line ${i}` }));
    }
    for (let i = 0; i < 5; i++) {
      useGui.getState().applyAnnounce(
        row({ id: 1000 + i, state: "suppressed", suppressed_reason: "muted" }),
      );
    }
    render(<VoiceLog />);
    // The ring only holds the most recent VOX_LOG_CAP rows, but the header
    // count must be the session total, not "however many the ring still has".
    expect(
      screen.getByText(new RegExp(`${VOX_LOG_CAP + 10} spoken · 5 suppressed`)),
    ).toBeInTheDocument();
  });

  it("does not re-fetch the booth backdrop if it is already cached, unlike every sibling persona warm", () => {
    useGui.getState().setPersona("__vox_booth__", "data:image/jpeg;base64,cached");
    render(<VoiceLog />);
    expect(personaImage).not.toHaveBeenCalled();
  });
});
