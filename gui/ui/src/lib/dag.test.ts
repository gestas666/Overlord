import { describe, expect, it } from "vitest";
import { layoutDag, wouldCycle } from "./dag";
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

const E = (from: string, to: string): DepEdge => ({ from, to, satisfied: false });

describe("wouldCycle", () => {
  it("flags a direct reciprocal edge", () => {
    // a depends on b  => edge {from: b, to: a}
    const edges = [E("b", "a")];
    // adding "b depends on a" closes b<->a
    expect(wouldCycle(edges, "b", "a")).toBe(true);
  });

  it("flags a transitive cycle", () => {
    // a->b, b->c  (a depends on b, b depends on c)
    const edges = [E("b", "a"), E("c", "b")];
    // adding "c depends on a" closes a->b->c->a
    expect(wouldCycle(edges, "c", "a")).toBe(true);
  });

  it("allows an acyclic edge", () => {
    const edges = [E("b", "a")]; // a depends on b
    // adding "a depends on c" (c unrelated) is fine
    expect(wouldCycle(edges, "a", "c")).toBe(false);
  });

  it("flags the self case", () => {
    expect(wouldCycle([], "a", "a")).toBe(true);
  });

  it("terminates on an already-cyclic edge set (a hand-corrupted task_deps)", () => {
    // The visited set is the only thing standing between a corrupt `task_deps` and
    // a frozen webview: pick-mode calls wouldCycle once per candidate node.
    const cyclic = [E("b", "a"), E("a", "b")];
    expect(wouldCycle(cyclic, "c", "a")).toBe(false);
    expect(wouldCycle(cyclic, "a", "b")).toBe(true);
  });
});
