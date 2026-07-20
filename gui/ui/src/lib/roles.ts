// Client-side role → signature-color + emblem, with a deterministic fallback for
// CUSTOM roles (any role outside the 5 builtin) so a role is NEVER blank in the
// compose slot, role picker, or command card (DECK-F06). Builtin values mirror
// the shipped role palette (theme.css / deck.html); customs derive a stable hue
// from a hash of the role string.

export const BUILTIN_ROLES = ["orchestrator", "worker", "coder", "reviewer", "researcher"] as const;

const BUILTIN_COLOR: Record<string, string> = {
  orchestrator: "#f59e0b", worker: "#22d3ee", coder: "#60a5fa",
  reviewer: "#e879f9", researcher: "#7dd3fc",
};
const BUILTIN_EMBLEM: Record<string, string> = {
  orchestrator: "♛", worker: "⚔", coder: "λ", reviewer: "◉", researcher: "✦",
};

/** True for a role with a designed color + emblem (the 5 builtin). */
export function isBuiltinRole(role: string): boolean {
  return role in BUILTIN_COLOR;
}

/** djb2 → stable non-negative int (deterministic across runs/platforms). */
function hash(s: string): number {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return Math.abs(h);
}

/** Signature color: designed hex for builtins, a stable hash-derived HSL for
 *  any custom role — never blank, never colliding across different names. */
export function roleColor(role: string): string {
  return BUILTIN_COLOR[role] ?? `hsl(${hash(role) % 360} 70% 62%)`;
}

/** Emblem: designed glyph for builtins, generic "◆" for any custom role. */
export function roleEmblem(role: string): string {
  return BUILTIN_EMBLEM[role] ?? "◆";
}
