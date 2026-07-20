import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import ActionRail from "./ActionRail";
import ConfirmModal from "./ConfirmModal";
import { ACTIONS } from "../lib/actions";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude","droid"], models: ["opus","sonnet","haiku"],
    mcp: ["exa"], subagents: ["code-architect"], caps: { claude:{model:true,mcp:true,subagents:true}, droid:{model:false,mcp:false,subagents:false} } })),
  saveLoadout: vi.fn(async () => {}), herdAction: vi.fn(async () => ({ ok:true, code:0, stdout:"", stderr:"" })),
  personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}),
}));
const arena = arenaFixture as unknown as Arena;
const card: AgentCard = {
  id: "coder-1", name: "coder-1", class: "coder", emblem: "λ", color: "#60a5fa", group: "OPERATIVES",
  state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5, mission_unit: "missions",
  level: 9, xp_pct: 85, branch: "drover/coder-1", velocity_per_day: 0, contribution_pct: 0, tenure_ms: 0,
  task: { id: "t-1", title: "build", status: "claimed", lease_pct: 40 }, comms: [],
};

describe("a11y (DECK-N08/T-18)", () => {
  beforeEach(() => {
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace:"/ws", arena, feed:[], selected:null });
    // Reduced motion (DECK-N08) is honored purely via the deck.html
    // `@media (prefers-reduced-motion:reduce)` CSS — jsdom does NOT evaluate media
    // queries, so the reduced-motion pixels are verified in the Step-4 visual smoke,
    // not here. Stub matchMedia so any reduceMotion() probe (lib/motion.ts) is safe.
    vi.stubGlobal("matchMedia", (q: string) => ({
      matches: false, media: q, onchange: null,
      addEventListener: () => {}, removeEventListener: () => {},
      addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
    }));
  });

  it("labels every editor control", async () => {
    render(<LoadoutEditor class="coder" scope="class" onClose={() => {}} />);
    await screen.findByText("claude");
    expect(screen.getByRole("region", { name: /loadout editor — coder class/i })).toBeInTheDocument();
    expect(screen.getByLabelText("Previous runtime")).toBeInTheDocument();
    expect(screen.getByLabelText("Next runtime")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Model tier" })).toBeInTheDocument();
    expect(screen.getByLabelText("Doctrine")).toBeInTheDocument();
    expect(screen.getByLabelText("Add perk")).toBeInTheDocument();
    expect(screen.getByLabelText("Close loadout editor")).toBeInTheDocument();
  });

  it("ActionRail: every per-card control has an accessible name", () => {
    render(<ActionRail card={card} onOrder={() => {}} onReArm={() => {}} />);
    for (const name of [/rally/i, /re-?arm/i, /requeue/i, /abort/i, /recall/i]) {
      expect(screen.getByRole("button", { name })).toBeInTheDocument();
    }
  });

  it("ConfirmModal: alertdialog is labeled, controls named, AUTHORIZE takes visible focus", () => {
    render(<ConfirmModal action={ACTIONS.RECALL} consequence={"removes the unit"}
      command={"drover leave coder-1"} onAuthorize={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("alertdialog", { name: /recall/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /stand down/i })).toBeInTheDocument();
    // visible keyboard focus lands on AUTHORIZE (auto-focused on mount)
    expect(screen.getByRole("button", { name: /authorize/i })).toHaveFocus();
  });
});
