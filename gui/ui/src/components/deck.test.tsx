import { render, fireEvent, screen, within, waitFor } from "@testing-library/react";
import App from "../App";
import Deck from "../views/Deck";
import { proposeName, specsFromSlots } from "../views/Deck";
import { useGui } from "../store";
import * as api from "../api";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import type { Arena as ArenaT } from "../types";
import { beforeEach, describe, expect, it, test, vi } from "vitest";

const arena = arenaFixture as unknown as Arena;

// Only App/api touch Tauri — stub the whole surface (same pattern as hud.test.tsx),
// incl. the new deck write wrappers so a jsdom mount never hits a live backend.
// `loadoutOptions`/`listTeams` return real-shaped data so the compose manifest
// (Task 11) can mount off the same mock the App-level deck tests use.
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
    roles: ["orchestrator", "worker", "coder", "reviewer", "researcher"],
    runtimes: ["claude", "codex", "gemini"], models: ["opus", "sonnet", "haiku"],
    mcp: ["exa"], subagents: ["code-reviewer"],
    caps: {
      claude: { model: true, mcp: true, subagents: true },
      codex: { model: true, mcp: false, subagents: false },
      gemini: { model: true, mcp: false, subagents: false },
    },
  })),
  listTeams: vi.fn(async () => ["dev", "duo"]),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  setAnnouncerMuted: vi.fn(async () => {}),
}));

const live = (a: Arena, isLive: boolean): Arena => ({
  ...a,
  objective: { ...a.objective, live: isLive },
});

beforeEach(() => {
  useGui.getState().reset();
});

test("key 4 + tab route to the deck (DECK-F01, T-07)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena, true), feed: [], selected: null });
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
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena, true), feed: [], selected: null });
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
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena, false), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  expect(useGui.getState().deckMode).toBe("compose");
});

test("in-view [COMMAND|COMPOSE] toggle drives deckMode (DECK-F01)", () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena, true), feed: [], selected: null });
  render(<App />);
  fireEvent.keyDown(window, { key: "4" });
  fireEvent.click(screen.getByRole("button", { name: /^compose$/i }));
  expect(useGui.getState().deckMode).toBe("compose");
  fireEvent.click(screen.getByRole("button", { name: /^command$/i }));
  expect(useGui.getState().deckMode).toBe("command");
});

test("issuing a quick order records it in the Order Ledger with its outcome (T-15, N04)", async () => {
  useGui.getState().applyInitial({ workspace: "/ws", arena: live(arena, true), feed: [], selected: null });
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

async function mountCompose() {
  useGui.getState().reset();
  // idle herd (empty roster) → compose is the default surface
  useGui.getState().applyInitial({ workspace: "/ws", arena: { ...arena, roster: [] }, feed: [], selected: null });
  useGui.getState().setView("deck");
  useGui.getState().setDeckMode("compose");
  render(<Deck />);
  await screen.findByLabelText(/objective/i); // options loaded
}

describe("Deck helpers", () => {
  it("proposeName returns the first non-colliding squad-N", () => {
    expect(proposeName([])).toBe("squad");
    expect(proposeName(["squad"])).toBe("squad-2");
    expect(proposeName(["squad", "squad-2"])).toBe("squad-3");
  });
  it("specsFromSlots numbers duplicate roles and keeps singletons bare (teams.rs convention)", () => {
    const specs = specsFromSlots([
      { role: "orchestrator", runtime: null }, { role: "worker", runtime: "codex" },
      { role: "worker", runtime: null }, null,
    ]);
    expect(specs).toEqual([
      { id: "orchestrator", role: "orchestrator", runtime: null },
      { id: "worker-1", role: "worker", runtime: "codex" },
      { id: "worker-2", role: "worker", runtime: null },
    ]);
  });
});

describe("Deck compose — launch manifest (DECK-F07 partial, T-13 partial)", () => {
  beforeEach(() => useGui.getState().reset());

  it("proposes a non-colliding default name and warns on overwrite", async () => {
    await mountCompose();
    const name = screen.getByLabelText(/squad name/i) as HTMLInputElement;
    expect(name.value).toBe("squad");                       // "dev"/"duo" free → default "squad"
    expect(screen.queryByTestId("mf-overwrite")).toBeNull();
    expect(screen.getByTestId("mf-team")).toHaveTextContent("squad");
    fireEvent.change(name, { target: { value: "dev" } });   // existing team
    expect(screen.getByTestId("mf-overwrite")).toBeInTheDocument();
    expect(screen.getByTestId("mf-team")).toHaveTextContent("dev");
    fireEvent.change(name, { target: { value: "squad" } }); // free again
    expect(screen.queryByTestId("mf-overwrite")).toBeNull();
  });

  it("summary counts units/open/overrides live as bays fill", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" })); // deterministic 4 bays (shared gridsel)
    const ghosts = () => screen.getAllByText("ADD UNIT");
    expect(screen.getByTestId("mf-units")).toHaveTextContent("0");
    // fill bay 1 → coder, bay 2 → worker(codex override)
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("coder"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    const rt = await screen.findByLabelText(/runtime override for bay 02/i);
    fireEvent.change(rt, { target: { value: "codex" } });
    expect(screen.getByTestId("mf-units")).toHaveTextContent("2");
    expect(screen.getByTestId("mf-open")).toHaveTextContent(String(ghosts().length)); // open == remaining ghosts
    await waitFor(() => expect(screen.getByTestId("mf-over")).toHaveTextContent("1")); // one non-claude override
  });

  it("PLAN/CREATE toggle flips and defaults to CREATE", async () => {
    await mountCompose();
    const plan = screen.getByRole("button", { name: "PLAN" });
    const create = screen.getByRole("button", { name: "CREATE" });
    expect(create).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(plan);
    expect(plan).toHaveAttribute("aria-pressed", "true");
    expect(create).toHaveAttribute("aria-pressed", "false");
  });
});

async function fillTwoAndName() {
  await mountCompose();
  fireEvent.click(screen.getByRole("button", { name: "4" }));
  fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
  fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
  fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "ship the deck" } });
}

describe("Deck compose — DEPLOY orchestration (DECK-F07/N04/N07, T-13/T-16)", () => {
  // clearAllMocks() clears call history but NOT implementations (vitest.config has no
  // global mockReset), so re-establish herdAction's default OK resolution each test —
  // otherwise the "up fails" mockImplementation below would leak into later tests.
  beforeEach(() => {
    useGui.getState().reset();
    vi.clearAllMocks();
    (api.herdAction as ReturnType<typeof vi.fn>).mockResolvedValue({ ok: true, code: 0, stdout: "", stderr: "" });
  });

  it("runs save_team → create → up --team, ledgering each step", async () => {
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]));
    expect(api.saveTeam).toHaveBeenCalledWith("squad", [
      { id: "orchestrator", role: "orchestrator", runtime: null },
      { id: "worker", role: "worker", runtime: null },
    ]);
    expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]);
    const ledger = useGui.getState().ledger;
    expect(ledger.length).toBeGreaterThanOrEqual(3);          // save + create + up
    expect(ledger.every((o) => o.ok)).toBe(true);
  });

  // E2E-01-9, HIGH. The first live run produced three chronicle rows in the SAME
  // second: the no-goal brief, `goal_set`, then the goal. `up` briefs the
  // orchestrator at join time (herd.rs stage 7), and a brief composed before the
  // goal lands carries BRIEF_NO_GOAL_LINE — "ask the human to SET one" — to a herd
  // whose operator has ALREADY typed the mission. That herd went and asked what to
  // build at all, so the deliberately-ambiguous part of the scenario was never
  // surfaced. The CLI never had this: its documented path is one command,
  // `drover up --goal "…"`, which writes the goal at stage 2.
  //
  // The order is the whole fix, so it is asserted as an order — `toHaveBeenCalledWith`
  // is order-blind and passed against the defect.
  it("records the goal BEFORE up, so the orchestrator is never briefed 'no goal' (E2E-01-9)", async () => {
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]));
    const verbs = (api.herdAction as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0]);
    expect(verbs).toEqual(["create", "up"]);
    // The ledger prepends (store.ts:pushOrder), so it reads newest-first: UP sits
    // ABOVE the goal row it followed. Asserted as an exact pair rather than an
    // index comparison, which would have to encode that inversion to mean anything.
    const labels = useGui.getState().ledger.map((o) => o.label);
    expect(labels.slice(0, 2)).toEqual(["UP squad", "CREATE GOAL"]);
    // and the button says so: the preview is the operator's only reading of the
    // chain, and §4 of the E2E accepts against it.
    const chain = screen.getByTestId("mf-chain").textContent ?? "";
    expect(chain.indexOf("drover create")).toBeLessThan(chain.indexOf("drover up"));
  });

  // The complement: BRIEF_NO_GOAL_LINE is not the defect — briefing it over a goal
  // that exists is. With no objective typed there IS no goal, so the herd must
  // launch without one and get the honest brief. Recording `create ""` instead
  // would leave `store.goal()` as `Some("")` and render "GOAL (create mode): "
  // with nothing after it — a lie where the no-goal line was true.
  it("skips the goal step entirely when no objective was typed", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]));
    const verbs = (api.herdAction as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0]);
    expect(verbs).toEqual(["up"]);
  });

  it("stops at the failed step and names it (goal fails → up never runs)", async () => {
    // Inverted with the order: a goal that cannot be recorded must not spawn four
    // agents. Previously `up` came first, so a failed goal step left a live herd
    // running with no mission — the expensive half succeeded and the cheap half
    // was what broke.
    (api.herdAction as ReturnType<typeof vi.fn>).mockImplementation(
      async (verb: string) => verb === "create"
        ? { ok: false, code: 1, stdout: "", stderr: "no workspace" }
        : { ok: true, code: 0, stdout: "", stderr: "" });
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(useGui.getState().pending).toBeNull()); // cleared on failure
    expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]);
    expect(api.herdAction).not.toHaveBeenCalledWith("up", expect.anything());
    const led = useGui.getState().ledger;
    expect(led.some((o) => /goal/i.test(o.label) && !o.ok)).toBe(true);
  });

  it("surfaces a compose-phase UP failure: ledgers ok:false AND shows a toast even when the IPC rejects (N06/N07)", async () => {
    // Regression: an `up` that fails while still in COMPOSE (before the watcher flips
    // to Command) must be visible. Worse, an IPC REJECT (resolve_drover_bin throws
    // "Couldn't find the drover CLI") used to throw BEFORE the UP ledger row was
    // pushed → no row AND no toast. Reject on `up`; assert the row + the toast.
    (api.herdAction as ReturnType<typeof vi.fn>).mockImplementation(async (verb: string) => {
      if (verb === "up") throw new Error("Couldn't find the drover CLI");
      return { ok: true, code: 0, stdout: "", stderr: "" };
    });
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    // an UP failure Order lands in the ledger despite the IPC reject (pre-fix: none).
    await waitFor(() =>
      expect(useGui.getState().ledger.some((o) => /up/i.test(o.label) && !o.ok)).toBe(true));
    // and the failure is visible in COMPOSE mode via the toast (pre-fix: command-only).
    expect(await screen.findByRole("alert")).toHaveTextContent(/failed/i);
    // The goal ran first and succeeded, so the recorded mission outlives the failed
    // launch: `drover up --team squad` by hand resumes it, and the orchestrator is
    // briefed with the goal rather than told to go ask for one (E2E-01-9).
    expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]);
    expect(useGui.getState().ledger.some((o) => o.label === "CREATE GOAL" && o.ok)).toBe(true);
  });

  it("confirms before overwriting an existing team file", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.change(screen.getByLabelText(/squad name/i), { target: { value: "dev" } });
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    expect(confirmSpy).toHaveBeenCalled();
    expect(api.saveTeam).not.toHaveBeenCalled();               // declined → no write
    confirmSpy.mockRestore();
  });

  it("flips to Command mode when the watcher shows agents (not on child exit)", async () => {
    await fillTwoAndName();
    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("create", ["ship the deck"]));
    expect(useGui.getState().view === "deck").toBe(true);
    // still compose until the watcher observes a roster
    useGui.getState().applySnapshot({ ...arena, roster: arena.roster } as ArenaT); // roster now non-empty
    await waitFor(() => expect(useGui.getState().deckMode).toBe("command"));
  });
});

// SP-01 (Super Pac-Man QA, 2026-07-29). The compose draft was `useState` INSIDE
// ComposeBranch, which is mounted only while `deckMode === "compose"`
// (Deck.tsx) and inside a Deck that App mounts only while `view === "deck"`.
// So one stray click on COMMAND — or the "C" hotkey, or a glance at the HUD —
// silently destroyed a whole composed squad, with nothing on screen to say it
// had gone. That is what stopped the four-agent GUI mission: the run needs the
// operator to hold a 4-bay draft steady through every other thing they must
// look at, and the draft could not survive being looked away from.
//
// The draft now lives in the store, which is also where its lifetime is
// stated: a workspace swap clears it, because a squad drafted against one
// workspace's roles must never be deployed into another's.
describe("Deck compose — the draft survives navigation (SP-01)", () => {
  beforeEach(() => {
    useGui.getState().reset();
    vi.clearAllMocks();
    (api.herdAction as ReturnType<typeof vi.fn>).mockResolvedValue({ ok: true, code: 0, stdout: "", stderr: "" });
  });

  it("survives a COMMAND/COMPOSE round trip — units, bays, name, objective, mode", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.change(screen.getByLabelText(/squad name/i), { target: { value: "super-pac-squad" } });
    fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "review Super Pac-Man" } });
    fireEvent.click(screen.getByRole("button", { name: "PLAN" }));
    expect(screen.getByTestId("mf-units")).toHaveTextContent("2");

    // The whole defect, in two clicks.
    fireEvent.click(screen.getByRole("button", { name: /^command$/i }));
    expect(screen.getByTestId("deck-command")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /^compose$/i }));
    await screen.findByLabelText(/objective/i);

    expect(screen.getByTestId("mf-units")).toHaveTextContent("2");
    expect(screen.getByTestId("mf-open")).toHaveTextContent("2");   // 4 bays, not the 8 default
    expect(screen.getByLabelText(/squad name/i)).toHaveValue("super-pac-squad");
    expect(screen.getByLabelText(/objective/i)).toHaveValue("review Super Pac-Man");
    expect(screen.getByRole("button", { name: "PLAN" })).toHaveAttribute("aria-pressed", "true");
    // and DEPLOY still describes the same chain it did before the round trip
    expect(screen.getByTestId("mf-chain")).toHaveTextContent("drover up --team super-pac-squad");
  });

  it("survives leaving the Deck entirely for another view and coming back", async () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena: { ...arena, roster: [] }, feed: [], selected: null });
    render(<App />);
    fireEvent.keyDown(window, { key: "4" });                        // → deck (idle herd ⇒ compose)
    await screen.findByLabelText(/objective/i);
    fireEvent.click(screen.getByRole("button", { name: "4" }));     // 4 bays
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
    fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "hold this" } });

    fireEvent.keyDown(window, { key: "3" });                        // → HUD: Deck unmounts
    expect(screen.queryByTestId("mf-units")).toBeNull();
    fireEvent.keyDown(window, { key: "4" });                        // → back
    await screen.findByLabelText(/objective/i);

    expect(screen.getByTestId("mf-units")).toHaveTextContent("1");
    expect(screen.getByLabelText(/objective/i)).toHaveValue("hold this");
    // The bay count is the operator's choice too, and it is what the grid is
    // SHAPED by — silently restoring 8 puts the deck back to a layout nobody
    // picked. Asserted here because this is the round trip that unmounts the
    // Deck itself, which is the only one that used to lose it.
    expect(screen.getByRole("button", { name: "4" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("mf-open")).toHaveTextContent("3");   // 4 bays − 1 unit
  });

  it("a deployable draft survives, and DEPLOY after a round trip sends the SAME specs", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("worker"));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("reviewer"));
    fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "review Super Pac-Man" } });

    fireEvent.click(screen.getByRole("button", { name: /^command$/i }));
    fireEvent.click(screen.getByRole("button", { name: /^compose$/i }));
    await screen.findByLabelText(/objective/i);

    fireEvent.click(screen.getByRole("button", { name: /deploy/i }));
    await waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("up", ["--team", "squad"]));
    expect(api.saveTeam).toHaveBeenCalledWith("squad", [
      { id: "orchestrator", role: "orchestrator", runtime: null },
      { id: "worker-1", role: "worker", runtime: null },
      { id: "worker-2", role: "worker", runtime: null },
      { id: "reviewer", role: "reviewer", runtime: null },
    ]);
  });

  it("is cleared by a workspace swap — a draft is scoped to the workspace it was composed against", async () => {
    await mountCompose();
    fireEvent.click(screen.getByRole("button", { name: "4" }));
    fireEvent.click(within(screen.getAllByRole("menu")[0]).getByText("orchestrator"));
    fireEvent.change(screen.getByLabelText(/objective/i), { target: { value: "for workspace A" } });
    expect(screen.getByTestId("mf-units")).toHaveTextContent("1");

    useGui.getState().applyInitial({ workspace: "/other", arena: { ...arena, roster: [] }, feed: [], selected: null });
    await waitFor(() => expect(screen.getByTestId("mf-units")).toHaveTextContent("0"));
    expect(screen.getByLabelText(/objective/i)).toHaveValue("");
  });
});
