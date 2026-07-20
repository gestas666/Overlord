import { render, fireEvent, screen } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import * as api from "../api";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test, vi } from "vitest";

// Only App/api touch Tauri — stub the whole surface (same pattern as hud.test.tsx),
// incl. the new deck write wrappers so a jsdom mount never hits a live backend.
vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  saveTeam: vi.fn(async () => "/ws/.drover/teams/x.yaml"),
  saveLoadout: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: [], models: [], mcp: [], subagents: [], caps: {} })),
}));

const live = (a: Arena, isLive: boolean): Arena => ({
  ...a,
  objective: { ...a.objective, live: isLive },
});

beforeEach(() => {
  useGui.getState().reset();
});

test("key 4 + tab route to the deck (DECK-F01, T-07)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().view).toBe("deck");
  expect(screen.getByRole("tab", { name: /deck/i })).toHaveAttribute("aria-selected", "true");
  // returning to another view still works
  fireEvent.keyDown(window, { key: "1" });
  expect(useGui.getState().view).toBe("arena");
});

test("default mode follows herd liveness; key C toggles it (DECK-F01, T-07)", () => {
  // A LIVE herd opens the deck in COMMAND.
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  const r1 = render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().deckMode).toBe("command");
  expect(screen.getByTestId("deck-command")).toBeInTheDocument();
  // C toggles command <-> compose while the deck is open.
  fireEvent.keyDown(window, { key: "c" });
  expect(useGui.getState().deckMode).toBe("compose");
  expect(screen.getByTestId("deck-compose")).toBeInTheDocument();
  r1.unmount();

  // An IDLE/empty herd opens the deck in COMPOSE.
  useGui.getState().reset();
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, false), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().deckMode).toBe("compose");
});

test("in-view [COMMAND|COMPOSE] toggle drives deckMode (DECK-F01)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  fireEvent.click(screen.getByRole("button", { name: /^compose$/i }));
  expect(useGui.getState().deckMode).toBe("compose");
  fireEvent.click(screen.getByRole("button", { name: /^command$/i }));
  expect(useGui.getState().deckMode).toBe("command");
});

test("issuing a quick order records it in the Order Ledger with its outcome (T-15, N04)", async () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena as unknown as Arena, true), feed: [], selected: null });
  (api.herdAction as ReturnType<typeof vi.fn>).mockResolvedValueOnce({ ok: true, code: 0, stdout: "", stderr: "" });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  // capture the roster reference BEFORE firing — fire-then-observe must not mutate it (T-16)
  const before = useGui.getState().arena!.roster;
  // RALLY the first bay card (orchestrator in fixture)
  const rally = screen.getAllByRole("button", { name: /rally/i })[0];
  fireEvent.click(rally);
  expect(api.herdAction).toHaveBeenCalledWith("nudge", expect.arrayContaining(["orchestrator"]) );
  // ledger reflects the outcome (fire-then-observe: no optimistic domain mutation).
  // Match the Order Ledger's unique "<label> · fired" line, not the ever-present
  // per-card RALLY buttons (7 of them) — /RALLY/ alone matches multiple elements.
  await screen.findByText(/RALLY · fired/);
  expect(useGui.getState().ledger[0].ok).toBe(true);
  expect(useGui.getState().arena!.roster).toBe(before); // same reference — roster untouched (T-16)
});
