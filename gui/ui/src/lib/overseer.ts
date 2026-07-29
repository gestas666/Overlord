// The supervisor's class, and the rule about where it may appear.
//
// `drover` is a BACKGROUND PROCESS. It runs no model, spends no tokens, claims
// no task — `drover agents` tags every crew member with a runtime and the
// supervisor with nothing. Everything it does is mechanical policy: publish the
// goal, nudge on staleness, prod on momentum, relay a reply, reclaim a lease.
//
// So it is not an agent, and the UI must not dress it as one. It had a roster
// card, a hero splash, a level, a loadout badge and a permanent "idle —
// awaiting task" — true forever, because there is no task it could ever be
// waiting for. Owner's call (Albert, 2026-07-29): show nothing of it.
//
// The two places its ART still belongs are branding, not a roster: the
// workspace gate's intro splash and the application icon. Neither presents it
// as a unit of the herd.
//
// The DTO already keeps it out of `roster` (`dto.rs` partitions on this same
// class into `overseer`). This module is the client-side half: one constant,
// and one sanitiser applied at the store seam so no view can put it back.

import type { Arena } from "../types";

/** The class the supervisor registers under. Mirrors `dto.rs:OVERSEER_CLASS`. */
export const OVERSEER_CLASS = "drover";

/** Strip every trace of the supervisor from an arena payload.
 *
 *  Applied in the store rather than in each view on purpose: a per-view filter
 *  has to be repeated by every consumer, and the first view that forgets puts
 *  the supervisor back among the crew. That is exactly how it survived the
 *  first split — `dto.rs` stopped emitting it into `roster`, and it kept
 *  appearing anyway. */
export function withoutOverseer(arena: Arena): Arena {
  const roster = arena.roster.filter((a) => a.class !== OVERSEER_CLASS);
  if (roster.length === arena.roster.length && arena.overseer === null) return arena;
  return { ...arena, roster, overseer: null };
}
