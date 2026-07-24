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
        tasks: [{
          id: "t-1", title: "leaf", assignee: null, target_role: "coder",
          status: "queued", ready: true, blocked_by: [],
          gate_held: false, awaiting_answer: false, stranded: false,
        }],
      },
    ];
    useGui.setState({ arena: { ...base, board } });
    render(<ObjectiveBoard />);
    expect(screen.getByText(/coder/)).toBeInTheDocument();
  });

  it("draws a node with its blocker badges and an edge", () => {
    const mk = (id: string, over: Partial<import("../types").TaskNode> = {}) => ({
      id, title: id, assignee: null, target_role: null, status: "queued",
      ready: true, blocked_by: [] as string[], gate_held: false, awaiting_answer: false, stranded: false, ...over,
    });
    const board = [{
      key: "queued", label: "Queued", color: "#888",
      tasks: [mk("a"), mk("b", { ready: false, blocked_by: ["a"], gate_held: true, awaiting_answer: true })],
    }];
    const dep_edges = [{ from: "a", to: "b", satisfied: false }];
    useGui.setState({ arena: { ...base, board, dep_edges } });
    const { container } = render(<ObjectiveBoard />);
    expect(screen.getByText("a")).toBeInTheDocument();
    expect(screen.getByText("b")).toBeInTheDocument();
    // b is blocked + gate-held + awaiting -> all three pills present
    expect(container.querySelector(".dag-node[data-id='b'] .b-block")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='b'] .b-gate")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='b'] .b-ask")).toBeTruthy();
    // one drawn edge path
    expect(container.querySelectorAll("svg.dag-edges path").length).toBe(1);
  });

  it("renders a node grid with no edges when there are no deps", () => {
    const mk = (id: string) => ({
      id, title: id, assignee: null, target_role: null, status: "queued",
      ready: true, blocked_by: [] as string[], gate_held: false, awaiting_answer: false, stranded: false,
    });
    const board = [{ key: "queued", label: "Queued", color: "#888", tasks: [mk("x"), mk("y")] }];
    useGui.setState({ arena: { ...base, board, dep_edges: [] } });
    const { container } = render(<ObjectiveBoard />);
    expect(container.querySelectorAll(".dag-node").length).toBe(2);
    expect(container.querySelectorAll("svg.dag-edges path").length).toBe(0);
  });
});
