import type { FeedItem } from "../types";

/** True iff a feed batch introduces a fresh operator question (P4d cue). */
export function hasNewQuestion(batch: FeedItem[]): boolean {
  return batch.some((it) => it.kind === "question_asked");
}

/** A short two-tone hail chime via WebAudio. Best-effort: silently no-ops if
 * the browser blocks audio (no user gesture yet) — the visual tray is the
 * primary cue, this is ambience. */
export function playQuestionChime(): void {
  try {
    const Ctx = (window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext);
    const ctx = new Ctx();
    const now = ctx.currentTime;
    for (const [i, freq] of [880, 1174.66].entries()) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = freq;
      const t = now + i * 0.12;
      gain.gain.setValueAtTime(0.0001, t);
      gain.gain.exponentialRampToValueAtTime(0.12, t + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.18);
      osc.connect(gain).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.2);
    }
    setTimeout(() => void ctx.close(), 600);
  } catch {
    /* audio unavailable — visual tray is the primary cue */
  }
}
