// The single client-side state atom (spec GUI-F02/F07/F12). Pure zustand — no
// Tauri, no timers, no side effects. The IPC wiring (invoke/listen, the
// selected-hero persistence) lives in api.ts so components stay mock-free and
// this store stays trivially testable against the golden fixture.

import { create } from "zustand";
import type { Announce, Arena, ComposeDraft, DeckMode, FeedItem, InitialPayload, Order, VoxState } from "./types";
import { withoutOverseer } from "./lib/overseer";

/** Chronicle ring-buffer cap (spec GUI-F03). */
export const FEED_CAP = 500;

/** Voice Log ring-buffer cap (spec VOX-F08). */
export const VOX_LOG_CAP = 200;

/** A voxLog entry, extended with store-local bookkeeping for when a spoken
 *  utterance's `agent-voice say` process later failed. Not part of the Rust
 *  wire contract (`Announce` stays a faithful DTO mirror) — `failed`/
 *  `failedReason` are set by `announceDone` from the real `announce_done.error`
 *  string, just recorded a tick after the row was first logged. Without this,
 *  a row logged with `state: "speaking"` keeps asserting speech that never
 *  actually happened once agent-voice fails or is centrally disabled
 *  (VOX-N03). */
export interface LoggedAnnounce extends Announce {
  failed?: boolean;
  failedReason?: string;
}

/** Connection lifecycle: no workspace → live paint → stale (>3s silent). */
export type Conn = "gate" | "live" | "stale";
export type View = "arena" | "armory" | "hud" | "deck";

/** The number of compose bays, which is also the largest grid the Deck offers.
 *  `slots` is always this long so shrinking the grid hides bays rather than
 *  truncating (and losing) what is in them. */
export const COMPOSE_BAYS = 8;

/** A fresh, empty compose draft. A factory, not a shared const: the draft is
 *  replaced wholesale on every workspace swap and reset, and two callers must
 *  never end up holding the same `slots` array. */
export function emptyCompose(): ComposeDraft {
  return {
    slots: Array<null>(COMPOSE_BAYS).fill(null),
    squadName: "",
    objective: "",
    planMode: "create",
  };
}

export interface GuiState {
  workspace: string | null;
  conn: Conn;
  view: View;
  selected: string | null;
  arena: Arena | null;
  feed: FeedItem[];
  recents: string[];
  personas: Record<string, string>;
  deckMode: DeckMode;   // deck-local presentation only (spec DECK-F01)
  gridSize: number;     // bays shown by BOTH deck grids (spec DECK R6)
  composeDraft: ComposeDraft; // unsent composed squad — survives navigation (SP-01)
  ledger: Order[];      // session Order Ledger, newest-first (spec DECK-F09)
  pending: string | null; // long-verb in-flight command label (spec DECK-N04)

  voxState: VoxState;
  voxLine: string | null;
  voxLog: LoggedAnnounce[];      // newest-first (spec VOX-F08)
  voxMuted: boolean;
  voxAvailable: boolean;
  voxReason: string | null;
  /** Correlation id of the in-flight spoken announcement, or null (see
   *  `BaseState` doc). Internal — components never read it directly. */
  voxCurrentId: number | null;
  /** Running totals across the whole session, independent of the 200-entry
   *  `voxLog` ring (VOX-F08 asks for "running spoken/suppressed counts", not
   *  counts over whatever the ring still holds). A row later marked `failed`
   *  is backed out of `voxSpokenCount` — it was never actually heard. */
  voxSpokenCount: number;
  voxSuppressedCount: number;

  applyInitial: (p: InitialPayload) => void;
  applySnapshot: (a: Arena) => void;
  appendEvents: (batch: FeedItem[]) => void;
  setConn: (c: Conn) => void;
  setView: (v: View) => void;
  selectHero: (id: string) => void;
  setRecents: (r: string[]) => void;
  setPersona: (cls: string, url: string) => void;
  setDeckMode: (m: DeckMode) => void;
  setGridSize: (n: number) => void;
  patchCompose: (p: Partial<ComposeDraft> | ((d: ComposeDraft) => Partial<ComposeDraft>)) => void;
  pushOrder: (o: Order) => void;
  setPending: (p: string | null) => void;
  applyAnnounce: (a: Announce) => void;
  announceDone: (id: number, error?: string | null) => void;
  setVoxMuted: (muted: boolean) => void;
  setVoxAvailability: (available: boolean, reason: string | null) => void;
  reset: () => void;
}

interface BaseState {
  workspace: string | null;
  conn: Conn;
  view: View;
  selected: string | null;
  arena: Arena | null;
  feed: FeedItem[];
  recents: string[];
  personas: Record<string, string>;
  deckMode: DeckMode;
  gridSize: number;
  composeDraft: ComposeDraft;
  ledger: Order[];
  pending: string | null;
  voxState: VoxState;
  voxLine: string | null;
  voxLog: LoggedAnnounce[];
  voxMuted: boolean;
  voxAvailable: boolean;
  voxReason: string | null;
  /** Correlation id of the in-flight spoken announcement (Phase D
   *  reconciliation), or null when nothing is speaking. `announceDone` only
   *  acts when its id matches — a stale `announce_done` from an earlier,
   *  slower utterance must not clear SPEAKING for a newer one still playing
   *  (VOX-N03: that would misreport speech as silence). Internal to the
   *  store; components never read it directly. */
  voxCurrentId: number | null;
  voxSpokenCount: number;
  voxSuppressedCount: number;
}

const INITIAL: BaseState = {
  workspace: null,
  conn: "gate",
  view: "arena",
  selected: null,
  arena: null,
  feed: [],
  recents: [],
  personas: {},
  deckMode: "command",
  gridSize: COMPOSE_BAYS,
  composeDraft: emptyCompose(),
  ledger: [],
  pending: null,
  voxState: "ready",
  voxLine: null,
  voxLog: [],
  voxMuted: false,
  voxAvailable: true,
  voxReason: null,
  voxCurrentId: null,
  voxSpokenCount: 0,
  voxSuppressedCount: 0,
};

/** Re-anchor the selected hero against a roster: keep it if still present,
 * otherwise fall back to the first hero (no cross-bleed). */
function anchorSelection(selected: string | null, arena: Arena): string | null {
  if (selected && arena.roster.some((a) => a.id === selected)) return selected;
  return arena.roster[0]?.id ?? null;
}

/** Rank the strip state (spec VOX-F01). Offline outranks muted outranks
 *  speaking: the operator must see the *blocking* condition, not the one that
 *  would have applied if nothing were blocking. */
function voxRank(available: boolean, muted: boolean, speaking: boolean): VoxState {
  if (!available) return "offline";
  if (muted) return "muted";
  return speaking ? "speaking" : "ready";
}

/** Whether an utterance is currently in flight. This is the authoritative
 *  "still speaking" signal for `voxRank` — NOT a given `Announce`'s own
 *  `state`. `voxCurrentId` is set only by a spoken `applyAnnounce` and
 *  cleared only by its matching `announceDone`, so it stays true across any
 *  number of *suppressed* candidates that arrive mid-utterance (the common
 *  case: the watcher ticks ~1s while playback runs several seconds). Reading
 *  a suppressed candidate's own `state` here instead would flip the strip to
 *  READY while audio is still audibly playing — a VOX-N03 data-honesty
 *  violation. */
function isSpeaking(voxCurrentId: number | null): boolean {
  return voxCurrentId !== null;
}

export const useGui = create<GuiState>((set) => ({
  ...INITIAL,

  applyInitial: (p) =>
    set({
      workspace: p.workspace,
      arena: withoutOverseer(p.arena),
      feed: p.feed.slice(-FEED_CAP),
      selected: anchorSelection(p.selected, withoutOverseer(p.arena)),
      conn: "live",
      view: "arena",
      // A compose draft belongs to the workspace it was composed against — its
      // roles come from that workspace's loadouts and its squad name is checked
      // against that workspace's team files. Carrying it across a swap would
      // offer to DEPLOY it somewhere it was never meant to run, so opening a
      // workspace is where the draft's life ends (SP-01).
      composeDraft: emptyCompose(),
    }),

  // Sanitised on the way in (lib/overseer): the supervisor is a background
  // process and must never reach a view as a unit of the herd.
  applySnapshot: (a) =>
    set((s) => {
      const arena = withoutOverseer(a);
      return { arena, selected: anchorSelection(s.selected, arena) };
    }),

  appendEvents: (batch) =>
    set((s) => {
      // Dedupe by id (later entries win), preserving chronological order, then
      // cap to the most recent FEED_CAP.
      const byId = new Map<number, FeedItem>();
      for (const it of s.feed) byId.set(it.id, it);
      for (const it of batch) byId.set(it.id, it);
      return { feed: Array.from(byId.values()).slice(-FEED_CAP) };
    }),

  setConn: (c) => set({ conn: c }),
  setView: (v) => set({ view: v }),
  selectHero: (id) => set({ selected: id }),
  setRecents: (r) => set({ recents: r }),
  setPersona: (cls, url) =>
    set((s) => ({ personas: { ...s.personas, [cls]: url } })),
  setDeckMode: (m) => set({ deckMode: m }),
  setGridSize: (n) => set({ gridSize: n }),
  patchCompose: (p) =>
    set((s) => ({
      composeDraft: { ...s.composeDraft, ...(typeof p === "function" ? p(s.composeDraft) : p) },
    })),
  pushOrder: (o) => set((s) => ({ ledger: [o, ...s.ledger] })),
  setPending: (p) => set({ pending: p }),

  applyAnnounce: (a) =>
    set((s) => {
      const log = [a, ...s.voxLog].slice(0, VOX_LOG_CAP);
      const spoke = a.state === "speaking";
      // Only a spoken verdict ever gets a matching `announce_done` (a
      // suppressed one spawns no process) — track its id so a later
      // `announceDone` can tell a stale done apart from the current one, and
      // so a *different* candidate's suppression in the same gate() batch
      // (announced right after the spoken one, before agent-voice has even
      // started) doesn't read as "nothing is speaking".
      const currentId = spoke ? a.id : s.voxCurrentId;
      return {
        voxLog: log,
        // A suppressed line was never uttered, so it must not become the
        // "last thing said" — that would misreport silence as speech.
        voxLine: spoke ? a.utterance : s.voxLine,
        voxState: voxRank(s.voxAvailable, s.voxMuted, isSpeaking(currentId)),
        voxCurrentId: currentId,
        // Running totals, not derived from the ring (VOX-F08: the header
        // count must not silently shrink as `voxLog` evicts old entries past
        // VOX_LOG_CAP).
        voxSpokenCount: s.voxSpokenCount + (spoke ? 1 : 0),
        voxSuppressedCount: s.voxSuppressedCount + (spoke ? 0 : 1),
      };
    }),

  announceDone: (id, error) =>
    set((s) => {
      // `announce` (watcher thread) and `announce_done` (blocking-pool
      // thread) have no cross-thread ordering guarantee: a slow utterance's
      // done can arrive after a newer utterance's announce. Ignoring a
      // non-matching id is required, not optional — otherwise a stale done
      // would drop the strip out of SPEAKING while newer audio still plays,
      // AND (this is the same guard, not a second one) a stale done's
      // `error` would flip availability offline for an utterance that
      // already finished, blaming a currently-playing one for a failure that
      // was actually superseded (VOX-N03).
      if (id !== s.voxCurrentId) return {};
      const available = error ? false : s.voxAvailable;
      const reason = error ? error : s.voxReason;
      // The row was logged with `state: "speaking"` when `applyAnnounce` saw
      // the verdict, but if agent-voice then failed, nothing was actually
      // heard — correct the record rather than let the Voice Log assert
      // speech that did not happen. `voxSpokenCount` is backed out by the
      // same 1 `applyAnnounce` added for this id.
      const voxLog = error
        ? s.voxLog.map((r): LoggedAnnounce =>
            r.id === id ? { ...r, failed: true, failedReason: error } : r,
          )
        : s.voxLog;
      // Clear voxCurrentId: it means "id of the in-flight utterance", not
      // "id of the last spoken one" — a duplicated/replayed `announce_done`
      // for this same id must be ignored, not honored a second time.
      return {
        voxCurrentId: null,
        voxAvailable: available,
        voxReason: reason,
        voxState: voxRank(available, s.voxMuted, false),
        voxLog,
        voxSpokenCount: error ? s.voxSpokenCount - 1 : s.voxSpokenCount,
      };
    }),

  setVoxMuted: (muted) =>
    set((s) => ({
      voxMuted: muted,
      // The Rust side does not abort a running `agent-voice say` when the
      // mute flag flips (`set_announcer_muted` only persists prefs), so an
      // in-flight utterance genuinely outlives this call — un-muting must
      // not render READY while it's still audibly playing.
      voxState: voxRank(s.voxAvailable, muted, isSpeaking(s.voxCurrentId)),
    })),

  setVoxAvailability: (available, reason) =>
    set((s) => ({
      voxAvailable: available,
      voxReason: reason,
      voxState: voxRank(available, s.voxMuted, isSpeaking(s.voxCurrentId)),
    })),

  reset: () => set({ ...INITIAL, composeDraft: emptyCompose() }),
}));
