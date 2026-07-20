import { beforeEach, describe, expect, it, vi } from "vitest";

const listeners: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    listeners[name] = cb;
    return () => {};
  }),
}));
const invoked: Array<[string, unknown]> = [];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: unknown) => {
    invoked.push([cmd, args]);
    if (cmd === "announcer_status") return { available: false, reason: "nope", muted: true };
    if (cmd === "set_announcer_muted") return (args as { muted: boolean }).muted;
    return null;
  }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import { announcerStatus, initListeners, setAnnouncerMuted } from "./api";
import { useGui } from "./store";

// Payload shapes below mirror the real Rust wire contract (gui/src-tauri/src/
// {dto.rs, main.rs}) as of the Phase D reconciliation: `announce` carries a
// monotonic `id`, and `announce_done`'s payload is an object `{ id, error }`
// — never a bare string — so the webview can tell a stale done apart from
// the announcement it is currently showing.
describe("announcer IPC", () => {
  beforeEach(() => {
    useGui.getState().reset();
    invoked.length = 0;
  });

  it("an announce event lands in the store", async () => {
    await initListeners();
    listeners["announce"]({
      payload: {
        id: 1, state: "speaking", utterance: "Coder. Lease expired.", verb: "Lease expired",
        agent: "coder-1", severity: "warn", suppressed_reason: null, ts: 1,
      },
    });
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLog).toHaveLength(1);
  });

  it("announce_done for the matching id returns the strip to ready", async () => {
    await initListeners();
    listeners["announce"]({
      payload: {
        id: 1, state: "speaking", utterance: "x", verb: "v", agent: "a",
        severity: "warn", suppressed_reason: null, ts: 1,
      },
    });
    listeners["announce_done"]({ payload: { id: 1, error: null } });
    expect(useGui.getState().voxState).toBe("ready");
  });

  it("a stale announce_done id is ignored, leaving a newer utterance SPEAKING (VOX-N03, Phase D reconciliation)", async () => {
    await initListeners();
    listeners["announce"]({
      payload: {
        id: 1, state: "speaking", utterance: "first", verb: "v", agent: "a",
        severity: "warn", suppressed_reason: null, ts: 1,
      },
    });
    listeners["announce"]({
      payload: {
        id: 2, state: "speaking", utterance: "second", verb: "v", agent: "a",
        severity: "warn", suppressed_reason: null, ts: 2,
      },
    });
    listeners["announce_done"]({ payload: { id: 1, error: null } }); // stale — superseded utterance
    expect(useGui.getState().voxState).toBe("speaking");
    listeners["announce_done"]({ payload: { id: 2, error: null } }); // current
    expect(useGui.getState().voxState).toBe("ready");
  });

  it("announcerStatus mirrors availability and mute into the store", async () => {
    await announcerStatus();
    expect(useGui.getState().voxState).toBe("offline");
    expect(useGui.getState().voxReason).toBe("nope");
    expect(useGui.getState().voxMuted).toBe(true);
  });

  it("setAnnouncerMuted invokes the command and mirrors the applied value", async () => {
    await setAnnouncerMuted(true);
    expect(invoked).toContainEqual(["set_announcer_muted", { muted: true }]);
    expect(useGui.getState().voxMuted).toBe(true);
  });
});
