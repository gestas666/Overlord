// The single client-side state atom (spec GUI-F02/F07/F12). Pure zustand — no
// Tauri, no timers, no side effects. The IPC wiring (invoke/listen, the
// selected-hero persistence) lives in api.ts so components stay mock-free and
// this store stays trivially testable against the golden fixture.

import { create } from "zustand";
import type { Announce, Arena, DeckMode, FeedItem, InitialPayload, Order, VoxState } from "./types";

/** Chronicle ring-buffer cap (spec GUI-F03). */
export const FEED_CAP = 500;

/** Voice Log ring-buffer cap (spec VOX-F08). */
export const VOX_LOG_CAP = 200;

/** Connection lifecycle: no workspace → live paint → stale (>3s silent). */
export type Conn = "gate" | "live" | "stale";
export type View = "arena" | "armory" | "hud" | "deck";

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
  ledger: Order[];      // session Order Ledger, newest-first (spec DECK-F09)
  pending: string | null; // long-verb in-flight command label (spec DECK-N04)

  voxState: VoxState;
  voxLine: string | null;
  voxLog: Announce[];      // newest-first (spec VOX-F08)
  voxMuted: boolean;
  voxAvailable: boolean;
  voxReason: string | null;
  /** Correlation id of the in-flight spoken announcement, or null (see
   *  `BaseState` doc). Internal — components never read it directly. */
  voxCurrentId: number | null;

  applyInitial: (p: InitialPayload) => void;
  applySnapshot: (a: Arena) => void;
  appendEvents: (batch: FeedItem[]) => void;
  setConn: (c: Conn) => void;
  setView: (v: View) => void;
  selectHero: (id: string) => void;
  setRecents: (r: string[]) => void;
  setPersona: (cls: string, url: string) => void;
  setDeckMode: (m: DeckMode) => void;
  pushOrder: (o: Order) => void;
  setPending: (p: string | null) => void;
  applyAnnounce: (a: Announce) => void;
  announceDone: (id: number) => void;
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
  ledger: Order[];
  pending: string | null;
  voxState: VoxState;
  voxLine: string | null;
  voxLog: Announce[];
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
  ledger: [],
  pending: null,
  voxState: "ready",
  voxLine: null,
  voxLog: [],
  voxMuted: false,
  voxAvailable: true,
  voxReason: null,
  voxCurrentId: null,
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

export const useGui = create<GuiState>((set) => ({
  ...INITIAL,

  applyInitial: (p) =>
    set({
      workspace: p.workspace,
      arena: p.arena,
      feed: p.feed.slice(-FEED_CAP),
      selected: anchorSelection(p.selected, p.arena),
      conn: "live",
      view: "arena",
    }),

  applySnapshot: (a) =>
    set((s) => ({ arena: a, selected: anchorSelection(s.selected, a) })),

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
  pushOrder: (o) => set((s) => ({ ledger: [o, ...s.ledger] })),
  setPending: (p) => set({ pending: p }),

  applyAnnounce: (a) =>
    set((s) => {
      const log = [a, ...s.voxLog].slice(0, VOX_LOG_CAP);
      const spoke = a.state === "speaking";
      return {
        voxLog: log,
        // A suppressed line was never uttered, so it must not become the
        // "last thing said" — that would misreport silence as speech.
        voxLine: spoke ? a.utterance : s.voxLine,
        voxState: voxRank(s.voxAvailable, s.voxMuted, spoke),
        // Only a spoken verdict ever gets a matching `announce_done` (a
        // suppressed one spawns no process) — track its id so a later
        // `announceDone` can tell a stale done apart from the current one.
        voxCurrentId: spoke ? a.id : s.voxCurrentId,
      };
    }),

  announceDone: (id) =>
    set((s) => {
      // `announce` (watcher thread) and `announce_done` (blocking-pool
      // thread) have no cross-thread ordering guarantee: a slow utterance's
      // done can arrive after a newer utterance's announce. Ignoring a
      // non-matching id is required, not optional — otherwise a stale done
      // would drop the strip out of SPEAKING while newer audio still plays.
      if (id !== s.voxCurrentId) return {};
      return { voxState: voxRank(s.voxAvailable, s.voxMuted, false) };
    }),

  setVoxMuted: (muted) =>
    set((s) => ({ voxMuted: muted, voxState: voxRank(s.voxAvailable, muted, false) })),

  setVoxAvailability: (available, reason) =>
    set((s) => ({
      voxAvailable: available,
      voxReason: reason,
      voxState: voxRank(available, s.voxMuted, false),
    })),

  reset: () => set({ ...INITIAL }),
}));
