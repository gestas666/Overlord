import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "./App";
import { useGui } from "./store";

// Components stay mock-free — only App touches ../api, so we stub it here so the
// shell renders without a live Tauri backend.
vi.mock("./api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
}));

describe("App shell", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders the workspace gate until a workspace opens", () => {
    render(<App />);
    expect(screen.getByText(/open a drover workspace/i)).toBeInTheDocument();
  });
});
