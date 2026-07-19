import { render, fireEvent } from "@testing-library/react";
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
