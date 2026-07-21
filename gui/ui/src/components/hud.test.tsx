import { render, fireEvent, screen } from "@testing-library/react";
import App from "../App";
import { useGui } from "../store";
import arena from "../fixtures/arena.json";
import type { Arena } from "../types";
import { beforeEach, expect, test, vi } from "vitest";

// Components stay mock-free — only App/api touch Tauri. Rendering the real <App/>
// here (integration) otherwise fires `initListeners`/`personaImage` at a backend
// that jsdom has no `__TAURI_INTERNALS__` for, leaking unhandled rejections that
// fail the vitest run (not the assertions). Stub the whole api surface — the same
// pattern App.test.tsx / arena.test.tsx use. The store is seeded directly below,
// so no api call is exercised by these tests.
vi.mock("../api", () => ({
  initListeners: vi.fn(async () => () => {}),
  listRecents: vi.fn(async () => ({ recents: [], last_valid: null })),
  openWorkspace: vi.fn(async () => {}),
  pickFolder: vi.fn(async () => null),
  personaImage: vi.fn(async () => null),
  setSelectedHero: vi.fn(),
  announcerStatus: vi.fn(async () => ({ available: true, reason: null, muted: false })),
  setAnnouncerMuted: vi.fn(async () => {}),
}));

beforeEach(() => {
  useGui.getState().reset();
  useGui.getState().applyInitial({ workspace: "/ws", arena: arena as unknown as Arena, feed: [], selected: null });
});

test("key 3 routes to the HUD; 1/2/3 switch views", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(useGui.getState().view).toBe("hud");
  fireEvent.keyDown(window, { key: "1" });
  expect(useGui.getState().view).toBe("arena");
});

test("HUD renders squad bands with one card per roster agent", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // one card per fixture agent (7)
  expect(screen.getAllByTestId("agent-card")).toHaveLength(7);
  // squad bands present
  expect(screen.getByText("COMMAND")).toBeInTheDocument();
  expect(screen.getByText("OPERATIVES")).toBeInTheDocument();
  expect(screen.getByText("RECON")).toBeInTheDocument();
  // the down agent's card is flagged desaturated
  const down = screen.getByTestId("agent-card-researcher-1");
  expect(down.className).toMatch(/\bdown\b/);
});

test("a custom-role agent (novel class, group RECON) still renders on stage (HUD-F02)", async () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // Grouping is DTO-driven (`c.group`), not hardcoded class→band literals: a
  // custom `drover <role>` agent buckets to RECON with a novel class and MUST
  // still reach the stage (no silent data loss). Inject via applySnapshot only —
  // the golden fixture stays untouched.
  const cur = useGui.getState().arena as Arena;
  const recon = cur.roster.find((c) => c.group === "RECON")!;
  useGui.getState().applySnapshot({
    ...cur,
    roster: [...cur.roster, { ...recon, id: "cto-1", class: "cto", name: "Chief" }],
  });
  expect(await screen.findByTestId("agent-card-cto-1")).toBeInTheDocument();
});

test("herd pulse renders the honest derived fixture stats", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // Assert the real derived numbers, not just the static header: tasks-complete
  // (done/total), agents-live (roster non-DOWN / total) and avg-delivery.
  const pv = (label: string) =>
    screen.getByText(label).parentElement!.querySelector(".pv")!.textContent;
  expect(pv("Tasks complete")).toBe("6/17");
  expect(pv("Agents live")).toBe("6/7");
  expect(pv("Avg delivery")).toBe("84ms");
});

test("card face pins DTO-derived tier + persona name (HUD-F03)", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // Group/tier/task render via CSS `::before content:attr(data-*)` (invisible to
  // jsdom), so assert the data-attribute + real-text name directly on the card.
  const card = screen.getByTestId("agent-card-orchestrator");
  expect(card.querySelector(".tier")!.getAttribute("data-tier")).toBe("APEX");
  expect(card.querySelector(".nm")!.textContent).toBe("Overlord");
});

test("a new event flashes the matching target card", async () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  // worker-1 -> reviewer-1 send: append an event and assert reviewer-1 flashes
  useGui.getState().appendEvents([{ id: 999, ts: Date.now(), ago: "now", kind: "send",
    verb: "COMMS", color_class: "v-dim", agent: "worker-1", detail: "→ reviewer-1", task_id: null }]);
  const target = await screen.findByTestId("agent-card-reviewer-1");
  expect(target.className).toMatch(/\bhit\b/);
});

test("overview shows alerts, pulse and chronicle; alert click selects agent", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(screen.getByText(/SYSTEM ALERTS/i)).toBeInTheDocument();
  expect(screen.getByText(/HERD PULSE/i)).toBeInTheDocument();
  // clicking the DOWN alert selects researcher-1
  fireEvent.click(screen.getByText(/researcher-1 DOWN/i));
  expect(useGui.getState().selected).toBe("researcher-1");
});

test("selecting a card shows the inspector; esc returns to overview", () => {
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  fireEvent.click(screen.getByTestId("agent-card-orchestrator"));
  // inspector fields
  expect(screen.getByText(/CURRENT TASK/i)).toBeInTheDocument();
  expect(screen.getByText(/Integrating reviewer-1's verdict/i)).toBeInTheDocument();
  expect(screen.getByText(/APEX/)).toBeInTheDocument();
  // esc → overview
  fireEvent.keyDown(window, { key: "Escape" });
  expect(useGui.getState().selected == null || screen.queryByText(/CURRENT TASK/i) === null).toBe(true);
});

test("reduced motion emits no ambient animateMotion; 0 agents shows empty state", async () => {
  window.matchMedia = ((q: string) => ({ matches: /reduce/.test(q), media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  render(<App />);
  fireEvent.keyDown(window, { key: "3" });
  expect(document.querySelectorAll("#tracks animateMotion").length).toBe(0);
  // empty herd
  useGui.getState().applySnapshot({ ...(useGui.getState().arena as Arena), roster: [], graph: { edges: [] } });
  // Concurrent React (RTL 16) flushes an out-of-act store update on the next
  // microtask, so await the re-render — same pattern as the flash test above.
  expect(await screen.findByTestId("hud-empty")).toBeInTheDocument();
});
