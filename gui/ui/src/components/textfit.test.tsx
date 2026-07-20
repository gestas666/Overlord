import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, AgentCard } from "../types";
import { useGui } from "../store";
import LoadoutEditor from "./LoadoutEditor";
import BayCard from "./BayCard";
import ComposeSlot from "./ComposeSlot";
import ActionRail from "./ActionRail";
import ConfirmModal from "./ConfirmModal";
import { ACTIONS } from "../lib/actions";

vi.mock("../api", () => ({
  loadoutOptions: vi.fn(async () => ({ roles: [], runtimes: ["claude"], models: ["opus","sonnet","haiku"],
    mcp: [], subagents: [], caps: { claude: { model: true, mcp: true, subagents: true } } })),
  saveLoadout: vi.fn(async () => {}), herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
  personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}),
}));

const LONG = "an-extraordinarily-long-standing-directive-that-would-blow-out-any-fixed-width-chip-box-by-a-mile";
const arena = arenaFixture as unknown as Arena;
const longCard: AgentCard = {
  id: LONG, name: LONG, class: "coder", emblem: "λ", color: "#60a5fa", group: "OPERATIVES",
  state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5, mission_unit: "missions",
  level: 9, xp_pct: 85, branch: LONG, velocity_per_day: 0, contribution_pct: 0, tenure_ms: 0,
  task: { id: "t-1", title: LONG, status: "claimed", lease_pct: 40 }, comms: [],
};

describe("text-fit (DECK-N05/T-17)", () => {
  beforeEach(() => {
    useGui.getState().reset();
    // seed a coder loadout carrying a monstrous perk/gear/subagent
    const a = structuredClone(arena);
    const lo = a.loadouts.find((l) => l.class === "coder")!;
    lo.perks = [LONG]; lo.gear = [LONG]; lo.subagents = [LONG]; lo.doctrine = LONG;
    useGui.getState().applyInitial({ workspace: "/ws", arena: a, feed: [], selected: null });
  });

  it("LoadoutEditor: every long chip truncates and keeps the full value in title", () => {
    render(<LoadoutEditor class="coder" scope="agent" agentId="coder-1" />);
    // full value recoverable on hover, inner span carries the ellipsis class
    const chips = screen.getAllByTitle(LONG);
    expect(chips.length).toBeGreaterThanOrEqual(3);           // perk + gear + subagent
    for (const c of chips) expect(c.querySelector(".chiptext")).not.toBeNull();
    // the RE-ARM NOW command line + scope note ellipsize
    expect(document.querySelector(".loadout-editor .rearmnow .cc")).not.toBeNull();
    expect(document.querySelector(".loadout-editor .scope-note")).not.toBeNull();
  });

  it("BayCard: name + task + branch are title-recoverable and carry the ellipsis contract", () => {
    render(<BayCard card={longCard} bay={1} />);
    // name id → title on the .nmid span; task title + branch → title on their rows
    expect(document.querySelector(`.bay .nm .nmid[title="${LONG}"]`)).not.toBeNull();
    expect(document.querySelector(`.bay .task[title="${LONG}"]`)).not.toBeNull();
    expect(document.querySelector(`.bay .branch[title="${LONG}"]`)).not.toBeNull();
  });

  it("ComposeSlot: a long CUSTOM role never renders blank and stays title-recoverable", () => {
    render(<ComposeSlot bay={1} slot={{ role: LONG, runtime: null }} roles={[LONG]} runtimes={["claude"]}
      caps={{ model: true, mcp: true, subagents: true }}
      onPick={() => {}} onClear={() => {}} onRuntime={() => {}} onEditLoadout={() => {}} />);
    expect(screen.getByTitle(LONG)).toBeInTheDocument();       // .rn title=role
    expect(screen.getByText(/custom role/i)).toBeInTheDocument();
  });

  it("ActionRail: the surfaced cmdline exists for a pathologically long id", () => {
    render(<ActionRail card={longCard} onOrder={() => {}} onReArm={() => {}} />);
    expect(document.querySelector(".rail .cmdline")).not.toBeNull();
  });

  it("ConfirmModal: the command line .cx truncates a long command", () => {
    render(<ConfirmModal action={ACTIONS.RECALL} consequence={"line one\nline two"}
      command={`drover leave ${LONG}`} onAuthorize={() => {}} onClose={() => {}} />);
    expect(document.querySelector(".modal .cmdline .cx")).not.toBeNull();
    expect(screen.getByText(`drover leave ${LONG}`)).toBeInTheDocument(); // full command recoverable
  });
});
