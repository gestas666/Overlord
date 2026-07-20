import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import * as api from "../api";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(),
  saveLoadout: vi.fn(async () => {}),
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(async () => {}),
}));
// Isolate LoadoutEditor from the (Task 9) ConfirmModal internals.
vi.mock("./ConfirmModal", () => ({
  default: ({ command, onAuthorize }: { command: string; onAuthorize: () => void }) => (
    <div role="alertdialog">
      <span data-testid="cmd">{command}</span>
      <button onClick={onAuthorize}>AUTHORIZE</button>
    </div>
  ),
}));

const OPTS = {
  roles: ["orchestrator", "worker", "coder", "reviewer", "researcher"],
  runtimes: ["claude", "droid"],
  models: ["opus", "sonnet", "haiku"],
  mcp: ["exa", "context7", "socraticode", "lean-ctx"],
  subagents: ["code-architect", "code-reviewer", "web-researcher"],
  caps: {
    claude: { model: true, mcp: true, subagents: true },
    droid: { model: false, mcp: false, subagents: false },
  },
};
const arena = arenaFixture as unknown as Arena;

describe("LoadoutEditor", () => {
  beforeEach(() => {
    (api.loadoutOptions as unknown as ReturnType<typeof vi.fn>).mockResolvedValue(OPTS);
    (api.saveLoadout as unknown as ReturnType<typeof vi.fn>).mockClear();
    (api.herdAction as unknown as ReturnType<typeof vi.fn>).mockClear();
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });
  });

  it("states its CLASS scope, seeds the six fields, and saves atomically with an apply-on-next-spawn banner", async () => {
    render(<LoadoutEditor class="coder" scope="class" />);
    expect(screen.getByText(/editing the coder class — affects all coders/i)).toBeInTheDocument();
    await screen.findByText("claude");                       // runtime cycler current, options loaded
    expect(screen.getByLabelText("Doctrine")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "SAVE" }));
    await screen.findByText(/SAVED — applies on next spawn/i);
    expect(api.saveLoadout).toHaveBeenCalledTimes(1);        // ATOMIC — one call
    expect((api.saveLoadout as unknown as ReturnType<typeof vi.fn>).mock.calls[0][0].class).toBe("coder");
  });

  it("reads cli_caps (not a re-encoded table): droid greys gear+subagents and disables model, each with a reason", async () => {
    render(<LoadoutEditor class="coder" scope="class" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByLabelText("Next runtime"));  // claude → droid
    expect(await screen.findByText("droid")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /APEX/ })).toBeDisabled();      // model_flag None
    expect(screen.getByText(/no --model flag/i)).toBeInTheDocument();
    expect(screen.getByText(/has no MCP support/i)).toBeInTheDocument();       // gear reason
    expect(screen.getByText(/cannot spawn subagents/i)).toBeInTheDocument();   // subagents reason
  });

  it("guards RE-ARM NOW behind a confirm, then fires drover respawn for the scope", async () => {
    const { unmount } = render(<LoadoutEditor class="coder" scope="class" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByRole("button", { name: /RE-ARM NOW/ }));
    expect(screen.getByRole("alertdialog")).toBeInTheDocument();
    expect(screen.getByTestId("cmd").textContent).toBe("drover respawn --class coder");
    fireEvent.click(screen.getByRole("button", { name: "AUTHORIZE" }));
    await vi.waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("respawn", ["--class", "coder"]));
    unmount();

    (api.herdAction as unknown as ReturnType<typeof vi.fn>).mockClear();
    render(<LoadoutEditor class="coder" scope="agent" agentId="coder-1" />);
    await screen.findByText("claude");
    fireEvent.click(screen.getByRole("button", { name: /RE-ARM NOW/ }));
    fireEvent.click(screen.getByRole("button", { name: "AUTHORIZE" }));
    await vi.waitFor(() => expect(api.herdAction).toHaveBeenCalledWith("respawn", ["coder-1"]));
  });
});
