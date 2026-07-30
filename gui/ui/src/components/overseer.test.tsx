// The supervisor is a BACKGROUND PROCESS, and the UI shows nothing of it.
//
// It runs no model, spends no tokens and claims no task, yet it used to arrive
// as a roster card with a level, a loadout badge, a hero splash and a permanent
// "idle — awaiting task" — true forever, because there is no task it could be
// waiting for. Owner's call (Albert, 2026-07-29): remove every surface that
// presents it as a unit of the herd. Its art stays in exactly two places, and
// neither is a roster: the workspace gate's intro splash, and the app icon.
//
// ⚠ Why this file exists at all: when the first split was written the entire
// 164-test suite stayed green — because NO fixture contains a `drover`-class
// agent, so the change was invisible to every existing test. A suite that
// cannot see the change cannot defend it. These cases inject one deliberately.
import { render, screen } from "@testing-library/react";
import Deck from "../views/Deck";
import WorkspaceGate from "./WorkspaceGate";
import { useGui } from "../store";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { OVERSEER_CLASS } from "../lib/overseer";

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

// The store sanitises every arena payload on the way in (`lib/overseer.ts`),
// so no view can put the supervisor back. That seam is deliberate: a per-view
// filter has to be repeated by each consumer, and the first one that forgets
// undoes it — which is exactly what happened when `dto.rs` alone stopped
// emitting it into `roster` and it kept appearing on the Arena rail anyway.
describe("the supervisor is invisible", () => {
  const withSupervisor = {
    ...arena,
    roster: [supervisor(), ...arena.roster.slice(0, 2)] as AgentCard[],
    overseer: supervisor(),
  };

  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({
      workspace: "/ws",
      arena: withSupervisor as Arena,
      feed: [],
      selected: null,
    });
    useGui.setState({ deckMode: "command", personas: {} } as never);
  });

  it("is stripped from the roster AND the overseer slot, even when the DTO carries both", () => {
    const a = useGui.getState().arena!;
    expect(a.roster.some((c) => c.class === OVERSEER_CLASS)).toBe(false);
    expect(a.overseer).toBeNull();
    // the crew it was mixed in with survives — this is a filter, not a wipe
    expect(a.roster.length).toBe(2);
  });

  it("is never auto-selected as the hero, even when it is listed first", () => {
    // `anchorSelection` falls back to roster[0]; with the supervisor at the
    // head of the list that used to make it the hero on the splash screen.
    expect(useGui.getState().selected).not.toBe("drover");
    expect(useGui.getState().selected).toBe(withSupervisor.roster[1].id);
  });

  it("has no bay, no overseer chrome, and no card anywhere on the Deck", () => {
    render(<Deck />);
    expect(screen.queryByTestId("bay-drover")).toBeNull();
    expect(screen.queryByTestId("overseer")).toBeNull();
    expect(screen.queryByText(/OVERSEER/i)).toBeNull();
    // and the crew IS on the grid, so the checks above are not passing merely
    // because nothing rendered at all.
    const crewBays = screen
      .getByTestId("deck-command")
      .querySelectorAll('[data-testid^="bay-"]');
    expect(crewBays.length).toBe(2);
  });

  it("survives a live snapshot too — not just the initial payload", () => {
    useGui.getState().applySnapshot(withSupervisor as Arena);
    const a = useGui.getState().arena!;
    expect(a.roster.some((c) => c.class === OVERSEER_CLASS)).toBe(false);
    expect(a.overseer).toBeNull();
  });
});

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
