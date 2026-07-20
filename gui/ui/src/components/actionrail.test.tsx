import { render, fireEvent, screen } from "@testing-library/react";
import ActionRail from "./ActionRail";
import { ACTIONS, commandLabel } from "../lib/actions";
import type { AgentCard } from "../types";
import { expect, test, vi } from "vitest";

const base: AgentCard = {
  id: "worker-1", name: "worker-1", class: "worker", emblem: "⚔", color: "#22d3ee",
  group: "OPERATIVES", state: "DEPLOYED", seen_ts: 0, seen_ago: "3s", unread: 0, missions: 5,
  mission_unit: "missions", level: 9, xp_pct: 85, branch: "drover/worker-1", velocity_per_day: 0,
  contribution_pct: 0, tenure_ms: 0, task: { id: "t-c00001", title: "build persona cards", status: "claimed", lease_pct: 40 }, comms: [],
};
const rail = (card: AgentCard, on = { onOrder: vi.fn(), onReArm: vi.fn() }) => {
  render(<ActionRail card={card} onOrder={on.onOrder} onReArm={on.onReArm} />);
  return on;
};

test("RALLY carries a default nudge message + real command; onOrder gets (nudge,[id,msg]) (T-09, N03)", () => {
  const on = rail(base);
  const rally = screen.getByRole("button", { name: /rally/i });
  expect(rally).not.toBeDisabled();
  expect(rally.getAttribute("data-cmd")).toMatch(/^drover nudge worker-1 ".+"$/); // command surfaced
  fireEvent.click(rally);
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.RALLY, ["worker-1", expect.stringMatching(/.+/)]);
});

test("RALLY disabled on DOWN; ABORT hidden on DOWN (T-09)", () => {
  rail({ ...base, state: "DOWN", task: null });
  expect(screen.getByRole("button", { name: /rally/i })).toBeDisabled();
  expect(screen.queryByRole("button", { name: /abort/i })).toBeNull();
});

test("REQUEUE + ABORT require an active task (T-09)", () => {
  rail({ ...base, task: null });
  expect(screen.queryByRole("button", { name: /requeue/i })).toBeNull();
  expect(screen.queryByRole("button", { name: /abort/i })).toBeNull();
});

test("REQUEUE/ABORT/RECALL pass the right target ids (T-09, F03)", () => {
  const on = rail(base);
  fireEvent.click(screen.getByRole("button", { name: /requeue/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.REQUEUE, ["t-c00001"]);
  fireEvent.click(screen.getByRole("button", { name: /abort/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.ABORT, ["t-c00001"]);
  fireEvent.click(screen.getByRole("button", { name: /recall/i }));
  expect(on.onOrder).toHaveBeenCalledWith(ACTIONS.RECALL, ["worker-1"]);
});

test("RE-ARM opens the loadout editor — never onOrder, never a respawn/confirm (T-09, F03)", () => {
  const on = rail(base);
  fireEvent.click(screen.getByRole("button", { name: /re-?arm/i }));
  expect(on.onReArm).toHaveBeenCalledWith(base);
  expect(on.onOrder).not.toHaveBeenCalled();
});

test("commandLabel renders honest drover strings for each verb", () => {
  expect(commandLabel(ACTIONS.REQUEUE, ["t-1"])).toBe("drover task requeue t-1");
  expect(commandLabel(ACTIONS.RECALL, ["worker-1"])).toBe("drover leave worker-1");
  expect(commandLabel(ACTIONS.REDIRECT, ["ship it now"])).toBe('drover goal set "ship it now"');
  expect(commandLabel(ACTIONS.FRESH_RESTART, [])).toBe("drover up --fresh");
});
