import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import ObjectiveBoard from "./ObjectiveBoard";
import { useGui } from "../store";
import type { Arena, DepEdge, TaskNode } from "../types";
import arenaFixture from "../fixtures/arena.json";
import * as api from "../api";

// After P4f the board imports `herdAction` from ../api — stub the module so a
// jsdom mount never shells out. Safe for the P4e tests below: neither ../store
// nor ../lib/dag imports ../api, and `herdAction` is the board's only ../api use.
vi.mock("../api", () => ({
  herdAction: vi.fn(async () => ({ ok: true, code: 0, stdout: "", stderr: "" })),
}));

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

describe("ObjectiveBoard prereq editing (P4f)", () => {
  const node = (id: string, over: Partial<TaskNode> = {}): TaskNode => ({
    id, title: id, assignee: null, target_role: null, status: "queued",
    ready: true, blocked_by: [], gate_held: false, awaiting_answer: false, stranded: false, ...over,
  });
  const seed = (tasks: TaskNode[], dep_edges: DepEdge[] = []) =>
    useGui.setState({
      arena: { ...base, board: [{ key: "queued", label: "Queued", color: "#888", tasks }], dep_edges },
    });

  beforeEach(() => {
    useGui.getState().reset();
    vi.mocked(api.herdAction).mockClear();
    vi.mocked(api.herdAction).mockResolvedValue({ ok: true, code: 0, stdout: "", stderr: "" });
  });

  it("adds a prerequisite via click-two-nodes and fires task_block", () => {
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));                                  // select A -> edit rail
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));   // arm pick-mode
    fireEvent.click(screen.getByText("B"));                                  // pick B as prereq
    expect(api.herdAction).toHaveBeenCalledWith("task_block", ["A", "--after", "B"]);
  });

  it("removes a prerequisite via the X and fires task_unblock", () => {
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B")], [{ from: "B", to: "A", satisfied: false }]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));                                  // select A -> rail lists B
    fireEvent.click(screen.getByRole("button", { name: /remove B/i }));
    expect(api.herdAction).toHaveBeenCalledWith("task_unblock", ["A", "--after", "B"]);
  });

  it("shows a non-queued node's prereqs read-only — chips, no ✕/+ (spec §4d)", () => {
    // Seeded WITH an edge: the load-bearing half of D2's read-only rail is that the
    // prereqs are still SHOWN (so the board keeps explaining why the task waited),
    // just without the ✕. Without an edge here the test can only prove the `+` is
    // gone, and hoisting the chip block under `editable` stays green.
    seed([node("A", { status: "claimed", assignee: "w1", ready: false, blocked_by: ["B"] }), node("B")],
      [{ from: "B", to: "A", satisfied: false }]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    const chip = container.querySelector(".pchip");
    expect(chip).toBeTruthy();
    expect(chip?.textContent ?? "").toContain("B");
    expect(screen.queryByRole("button", { name: /remove B/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /prerequisite/i })).toBeNull();
    expect(screen.getByText(/read-only once claimed/i)).toBeInTheDocument();
  });

  it("disarms pick-mode when the selected task is claimed mid-pick", () => {
    seed([node("A"), node("B")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
    // The watcher re-projects: a worker claimed A while the operator deliberated.
    act(() => seed([node("A", { status: "claimed", assignee: "w1" }), node("B")]));
    expect(screen.getByText(/read-only once claimed/i)).toBeInTheDocument();
    expect(container.querySelector(".dag-node[data-id='B'].inelig")).toBeNull();
    fireEvent.click(screen.getByText("B"));
    // Must NOT fire a `task_block` the store is certain to refuse; a plain select.
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("does not offer an ineligible pick and surfaces the store's refusal", async () => {
    // A already depends on B, so B-after-A would cycle: A must be inert in pick-mode.
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B")], [{ from: "B", to: "A", satisfied: false }]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("B"));                                  // select B
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));   // arm pick-mode
    expect(container.querySelector(".dag-node[data-id='A'].inelig")).toBeTruthy();
    fireEvent.click(screen.getByText("A"));                                  // ineligible -> no call
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("surfaces the store's refusal text when the funnel refuses", async () => {
    vi.mocked(api.herdAction).mockResolvedValueOnce({
      ok: false, code: 1, stdout: "",
      stderr: "Error: that edge would create a dependency cycle: A → B → A\n",
    });
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    fireEvent.click(screen.getByText("B"));
    expect(await screen.findByText(/dependency cycle/i)).toBeInTheDocument();
  });

  it("surfaces an IPC rejection instead of failing silently", async () => {
    vi.mocked(api.herdAction).mockRejectedValueOnce(new Error("Couldn't find the drover CLI"));
    seed([node("A"), node("B")]);
    render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    fireEvent.click(screen.getByText("B"));
    expect(await screen.findByText(/find the drover CLI/i)).toBeInTheDocument();
  });

  it("never offers the selected node itself as its own prerequisite", () => {
    seed([node("A"), node("B")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    // The dependent carries the edit rail, so it stays BRIGHT rather than
    // `.inelig` — `.inelig` is `opacity:.16`, which the rail (a CHILD of the node)
    // would inherit, making its own ✕ / `+ prerequisite` illegible. Its honest
    // ineligibility (spec §4d "self") is that clicking it fires no self-edge and
    // cancels pick-mode, Esc-style, keeping the rail open.
    expect(container.querySelector(".dag-node[data-id='A'].inelig")).toBeNull();
    fireEvent.click(screen.getByText("A"));
    expect(api.herdAction).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /pick a prerequisite/i })).toBeNull();
    // Esc semantics: a self-click CANCELS pick-mode without dropping the selection,
    // so the rail is still there to act on (the operator does not have to re-find A).
    expect(container.querySelector(".dag-node[data-id='A'].sel")).toBeTruthy();
    expect(container.querySelector(".dn-edit")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^\+ prerequisite$/ })).toBeInTheDocument();
  });

  it("dims a node that is already a prerequisite and refuses the pick", () => {
    // A already depends on B: re-offering B is the store's `AlreadyPresent`
    // no-op, so pick-mode must not offer it. C is unrelated -> stays eligible,
    // which proves the dimming discriminates instead of blanking the board.
    seed([node("A", { ready: false, blocked_by: ["B"] }), node("B"), node("C")],
      [{ from: "B", to: "A", satisfied: false }]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(container.querySelector(".dag-node[data-id='B'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeNull();
    fireEvent.click(container.querySelector(".dag-node[data-id='B']") as HTMLElement);
    expect(api.herdAction).not.toHaveBeenCalled();
    // An ineligible click is INERT: the rail, the selection and pick-mode all
    // survive. `.inelig` must therefore keep `pointer-events: auto` — with
    // `pointer-events:none` a real browser routes the click to `.dag`, whose
    // handler is the empty-canvas exit and would tear all three down. jsdom cannot
    // see that (it ignores pointer-events), so these are the only assertions that
    // encode the intended behaviour at all.
    expect(container.querySelector(".dn-edit")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='A'].sel")).toBeTruthy();
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
  });

  it("dims terminal (done/cancelled) nodes in pick-mode and refuses the pick", () => {
    seed([node("A"), node("D", { status: "done", ready: false }),
      node("X", { status: "cancelled", ready: false }), node("C")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(container.querySelector(".dag-node[data-id='D'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='X'].inelig")).toBeTruthy();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeNull();
    fireEvent.click(screen.getByText("D"));
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("exits pick-mode on Esc, keeping the selection (spec §4d)", () => {
    seed([node("A"), node("B"), node("C", { status: "done", ready: false })]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
    expect(container.querySelector(".dag-node[data-id='C'].inelig")).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    // Toggle label reverts and every `.inelig` dim lifts; A stays selected so the
    // rail is still there to act on.
    expect(screen.getByRole("button", { name: "+ prerequisite" })).toBeInTheDocument();
    expect(container.querySelector(".dag-node.inelig")).toBeNull();
    expect(container.querySelector(".dag-node[data-id='A'].sel")).toBeTruthy();
    fireEvent.click(screen.getByText("B")); // a plain re-select now, not a pick
    expect(api.herdAction).not.toHaveBeenCalled();
  });

  it("exits pick-mode and clears the selection on an empty-canvas click (spec §4d)", () => {
    seed([node("A"), node("B")]);
    const { container } = render(<ObjectiveBoard />);
    fireEvent.click(screen.getByText("A"));
    fireEvent.click(screen.getByRole("button", { name: /prerequisite/i }));
    expect(screen.getByRole("button", { name: /pick a prerequisite/i })).toBeInTheDocument();
    fireEvent.click(container.querySelector(".dag") as HTMLElement); // bare canvas
    // Pick-mode AND the selection drop, so the rail closes entirely.
    expect(container.querySelector(".dn-edit")).toBeNull();
    expect(container.querySelector(".dag-node.sel")).toBeNull();
    expect(container.querySelector(".dag-node.inelig")).toBeNull();
    expect(api.herdAction).not.toHaveBeenCalled();
  });
});
