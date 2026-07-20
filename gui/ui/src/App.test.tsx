import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import App from "./App";
import { useGui } from "./store";
import type { Arena } from "./types";

// Components stay mock-free — only App touches ../api, so we stub it here so the
// shell renders without a live Tauri backend.
vi.mock("./api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  personaImage: vi.fn(async () => null),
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
  setAnnouncerMuted: vi.fn(async () => {}),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
}));

describe("App shell", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders the workspace gate until a workspace opens", () => {
    render(<App />);
    expect(screen.getByText(/open a drover workspace/i)).toBeInTheDocument();
  });

  it("the VOX strip is present in every view", async () => {
    const arena = (await import("./fixtures/arena.json")).default as unknown as Arena;
    useGui.getState().applyInitial({
      workspace: "/tmp/ws", arena, feed: [], selected: null,
    });
    const { rerender } = render(<App />);
    for (const view of ["arena", "armory", "hud", "deck"] as const) {
      useGui.getState().setView(view);
      rerender(<App />);
      expect(
        document.querySelector(".vox"),
        `VOX strip missing in the ${view} view`,
      ).toBeTruthy();
      // Review finding (Task 16): the prior assertion was view-independent
      // (TopNav renders unconditionally), so a silently-failed setView would
      // still pass every iteration. Assert the view actually switched too.
      // Scoped to the "Views" tablist specifically — Arena's own Feed
      // subtabs (Chronicle/Objective Board) also use role="tab", so an
      // unscoped query matches more than one selected tab while on Arena.
      const viewTabs = within(screen.getByRole("tablist", { name: /views/i }));
      expect(
        viewTabs.getByRole("tab", { selected: true }),
        `tablist did not select the ${view} tab`,
      ).toHaveAttribute("id", `tab-${view}`);
    }
  });
});
