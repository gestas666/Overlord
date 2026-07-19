import { beforeEach, describe, expect, it } from "vitest";
import arenaFixture from "./fixtures/arena.json";
import type { Arena, FeedItem } from "./types";
import { FEED_CAP, useGui } from "./store";

const arena = arenaFixture as unknown as Arena;
const feed: FeedItem[] = arena.roster.length
  ? [{ id: 1, ts: arena.now - 3000, ago: "3s", kind: "task_done", verb: "MISSION COMPLETE", color_class: "v-green", agent: "worker-1", detail: "wire the watcher → done" }]
  : [];

describe("gui store", () => {
  beforeEach(() => useGui.getState().reset());

  it("applyInitial seeds workspace, arena, feed and selects the first hero", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: null });
    const s = useGui.getState();
    expect(s.workspace).toBe("/ws");
    expect(s.arena?.roster.length).toBe(7);
    expect(s.selected).toBe(arena.roster[0].id);
    expect(s.conn).toBe("live");
    expect(s.view).toBe("arena");
  });

  it("applyInitial restores a persisted selection, re-anchoring to the roster", () => {
    // A still-present persisted hero is honored (not clobbered by roster[0]).
    const persisted = arena.roster[2].id;
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: persisted });
    expect(useGui.getState().selected).toBe(persisted);
    // A stale persisted hero (no longer in the roster) falls back to roster[0].
    useGui.getState().reset();
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: "ghost-99" });
    expect(useGui.getState().selected).toBe(arena.roster[0].id);
  });

  it("selectHero + setView route both views", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: null });
    useGui.getState().selectHero("coder-1");
    useGui.getState().setView("armory");
    expect(useGui.getState().selected).toBe("coder-1");
    expect(useGui.getState().view).toBe("armory");
  });

  it("appendEvents dedupes by id and caps the ring buffer", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: null });
    useGui.getState().appendEvents(feed); // same id → no growth
    expect(useGui.getState().feed.length).toBe(1);
    const many: FeedItem[] = Array.from({ length: FEED_CAP + 50 }, (_, i) => ({ ...feed[0], id: 1000 + i }));
    useGui.getState().appendEvents(many);
    expect(useGui.getState().feed.length).toBe(FEED_CAP);
  });

  it("applySnapshot preserves the selection unless it vanished", () => {
    useGui.getState().applyInitial({ workspace: "/ws", arena, feed, selected: null });
    useGui.getState().selectHero("coder-1");
    useGui.getState().applySnapshot({ ...arena, now: arena.now + 1000 });
    expect(useGui.getState().selected).toBe("coder-1");
    useGui.getState().applySnapshot({ ...arena, roster: arena.roster.filter((a) => a.id !== "coder-1") });
    expect(useGui.getState().selected).toBe(arena.roster[0].id);
  });
});
