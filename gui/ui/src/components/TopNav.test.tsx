import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import TopNav from "./TopNav";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

// TopNav mounts VoxStrip + VoiceLog, both of which touch ../api — stub the
// whole surface, same pattern as VoxStrip.test.tsx / VoiceLog.test.tsx.
vi.mock("../api", () => ({
  setAnnouncerMuted: vi.fn(async () => {}),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  personaImage: vi.fn(async () => null),
}));

describe("TopNav — Voice Log popover", () => {
  beforeEach(() => useGui.getState().reset());

  it("the Voice Log can be opened via keyboard alone, not only a mouse click on the strip (review finding, Task 16)", async () => {
    render(<TopNav />);
    expect(document.querySelector(".voxlog-pop")).toBeNull();
    const openBtn = screen.getByRole("button", { name: /open voice log/i });
    openBtn.focus();
    await userEvent.keyboard("{Enter}");
    expect(document.querySelector(".voxlog-pop")).not.toBeNull();
  });

  it("Escape closes an open Voice Log popover, matching ConfirmModal/LoadoutEditor", async () => {
    render(<TopNav />);
    const openBtn = screen.getByRole("button", { name: /open voice log/i });
    await userEvent.click(openBtn);
    expect(document.querySelector(".voxlog-pop")).not.toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".voxlog-pop")).toBeNull();
  });
});

describe("TopNav", () => {
  beforeEach(() => useGui.getState().reset());

  it("labels the goal-mode cell 'Goal' (not 'Mode')", () => {
    useGui.setState({ arena: base });
    render(<TopNav />);
    expect(screen.getByText("Goal")).toBeInTheDocument();
    expect(screen.queryByText("Mode")).not.toBeInTheDocument();
  });
});
