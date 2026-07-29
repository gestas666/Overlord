// The supervisor is the arena's overseer, not a crew bay.
//
// ⚠ Why this file exists at all: when the split was written, the entire
// 164-test suite stayed green — because NO fixture contains a `drover`-class
// agent, so `splitOverseer` was a no-op everywhere and the change was invisible
// to every existing test. A suite that cannot see the change cannot defend it.
// These cases inject the supervisor deliberately.
import { render, screen } from "@testing-library/react";
import Deck from "../views/Deck";
import WorkspaceGate from "./WorkspaceGate";
import { useGui } from "../store";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { OVERSEER_CLASS } from "./Overseer";

vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/squad.yaml"),
  saveLoadout: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({
    roles: ["orchestrator", "worker"], runtimes: ["claude"], models: ["opus"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } },
  })),
  listTeams: vi.fn(async () => ["dev"]),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  setAnnouncerMuted: vi.fn(async () => {}),
}));

const arena = arenaFixture as unknown as Arena;

/** A supervisor row shaped exactly like `drover up` registers one: no runtime,
 *  no task, class `drover`. */
function supervisor(over: Partial<AgentCard> = {}): AgentCard {
  return {
    ...(arena.roster[0] as AgentCard),
    id: "drover",
    name: "drover",
    class: OVERSEER_CLASS,
    state: "DEPLOYED",
    unread: 0,
    ...over,
  };
}

// The split now happens in `dto.rs:build_arena_dto`, which partitions the
// supervisor out of `roster` into its own `overseer` field, so every consumer —
// the Deck grid, the HUD flow-graph, the roster rail, the engine roster — gets a
// crew-only roster without doing anything. A client-side filter had to be
// repeated by each of them, and the first one that forgot put the supervisor
// back among the crew.
describe("Deck COMMAND mode", () => {
  beforeEach(() => {
    useGui.setState({
      workspace: "/ws",
      arena: {
        ...arena,
        roster: arena.roster.slice(0, 2) as AgentCard[],
        overseer: supervisor(),
      },
      deckMode: "command",
      personas: {},
    } as never);
  });

  it("keeps the supervisor out of the roster the views iterate", () => {
    // The property the Rust projection now guarantees, asserted where the
    // frontend can see it: nothing downstream has to filter.
    const { roster, overseer } = useGui.getState().arena!;
    expect(overseer?.class).toBe(OVERSEER_CLASS);
    expect(roster.some((c) => c.class === OVERSEER_CLASS)).toBe(false);
  });

  it("renders the supervisor as the overseer and keeps it out of the bay grid", () => {
    render(<Deck />);

    const overseer = screen.getByTestId("overseer");
    expect(overseer).toBeTruthy();
    // It reports what it actually does — watching the two crew units — rather
    // than the bay card's "idle — awaiting task", which was true forever.
    expect(overseer.textContent).toContain("OVERSEER");
    expect(overseer.textContent).toContain("watching 2 units");

    // The grid holds only the composed crew. BayCard renders `bay-<id>`
    // (BayCard.tsx:26), so this is the assertion that actually bites: drop the
    // `cards={crew}` prop and `bay-drover` reappears.
    //
    // ⚠ The first version of this check queried `.baycard *`, a class that does
    // not exist — it matched nothing, passed, and SURVIVED the mutation. Every
    // assertion here was run against a deliberately broken build before being
    // trusted.
    expect(screen.queryByTestId("bay-drover")).toBeNull();
    // and the crew IS on the grid, so the check above is not passing merely
    // because nothing rendered at all.
    const crewBays = screen
      .getByTestId("deck-command")
      .querySelectorAll('[data-testid^="bay-"]');
    expect(crewBays.length).toBe(2);
  });

  it("says so loudly when the supervisor itself is down", () => {
    useGui.setState({
      arena: {
        ...arena,
        roster: arena.roster.slice(0, 2) as AgentCard[],
        overseer: supervisor({ state: "DOWN" }),
      },
    } as never);
    render(<Deck />);

    const overseer = screen.getByTestId("overseer");
    expect(overseer.className).toContain("down");
    expect(overseer.textContent).toContain("nothing is watching the herd");
  });
});

// The overseer's portrait is the intro splash (Albert, 2026-07-29): he is part
// of the arena by default rather than a unit you field, so he is what the app
// opens on — before any workspace, before any roster. The Deck chip crops the
// same art to 46px; the gate is the only place it is shown whole.
describe("the intro splash", () => {
  beforeEach(() => {
    useGui.setState({ workspace: null, recents: [], personas: {} } as never);
  });

  it("shows the overseer behind the workspace gate", () => {
    useGui.setState({ personas: { [OVERSEER_CLASS]: "data:image/png;base64,AAA" } } as never);
    render(<WorkspaceGate onPick={() => {}} />);

    const splash = screen.getByTestId("gate-splash");
    expect(splash.querySelector("img")?.getAttribute("src")).toBe(
      "data:image/png;base64,AAA",
    );
    // Decorative: the gate's real content is the heading and the picker, and a
    // screen reader must not be handed a portrait in front of them.
    expect(splash.getAttribute("aria-hidden")).toBe("true");
    expect(screen.getByRole("heading")).toBeTruthy();
  });

  it("renders the gate normally when the art has not resolved", () => {
    // `persona_image` returns None for a class with no bundled art, and the
    // gate must still be usable — it is the only way into the app.
    render(<WorkspaceGate onPick={() => {}} />);
    expect(screen.queryByTestId("gate-splash")).toBeNull();
    expect(screen.getByRole("button", { name: /choose folder/i })).toBeTruthy();
  });
});
