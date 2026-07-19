// The one and only file that touches Tauri APIs (spec: components stay
// mock-free — they call these helpers and read the store). Wires the backend
// commands (Task 7) and the watcher events (Task 6) into the pure store
// (store.ts). Keeps the store side-effect-free: hero selection persists here,
// the 3s stale timer lives here.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useGui } from "./store";
import type { Arena, FeedItem, InitialPayload, RecentsDto } from "./types";

/** Silence-to-stale threshold (spec GUI-F08): no snapshot in 3s → stale HUD. */
const STALE_MS = 3000;

let staleTimer: ReturnType<typeof setTimeout> | null = null;

/** Mark the connection live and (re)arm the stale fallback. */
function markLive(): void {
  useGui.getState().setConn("live");
  if (staleTimer) clearTimeout(staleTimer);
  staleTimer = setTimeout(() => useGui.getState().setConn("stale"), STALE_MS);
}

/**
 * Subscribe to the watcher's `snapshot`/`events`/`watcher_error` stream and arm
 * the stale timer. Returns a cleanup that unlistens and disarms the timer.
 */
export async function initListeners(): Promise<() => void> {
  const unlisten: UnlistenFn[] = [];

  unlisten.push(
    await listen<Arena>("snapshot", (e) => {
      useGui.getState().applySnapshot(e.payload);
      markLive();
    }),
  );
  unlisten.push(
    await listen<FeedItem[]>("events", (e) => {
      useGui.getState().appendEvents(e.payload);
      markLive();
    }),
  );
  unlisten.push(
    await listen<string>("watcher_error", () => {
      useGui.getState().setConn("stale");
    }),
  );

  return () => {
    for (const u of unlisten) u();
    if (staleTimer) {
      clearTimeout(staleTimer);
      staleTimer = null;
    }
  };
}

/** Validate + swap the watcher and paint the initial arena (GUI-F01/F02). */
export async function openWorkspace(path: string): Promise<void> {
  const payload = await invoke<InitialPayload>("open_workspace", { path });
  useGui.getState().applyInitial(payload);
  markLive();
}

/** Pruned recents + last-valid workspace, mirrored into the store. */
export async function listRecents(): Promise<RecentsDto> {
  const dto = await invoke<RecentsDto>("list_recents");
  useGui.getState().setRecents(dto.recents);
  return dto;
}

/** Fetch (and cache) a class persona image as a data URL. */
export async function personaImage(cls: string): Promise<string | null> {
  const url = await invoke<string | null>("persona_image", { class: cls });
  if (url) useGui.getState().setPersona(cls, url);
  return url;
}

/** Persist the GUI-local hero selection (spec GUI-N03). Fire-and-forget. */
export function setSelectedHero(id: string): void {
  void invoke("set_selected_hero", { id });
}

/** Native folder picker for opening a workspace. */
export async function pickFolder(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}
