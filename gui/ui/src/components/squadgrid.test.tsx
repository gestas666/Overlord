import { useState } from "react";
import { render, fireEvent, screen, within } from "@testing-library/react";
import SquadGrid from "./SquadGrid";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn() }));

const seed = (roster?: Arena["roster"]) => {
  const a = arena as unknown as Arena;
  useGui.getState().applyInitial({
    workspace: "/ws",
    arena: roster ? { ...a, roster } : a,
    feed: [], selected: null,
  });
};

// SquadGrid is Deck-controlled (R6) — no internal size state. This harness owns
// gridSize/onGridSize so clicking a .gridsel button re-renders at the new size.
function Grid({ initial = 8 }: { initial?: number }) {
  const [gridSize, setGridSize] = useState(initial);
  return <SquadGrid gridSize={gridSize} onGridSize={setGridSize} />;
}

beforeEach(() => useGui.getState().reset());

test("renders one bay card per roster agent at grid >= roster (T-08)", () => {
  seed(); // fixture = 7 agents; default grid size 8 fits all
  render(<Grid />);
  expect(screen.getAllByTestId(/^bay-/).filter((el) => el.dataset.testid?.startsWith("bay-")).length).toBeGreaterThanOrEqual(7);
  // a spare cell exists → OPEN-BAY (routes to compose), NOT off-deck
  expect(screen.getByTestId("open-bay")).toBeInTheDocument();
  expect(screen.queryByTestId("off-deck")).toBeNull();
});

test("bay card pins DTO-derived tier, signature color and name (T-08, N03)", () => {
  seed();
  render(<Grid />);
  const card = screen.getByTestId("bay-orchestrator");
  expect(card.querySelector(".tier")!.getAttribute("data-tier")).toBe("APEX"); // loadouts[orchestrator].model_tier
  expect(card.querySelector(".nm")!.textContent).toContain("orchestrator");
  expect(card.getAttribute("style")).toMatch(/--nc:\s*#F59E0B/i); // AgentCard.color
});

test("grid-size selector shrinks visible bays and reveals OFF-DECK (T-08)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" })); // 2 bays: 1 card + OFF-DECK
  expect(screen.getByTestId("off-deck")).toBeInTheDocument();
  expect(screen.queryByTestId("open-bay")).toBeNull();
  // OFF-DECK is honest: it counts the hidden units by state, never dropping any
  expect(within(screen.getByTestId("off-deck")).getByText(/\+6/)).toBeInTheDocument();
});

test("attention-first ONLY on overflow: DOWN/HOLDING/unread precede healthy (T-08, N03)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" }));
  // cap = size-1 = 1 shown; researcher-1 is the only DOWN unit → it must be shown, never hidden
  expect(screen.getByTestId("bay-researcher-1")).toBeInTheDocument();
});

test("OFF-DECK opens a scrollable overflow list of EVERY hidden unit (T-08)", () => {
  seed();
  render(<Grid />);
  fireEvent.click(screen.getByRole("button", { name: "2" }));
  fireEvent.click(screen.getByTestId("off-deck"));
  const list = screen.getByTestId("overflow-list");
  // all 6 hidden units are listed (never a "show all" that still hides units)
  expect(within(list).getAllByTestId(/^overflow-unit-/)).toHaveLength(6);
});

test("zero agents → empty state prompting Compose (T-08)", () => {
  seed([]);
  const spy = vi.spyOn(useGui.getState(), "setDeckMode");
  render(<Grid />);
  const empty = screen.getByTestId("deck-empty");
  expect(empty).toBeInTheDocument();
  fireEvent.click(within(empty).getByRole("button", { name: /compose/i }));
  expect(spy).toHaveBeenCalledWith("compose");
});
