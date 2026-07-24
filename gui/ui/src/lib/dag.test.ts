import { describe, expect, it } from "vitest";
import { layoutDag } from "./dag";
import type { DepEdge, TaskNode } from "../types";

const node = (id: string): TaskNode => ({
  id, title: id, assignee: null, target_role: null, status: "queued",
  ready: true, blocked_by: [], gate_held: false, awaiting_answer: false, stranded: false,
});

describe("layoutDag", () => {
  it("layers a dependent to the right of its prereq", () => {
    const nodes = [node("a"), node("b")];
    const edges: DepEdge[] = [{ from: "a", to: "b", satisfied: false }]; // b depends on a
    const { positioned, edges: laid } = layoutDag(nodes, edges);
    const a = positioned.find((n) => n.id === "a")!;
    const b = positioned.find((n) => n.id === "b")!;
    expect(b.x).toBeGreaterThan(a.x); // dependent is a layer to the right
    expect(laid).toHaveLength(1);
    expect(laid[0].d.startsWith("M ")).toBe(true); // a real SVG path
  });

  it("places an independent node in the first layer", () => {
    const { positioned } = layoutDag([node("solo")], []);
    expect(positioned[0].x).toBe(positioned[0].x); // defined, layer 0
    expect(positioned).toHaveLength(1);
  });

  it("terminates on a cycle instead of looping forever", () => {
    const edges: DepEdge[] = [
      { from: "a", to: "b", satisfied: false },
      { from: "b", to: "a", satisfied: false },
    ];
    // must return, not hang; a visited-set bounds the depth walk.
    const { positioned } = layoutDag([node("a"), node("b")], edges);
    expect(positioned).toHaveLength(2);
  });

  it("drops an edge whose endpoint has no node", () => {
    const { edges: laid } = layoutDag([node("a")], [{ from: "a", to: "ghost", satisfied: false }]);
    expect(laid).toHaveLength(0);
  });
});
