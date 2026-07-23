import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import MissionControlBar from "./MissionControlBar";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("MissionControlBar dispatch mode", () => {
  beforeEach(() => useGui.getState().reset());

  it("shows the resolved mode + source and fires dispatch_mode on select", () => {
    const onOrder = vi.fn();
    useGui.setState({
      arena: {
        ...base,
        objective: { ...base.objective, live: true },
        dispatch_mode: "gated",
        dispatch_mode_source: "run override",
      },
    });
    render(<MissionControlBar onText={() => {}} onOrder={onOrder} />);
    expect(screen.getByText("(run override)")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "gated" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "manual" }));
    expect(onOrder).toHaveBeenCalledWith(ACTIONS.DISPATCH_MODE, ["manual"]);
  });
});
