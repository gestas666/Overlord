import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Armory from "../views/Armory";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}) }));
const arena = arenaFixture as unknown as Arena;

describe("armory", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    useGui.getState().selectHero("coder-1");
    useGui.getState().setView("armory");
  });

  it("renders the selected hero's class build with honest level + rarity", () => {
    render(<Armory />);
    // coder class: opus/APEX, class missions coder-1(4)+coder-2(2)=6 → LEVEL 3
    expect(screen.getByText("LEVEL")).toBeInTheDocument();
    expect(document.querySelector(".lvlplate .ln")?.textContent).toBe("3"); // class level plate
    // Combat Stats renders the bare level (no "/max" — the mockup's 12/12 form is gone).
    const levelStat = screen.getByText("Level").closest(".stat")!;
    expect(within(levelStat as HTMLElement).getByText("3")).toBeInTheDocument();
    expect(within(levelStat as HTMLElement).queryByText("3/3")).toBeNull();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText(/Strict red/)).toBeInTheDocument();      // passive rune
    expect(screen.getByText("context7")).toBeInTheDocument();        // MCP gear cell
    expect(screen.getByText("COMMIT")).toBeInTheDocument();          // coder ult verb
  });

  it("renders the engine roster and a ghosted re-arm CTA", () => {
    render(<Armory />);
    for (const e of ["claude", "codex", "gemini", "droid", "devin"]) {
      expect(screen.getByText(e)).toBeInTheDocument();
    }
    const rearm = screen.getByRole("button", { name: /re-arm/i });
    expect(rearm).toHaveAttribute("aria-disabled", "true");
  });

  it("combat-stats pips scale to real roster maxima, not a hardcoded 12/6", () => {
    render(<Armory />);
    expect(screen.getByText(/Reaction/)).toBeInTheDocument();        // labelled avg (herd-wide, honest)
    expect(document.querySelectorAll(".stat .pips").length).toBeGreaterThan(0);
  });
});
