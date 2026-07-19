import { render, fireEvent, screen } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test } from "vitest";

beforeEach(() => {
  useGui.getState().reset();
  useGui.getState().applyInitial({ workspace: "/ws", arena: arena as unknown as Arena, feed: [], selected: null });
});

test("key 3 routes to the HUD; 1/2/3 switch views", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(useGui.getState().view).toBe("hud");
  fireEvent.keyDown(window, { key: "1" });
  expect(useGui.getState().view).toBe("arena");
});

test("HUD renders squad bands with one card per roster agent", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // one card per fixture agent (7)
  expect(screen.getAllByTestId("agent-card")).toHaveLength(7);
  // squad bands present
  expect(screen.getByText("COMMAND")).toBeInTheDocument();
  expect(screen.getByText("OPERATIVES")).toBeInTheDocument();
  expect(screen.getByText("RECON")).toBeInTheDocument();
  // the down agent's card is flagged desaturated
  const down = screen.getByTestId("agent-card-researcher-1");
  expect(down.className).toMatch(/\bdown\b/);
});
