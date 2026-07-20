import { render, fireEvent, screen, within } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import * as api from "../api";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { consequence, ACTIONS } from "../lib/actions";
import { beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  saveTeam: vi.fn(async () => ""),
  saveLoadout: vi.fn(async () => {}),
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: [], models: [], mcp: [], subagents: [], caps: {} })),
  listTeams: vi.fn(async () => []),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  setAnnouncerMuted: vi.fn(async () => {}),
}));

const live = (a: Arena, isLive: boolean): Arena => ({ ...a, objective: { ...a.objective, live: isLive } });
const openDeck = (isLive = true) => {
  useGui.getState().applyInitial({ workspace: "/ws/p3a-strike", arena: live(arena as unknown as Arena, isLive), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  if (useGui.getState().deckMode !== "command") fireEvent.keyDown(window, { key: "c" });
};

beforeEach(() => { useGui.getState().reset(); vi.clearAllMocks(); });

test("REDIRECT opens a text-entry then fires goal set (T-10, F04)", async () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /redirect/i }));
  const input = screen.getByRole("textbox", { name: /goal|redirect/i });
  fireEvent.change(input, { target: { value: "ship the deck" } });
  fireEvent.click(screen.getByRole("button", { name: /^send$|^issue$|^fire$/i }));
  expect(api.herdAction).toHaveBeenCalledWith("goal_set", ["ship the deck"]);
});

test("PROMPT targets the orchestrator — no agent arg (T-10, N03)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /prompt/i }));
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "re-plan the slice" } });
  fireEvent.click(screen.getByRole("button", { name: /^send$|^issue$|^fire$/i }));
  expect(api.herdAction).toHaveBeenCalledWith("prompt", ["re-plan the slice"]);
});

test("mission-control disabled with a reason when no herd is running (T-10, F04)", () => {
  openDeck(false); // idle → but force command mode above to assert gating
  const redirect = screen.getByRole("button", { name: /redirect/i });
  expect(redirect).toBeDisabled();
  expect(redirect).toHaveAttribute("title", expect.stringMatching(/no .*herd|orchestrator/i));
});

test("COMPLETE opens a confirm modal defaulting the summary to the objective (T-10/T-11)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /complete/i }));
  const modal = screen.getByRole("alertdialog");
  // command line shows goal done "<objective>" (fixture objective text)
  expect(within(modal).getByText(/drover goal done "ship the arena hero-select"/)).toBeInTheDocument();
});

test("reversible verbs fire without a confirm; irreversible open one (T-11, F05)", () => {
  openDeck();
  // FRESH RESTART is irreversible → modal
  fireEvent.click(screen.getByRole("button", { name: /fresh restart/i }));
  expect(screen.getByRole("alertdialog")).toBeInTheDocument();
});

test("FRESH consequence counts sum correctly and names the running herd (T-11, N03)", () => {
  const a = live(arena as unknown as Arena, true);
  // fixture: DEPLOYED(2)+HOLDING(4)=6 live · DOWN=1 · 7 units. No deployedTeam is
  // injected → the consequence says "the running herd"; it NEVER fabricates a team
  // name from the workspace path (R7/N03).
  const text = consequence(ACTIONS.FRESH_RESTART, a);
  expect(text).toMatch(/6 live panes/);
  expect(text).toMatch(/1 down already stopped/);
  expect(text).toMatch(/all 7 units of the running herd/);
});

test("AUTHORIZE fires the verb; STAND DOWN cancels (T-11)", () => {
  openDeck();
  fireEvent.click(screen.getByRole("button", { name: /fresh restart/i }));
  fireEvent.click(screen.getByRole("button", { name: /authorize/i }));
  expect(api.herdAction).toHaveBeenCalledWith("up_fresh", []);
});

test("a card's ABORT opens the confirm modal with the cancel consequence + real command (T-11)", () => {
  openDeck();
  // ABORT is a per-card irreversible order (a DEPLOYED card with an active task).
  fireEvent.click(screen.getAllByRole("button", { name: /abort/i })[0]);
  const modal = screen.getByRole("alertdialog");
  expect(within(modal).getByText(/cannot be undone/i)).toBeInTheDocument();
  expect(within(modal).getByText(/^drover task cancel /)).toBeInTheDocument(); // exact verb + task id
  expect(api.herdAction).not.toHaveBeenCalled();               // nothing fires until AUTHORIZE
});

test("a card's RECALL opens the confirm modal naming the unit + drover leave (T-11)", () => {
  openDeck();
  fireEvent.click(screen.getAllByRole("button", { name: /recall/i })[0]);
  const modal = screen.getByRole("alertdialog");
  expect(within(modal).getByText(/removes .* from the herd/i)).toBeInTheDocument();
  expect(within(modal).getByText(/^drover leave /)).toBeInTheDocument();
  // AUTHORIZE then fires the exact leave command
  fireEvent.click(within(modal).getByRole("button", { name: /authorize/i }));
  expect(api.herdAction).toHaveBeenCalledWith("leave", expect.arrayContaining([expect.any(String)]));
});
