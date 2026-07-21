import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import WorkspaceGate from "./WorkspaceGate";
import TopNav from "./TopNav";
import ObjectiveHeader from "./ObjectiveHeader";

const arena = arenaFixture as unknown as Arena;

describe("shell", () => {
  beforeEach(() => useGui.getState().reset());

  it("gate shows the guided empty state and recents", () => {
    useGui.getState().setRecents(["/tmp/herd-a", "/tmp/herd-b"]);
    const onPick = vi.fn();
    render(<WorkspaceGate onPick={onPick} />);
    expect(screen.getByText(/open a drover workspace/i)).toBeInTheDocument();
    fireEvent.click(screen.getByText("/tmp/herd-b"));
    expect(onPick).toHaveBeenCalledWith("/tmp/herd-b");
  });

  it("topnav routes arena/armory tabs and shows the mission clock", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    render(<TopNav />);
    const armory = screen.getByRole("tab", { name: /armory/i });
    expect(screen.getByRole("tab", { name: /arena/i })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(armory);
    expect(useGui.getState().view).toBe("armory");
    expect(screen.getByText(/CREATE/)).toBeInTheDocument(); // mode from objective
  });

  it("objective header shows progress done/total and keeps cancelled separate", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    render(<ObjectiveHeader />);
    expect(screen.getByText("6/17")).toBeInTheDocument();
    expect(screen.getByText(/cancelled/i)).toBeInTheDocument();
  });

  // Review finding (Task 16): the VOX strip's `onOpenLog` toggle had zero
  // test coverage — nothing exercised clicking it to open/close the
  // `.voxlog-pop`/`VoiceLog` popover it wires up in TopNav.
  //
  // Selected by `.vox` rather than a `title` query (MUST-FIX 4 changed the
  // strip's `title` from a static "Open the voice log" caption to the live
  // `VOX <STATE> — <utterance>` fallback — see VoxStrip.tsx): the strip's
  // OWN click handler is what this test exercises, distinct from the
  // `.wave` button's own `aria-label="Open voice log"` handler.
  it("clicking the VOX strip toggles the voice log popover open and shut", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    render(<TopNav />);
    expect(document.querySelector(".voxlog-pop")).not.toBeInTheDocument();

    const vox = document.querySelector(".vox") as HTMLElement;
    fireEvent.click(vox);
    expect(document.querySelector(".voxlog-pop")).toBeInTheDocument();
    expect(document.querySelector(".voicelog")).toBeInTheDocument();

    fireEvent.click(vox);
    expect(document.querySelector(".voxlog-pop")).not.toBeInTheDocument();
  });
});
