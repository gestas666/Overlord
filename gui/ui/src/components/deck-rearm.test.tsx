import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import Deck from "../views/Deck";

vi.mock("../api", () => ({
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: ["orchestrator","worker","coder","reviewer","researcher"],
    runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  listTeams: vi.fn(async () => ["dev"]),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/x.yaml"),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));
const arena = arenaFixture as unknown as Arena;

describe("Deck card RE-ARM → shared editor", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
    useGui.getState().setView("deck");
    useGui.getState().setDeckMode("command");
  });

  it("opens the agent-scoped LoadoutEditor drawer without a confirm (F03 navigation)", async () => {
    render(<Deck />);
    // coder-1's RE-ARM rail control. The fixture's FIRST card is orchestrator
    // (deck.test.tsx pins that), so scope to the coder-1 BayCard rather than the
    // first RE-ARM button; the RE-ARM label maps to ACTIONS RE-ARM (navigation).
    const rearm = within(screen.getByTestId("bay-coder-1")).getByRole("button", { name: /^RE-ARM(?! NOW)/i });
    fireEvent.click(rearm);
    expect(await screen.findByRole("region", { name: /loadout editor — coder class/i })).toBeInTheDocument();
    // agent scope ⇒ RE-ARM NOW would target the single agent, not --class
    expect(screen.getByRole("button", { name: /RE-ARM NOW drover respawn coder-1/i })).toBeInTheDocument();
    // opening the editor is reversible navigation — no confirm modal fired
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("compose EDIT LOADOUT ▸ RE-ARM opens the CLASS-scoped editor (R5, F03 navigation)", async () => {
    // Empty roster ⇒ liveness derives COMPOSE on mount (the mount-time livenessMode
    // effect would otherwise force COMMAND on this live fixture); matches the
    // deck.test.tsx compose pattern.
    useGui.getState().applySnapshot({ ...arena, roster: [] });
    useGui.getState().setDeckMode("compose");
    render(<Deck />);
    await screen.findAllByText("coder"); // options loaded ⇒ role menus populated
    // fill bay 1 with a coder via that slot's role picker
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("coder"));
    // open the shared editor from the filled slot's EDIT LOADOUT ▸ RE-ARM button
    fireEvent.click(screen.getByRole("button", { name: /edit loadout/i }));
    const editor = await screen.findByRole("region", { name: /loadout editor — coder class/i });
    expect(editor).toBeInTheDocument();
    // class scope ⇒ RE-ARM NOW targets --class coder, never a single agent
    expect(screen.getByRole("button", { name: /RE-ARM NOW drover respawn --class coder/i })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
});
