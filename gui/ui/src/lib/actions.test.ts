import { describe, expect, it } from "vitest";
import { ACTIONS, VERB_WORDS, commandLabel } from "./actions";

describe("p4c dispatch write verbs", () => {
  it("registers gate + dispatch-mode verbs with their drover argv words", () => {
    expect(VERB_WORDS.gate_approve).toEqual(["gate", "approve"]);
    expect(VERB_WORDS.gate_hold).toEqual(["gate", "hold"]);
    expect(VERB_WORDS.dispatch_mode).toEqual(["dispatch", "mode"]);
    expect(commandLabel(ACTIONS.GATE_APPROVE, ["t-1"])).toBe("drover gate approve t-1");
    expect(commandLabel(ACTIONS.DISPATCH_MODE, ["gated"])).toBe("drover dispatch mode gated");
    expect(ACTIONS.GATE_APPROVE.irreversible).toBe(false);
    expect(ACTIONS.GATE_APPROVE.needsText).toBe(false);
  });
});

describe("reply action", () => {
  it("renders drover reply <id> <text> with quoting", () => {
    expect(ACTIONS.REPLY.key).toBe("reply");
    expect(VERB_WORDS.reply).toEqual(["reply"]);
    expect(commandLabel(ACTIONS.REPLY, ["4127", "back-fill sessions"]))
      .toBe('drover reply 4127 "back-fill sessions"');
  });
});

describe("p4f dep-edit verbs", () => {
  it("mirrors the Rust ALLOWED argv prefixes", () => {
    expect(VERB_WORDS.task_block).toEqual(["task", "block"]);
    expect(VERB_WORDS.task_unblock).toEqual(["task", "unblock"]);
  });
});
