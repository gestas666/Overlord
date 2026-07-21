import { beforeEach, describe, expect, it } from "vitest";
import arenaFixture from "./fixtures/arena.json";
import type { Announce, Arena, FeedItem } from "./types";
import { FEED_CAP, VOX_LOG_CAP, useGui } from "./store";

const arena = arenaFixture as unknown as Arena;
const feed: FeedItem[] = arena.roster.length
  ? [{ id: 1, ts: arena.now - 3000, ago: "3s", kind: "task_done", verb: "MISSION COMPLETE", color_class: "v-green", agent: "worker-1", detail: "wire the watcher → done", task_id: null }]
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

describe("VOX announcer slice", () => {
  beforeEach(() => useGui.getState().reset());

  // `id` is the monotonic correlation id `AnnounceDto` carries (Phase D
  // reconciliation) — defaulted here so callers that don't care about
  // correlation (most of these tests) stay terse.
  const spoken = (utterance: string, id = 1): Announce => ({
    id, state: "speaking", utterance, verb: "Lease expired", agent: "coder-1",
    severity: "warn", suppressed_reason: null, ts: 1,
  });
  const muted = (utterance: string): Announce => ({
    ...spoken(utterance), state: "suppressed", suppressed_reason: "muted",
  });

  it("a spoken announcement sets SPEAKING and the live line", () => {
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired."));
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLine).toBe("Coder. Lease expired.");
  });

  it("a suppressed announcement logs but never becomes the live line", () => {
    useGui.getState().applyAnnounce(muted("Coder. Lease expired."));
    // Pinned to the exact expected state, not just "isn't speaking" — an
    // implementation that wrongly forced "offline" or "muted" on a
    // suppressed line with nothing else blocking would still pass a weaker
    // `not.toBe("speaking")` assertion.
    expect(useGui.getState().voxState).toBe("ready");
    expect(useGui.getState().voxLine).toBeNull();
    expect(useGui.getState().voxLog[0].suppressed_reason).toBe("muted");
  });

  it("a suppressed candidate arriving mid-utterance does not drop the strip out of SPEAKING (VOX-N03)", () => {
    // Reproduces the real emission path: `gate()` returns
    // [speaking(cands[0]), Coalesced(cands[1..])] for a multi-candidate
    // batch, and `TauriSink::announce` emits every verdict — spoken and
    // suppressed — in that order, in the same tick, before agent-voice has
    // even started. A suppressed verdict recomputing the strip from its OWN
    // `state` (rather than whether an utterance is still in flight) would
    // flip SPEAKING -> READY while the first utterance's audio is still
    // playing.
    useGui.getState().applyAnnounce(spoken("first", 1));
    expect(useGui.getState().voxState).toBe("speaking");
    useGui.getState().applyAnnounce(muted("second"));
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLine).toBe("first"); // the suppressed line never became live
    useGui.getState().announceDone(1);
    expect(useGui.getState().voxState).toBe("ready");
  });

  it("announceDone(id) for the current utterance returns to READY without clearing the last line", () => {
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired.", 7));
    useGui.getState().announceDone(7);
    expect(useGui.getState().voxState).toBe("ready");
    expect(useGui.getState().voxLine).toBe("Coder. Lease expired.");
  });

  it("a stale announce_done id is ignored, leaving a newer utterance SPEAKING (VOX-N03, Phase D reconciliation)", () => {
    // `announce` is emitted from the watcher thread and `announce_done` from a
    // blocking-pool thread with no cross-thread ordering guarantee, so a slow
    // utterance's done can arrive after a newer utterance's announce. Honoring
    // a stale id would drop the strip out of SPEAKING while newer audio is
    // still playing — a data-honesty violation.
    useGui.getState().applyAnnounce(spoken("first", 1));
    useGui.getState().applyAnnounce(spoken("second", 2));
    useGui.getState().announceDone(1); // stale — belongs to the superseded utterance
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxLine).toBe("second");
    useGui.getState().announceDone(2); // current — allowed to clear
    expect(useGui.getState().voxState).toBe("ready");
    expect(useGui.getState().voxLine).toBe("second");
  });

  it("the log is newest-first and ring-capped", () => {
    for (let i = 0; i < VOX_LOG_CAP + 10; i++) {
      useGui.getState().applyAnnounce(spoken(`line ${i}`));
    }
    const log = useGui.getState().voxLog;
    expect(log).toHaveLength(VOX_LOG_CAP);
    expect(log[0].utterance).toBe(`line ${VOX_LOG_CAP + 9}`);
  });

  it("muted and offline outrank speaking in the rendered state", () => {
    // Put the store into SPEAKING first so this actually exercises the
    // muted/offline-outranks-*speaking* branches, not just outranking ready.
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired."));
    expect(useGui.getState().voxState).toBe("speaking");
    useGui.getState().setVoxMuted(true);
    expect(useGui.getState().voxState).toBe("muted");
    useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    expect(useGui.getState().voxState).toBe("offline");
    expect(useGui.getState().voxReason).toBe("agent-voice is disabled");
  });

  it("un-muting or restoring availability mid-utterance returns to SPEAKING, not READY", () => {
    // The Rust side does not abort a running `agent-voice say` when the mute
    // flag flips or availability is re-checked, so the in-flight utterance
    // genuinely outlives these calls. `setVoxMuted`/`setVoxAvailability` must
    // consult the real in-flight signal, not hardcode "nothing is speaking".
    useGui.getState().applyAnnounce(spoken("Coder. Lease expired.", 9));
    expect(useGui.getState().voxState).toBe("speaking");

    useGui.getState().setVoxMuted(true);
    expect(useGui.getState().voxState).toBe("muted");
    useGui.getState().setVoxMuted(false);
    expect(useGui.getState().voxState).toBe("speaking"); // audio is still playing

    useGui.getState().setVoxAvailability(false, "agent-voice is disabled");
    expect(useGui.getState().voxState).toBe("offline");
    useGui.getState().setVoxAvailability(true, null);
    expect(useGui.getState().voxState).toBe("speaking"); // still the same in-flight utterance

    useGui.getState().announceDone(9);
    expect(useGui.getState().voxState).toBe("ready");
  });

  it("announceDone with an error marks the matching log row as failed (never actually spoken) and corrects the running spoken count (VOX-N03)", () => {
    // A row is logged with state:"speaking" the instant the verdict is
    // announced — before agent-voice has even run. If the process then fails
    // (or agent-voice is centrally disabled), nothing was actually heard;
    // the Voice Log must not keep asserting speech that didn't happen.
    useGui.getState().applyAnnounce(spoken("Coder. Agent down.", 9));
    expect(useGui.getState().voxSpokenCount).toBe(1);
    useGui.getState().announceDone(9, "agent-voice say exited 1: voice_disabled=true");
    expect(useGui.getState().voxState).toBe("offline");
    expect(useGui.getState().voxReason).toBe("agent-voice say exited 1: voice_disabled=true");
    expect(useGui.getState().voxLog[0].failed).toBe(true);
    expect(useGui.getState().voxLog[0].failedReason).toBe(
      "agent-voice say exited 1: voice_disabled=true",
    );
    // Never actually spoken — must not count toward "N spoken".
    expect(useGui.getState().voxSpokenCount).toBe(0);
  });

  it("a stale announce_done's error does not flip availability or mislabel the wrong row, while a newer utterance keeps SPEAKING (VOX-N03)", () => {
    // Reproduces the review finding exactly: id 1's `agent-voice say` fails
    // and its done arrives late, after id 2 has already started speaking.
    // The stale done's `error` must not blame the currently-playing
    // utterance for a failure that belongs to a superseded one.
    useGui.getState().applyAnnounce(spoken("first", 1));
    useGui.getState().applyAnnounce(spoken("second", 2));
    useGui.getState().announceDone(1, "agent-voice say exited 1"); // stale
    expect(useGui.getState().voxState).toBe("speaking");
    expect(useGui.getState().voxAvailable).toBe(true);
    expect(useGui.getState().voxReason).toBeNull();
    expect(useGui.getState().voxLog.find((r) => r.id === 1)?.failed).toBeFalsy();
    useGui.getState().announceDone(2); // current, no error
    expect(useGui.getState().voxState).toBe("ready");
    expect(useGui.getState().voxAvailable).toBe(true);
  });
});
