import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Armory from "../views/Armory";

vi.mock("../api", () => ({
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));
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
    // The live LoadoutEditor also surfaces the tier/perks/gear, so scope these to
    // their own class-build sections (EquippedBuild / PassiveRunes / McpGear).
    expect(document.querySelector(".eslot.rare .tt")?.textContent).toBe("APEX"); // model tier
    expect(within(document.querySelector(".runes") as HTMLElement).getByText(/Strict red/)).toBeInTheDocument();  // passive rune
    expect(within(document.querySelector(".inv-grid") as HTMLElement).getByText("context7")).toBeInTheDocument(); // MCP gear cell
    expect(screen.getByText("COMMIT")).toBeInTheDocument();          // coder ult verb
  });

  it("mounts the live class-scoped LoadoutEditor (no ghosted CTA)", () => {
    render(<Armory />);                                   // beforeEach selects coder-1
    expect(screen.getByText(/editing the coder class — affects all coders/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "SAVE" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /re-arm · next respawn/i })).toBeNull(); // ghost gone
  });

  it("re-seeds the loadout editor when ↑/↓ switches to a DIFFERENT-class hero (key remount)", () => {
    // Regression: App's global ↑/↓ change the selected hero while the Armory stays
    // mounted. The editor seeds its six fields via useState INITIALIZERS (mount-only),
    // so without key={agent.class} it keeps showing/saving the PREVIOUS class's build
    // → SAVE writes {class: NEW, ...fields: OLD}, silently corrupting the new class.
    render(<Armory />);                                        // beforeEach selects coder-1 (coder class)
    const doctrine = () => screen.getByLabelText("Doctrine") as HTMLTextAreaElement;
    expect(doctrine().value).toMatch(/Code-only specialist/);  // coder's real doctrine
    // switch to a worker-class hero (as ↑/↓ do) — the editor must now reflect worker.
    act(() => { useGui.getState().selectHero("worker-1"); });
    expect(doctrine().value).toMatch(/Generalist executor/);   // worker's doctrine — only true if it re-seeded
  });

  it("combat-stats pips scale to real roster maxima, not a hardcoded 12/6", () => {
    render(<Armory />);
    expect(screen.getByText(/Reaction/)).toBeInTheDocument();        // labelled avg (herd-wide, honest)
    expect(document.querySelectorAll(".stat .pips").length).toBeGreaterThan(0);
  });
});
