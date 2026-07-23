import { beforeEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import ObjectiveBoard from "./ObjectiveBoard";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("ObjectiveBoard target_role badge", () => {
  beforeEach(() => useGui.getState().reset());

  it("shows a pooled task's target role", () => {
    const board = [
      {
        key: "queued", label: "Queued", color: "#888",
        tasks: [{ id: "t-1", title: "leaf", assignee: null, target_role: "coder" }],
      },
    ];
    useGui.setState({ arena: { ...base, board } });
    render(<ObjectiveBoard />);
    expect(screen.getByText(/coder/)).toBeInTheDocument();
  });
});
