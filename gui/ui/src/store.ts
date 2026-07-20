// The single client-side state atom (spec GUI-F02/F07/F12). Pure zustand — no
// Tauri, no timers, no side effects. The IPC wiring (invoke/listen, the
// selected-hero persistence) lives in api.ts so components stay mock-free and
// this store stays trivially testable against the golden fixture.

import { create } from "zustand";
import type { Arena, DeckMode, FeedItem, InitialPayload, Order } from "./types";

/** Chronicle ring-buffer cap (spec GUI-F03). */
export const FEED_CAP = 500;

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
};

/** Re-anchor the selected hero against a roster: keep it if still present,
 * otherwise fall back to the first hero (no cross-bleed). */
function anchorSelection(selected: string | null, arena: Arena): string | null {
  if (selected && arena.roster.some((a) => a.id === selected)) return selected;
  return arena.roster[0]?.id ?? null;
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

  reset: () => set({ ...INITIAL }),
}));
