import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import GatesTray from "./GatesTray";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

const base = arenaFixture as unknown as Arena;

describe("GatesTray", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders nothing when there are no gates", () => {
    useGui.setState({ arena: { ...base, gates: [] } });
    const { container } = render(<GatesTray onGate={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("lists open gates and fires APPROVE/HOLD with the task id", () => {
    const onGate = vi.fn();
    useGui.setState({
      arena: { ...base, gates: [{ task_id: "t-9", title: "deploy prod", state: "required" }] },
    });
    render(<GatesTray onGate={onGate} />);
    expect(screen.getByText("deploy prod")).toBeInTheDocument();
    expect(screen.getByText(/1 awaiting you/)).toBeInTheDocument();
    fireEvent.click(screen.getByText("APPROVE"));
    expect(onGate).toHaveBeenCalledWith(ACTIONS.GATE_APPROVE, "t-9");
    fireEvent.click(screen.getByText("HOLD"));
    expect(onGate).toHaveBeenCalledWith(ACTIONS.GATE_HOLD, "t-9");
  });
});
