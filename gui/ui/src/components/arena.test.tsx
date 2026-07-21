import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import arenaFixture from "../fixtures/arena.json";
import type { Arena, FeedItem } from "../types";
import { useGui } from "../store";
import RosterRail from "./RosterRail";
import LowerThird from "./LowerThird";
import LoadoutPreview from "./LoadoutPreview";
import Chronicle from "./Chronicle";
import ObjectiveBoard from "./ObjectiveBoard";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null), setSelectedHero: vi.fn(async () => {}) }));
const arena = arenaFixture as unknown as Arena;
const seed = () => useGui.getState().applyInitial({ workspace: "/ws", arena, feed: [], selected: null });

describe("arena", () => {
  beforeEach(() => { useGui.getState().reset(); seed(); });

  it("roster groups agents into COMMAND / OPERATIVES / RECON with one card each", () => {
    render(<RosterRail />);
    expect(screen.getByText("COMMAND")).toBeInTheDocument();
    expect(screen.getByText("OPERATIVES")).toBeInTheDocument();
    expect(screen.getByText("RECON")).toBeInTheDocument();
    expect(document.querySelectorAll(".rcard").length).toBe(7);
    expect(document.querySelector(".rcard.down")).toBeTruthy(); // researcher-1 is DOWN
  });

  it("lower-third shows the honest level treatment (name, LV, state, tier)", () => {
    render(<LowerThird />);
    expect(screen.getByText("OVERLORD")).toBeInTheDocument();
    // 6 missions → LV 3 (derived), NOT the mockup's illustrative LV 12
    expect(screen.getByText(/LV 3/)).toBeInTheDocument();
    expect(screen.getByText(/DEPLOYED/)).toBeInTheDocument();
    expect(screen.getByText(/APEX TIER/)).toBeInTheDocument();
    expect(screen.getByText(/6 INTEGRATIONS/)).toBeInTheDocument(); // orchestrator mission_unit
  });

  it("loadout preview shows the selected class build with rarity", () => {
    render(<LoadoutPreview />);
    expect(screen.getByText("opus")).toBeInTheDocument();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText("socraticode")).toBeInTheDocument();      // gear chip
    expect(screen.getByText("code-architect")).toBeInTheDocument();    // summon chip
    // Honest runtime: the fixture's null runtime renders "—", never the mockup's "claude".
    expect(document.querySelector("#ipRuntime")?.textContent).toBe("—");
    expect(screen.queryByText("claude")).toBeNull();
  });

  it("chronicle maps kinds to verbs", () => {
    const feed: FeedItem[] = [
      { id: 1, ts: arena.now - 3000, ago: "3s", kind: "task_done", verb: "MISSION COMPLETE", color_class: "v-green", agent: "worker-1", detail: "wire the watcher → done", task_id: null },
      { id: 2, ts: arena.now - 22000, ago: "22s", kind: "task_fail", verb: "FAILED", color_class: "v-red", agent: "coder-1", detail: "cargo test failed", task_id: null },
    ];
    useGui.getState().appendEvents(feed);
    render(<Chronicle />);
    expect(screen.getByText("MISSION COMPLETE")).toBeInTheDocument();
    expect(document.querySelector(".v-red")).toBeTruthy();
  });

  it("objective board keeps cancelled as its own muted lane", () => {
    render(<ObjectiveBoard />);
    const done = screen.getByText("Complete").closest(".lane")!;
    expect(within(done as HTMLElement).queryByText(/cancelled/i)).toBeNull();
    expect(screen.getByText("Cancelled")).toBeInTheDocument();
  });
});
