// Shared loadout display helpers so the arena (LoadoutPreview) and armory
// (EquippedBuild) render the same honest values. A null runtime is an absent
// engine — it renders as "—", never a fabricated default like "claude".

/** The launch engine to display, or "—" when none is equipped (no invented default). */
export function displayRuntime(loadout: { runtime: string | null }): string {
  return loadout.runtime ?? "—";
}
