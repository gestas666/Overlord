import { describe, expect, it } from "vitest";
import { hasNewQuestion } from "./chime";
import type { FeedItem } from "../types";

const item = (id: number, kind: string): FeedItem =>
  ({ id, ts: 0, ago: "", kind, verb: "", color_class: "", agent: null, detail: null, task_id: null });

describe("hasNewQuestion", () => {
  it("is true when the batch contains a question_asked row", () => {
    expect(hasNewQuestion([item(1, "send"), item(2, "question_asked")])).toBe(true);
  });
  it("is false otherwise", () => {
    expect(hasNewQuestion([item(1, "send"), item(2, "nudge")])).toBe(false);
  });
});
