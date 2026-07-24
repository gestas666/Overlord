import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import QuestionsTray from "./QuestionsTray";
import { ACTIONS } from "../lib/actions";
import { useGui } from "../store";
import type { Arena } from "../types";
import arenaFixture from "../fixtures/arena.json";

vi.mock("../api", () => ({ personaImage: vi.fn(async () => null) }));

const base = arenaFixture as unknown as Arena;
const q = {
  id: 4127, from_agent: "orchestrator", text: "rotate or slide?", ago: "3m",
  item_id: "auth-refresh", default_answer: "rotate-on-use",
};

describe("QuestionsTray", () => {
  beforeEach(() => useGui.getState().reset());

  it("renders nothing when there are no questions", () => {
    useGui.setState({ arena: { ...base, questions: [] } });
    const { container } = render(<QuestionsTray onReply={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("Accept recommended fires REPLY with the default value keyed on message id", () => {
    const onReply = vi.fn();
    useGui.setState({ arena: { ...base, questions: [q] } });
    render(<QuestionsTray onReply={onReply} />);
    expect(screen.getByText("rotate or slide?")).toBeInTheDocument();
    fireEvent.click(screen.getByText(/Accept recommended/i));
    expect(onReply).toHaveBeenCalledWith(ACTIONS.REPLY, 4127, "rotate-on-use");
  });

  it("Transmit reply sends the typed text keyed on message id", () => {
    const onReply = vi.fn();
    useGui.setState({ arena: { ...base, questions: [{ ...q, default_answer: null }] } });
    render(<QuestionsTray onReply={onReply} />);
    // No default → no Accept button.
    expect(screen.queryByText(/Accept recommended/i)).toBeNull();
    fireEvent.click(screen.getByText(/Respond/i));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "back-fill" } });
    fireEvent.click(screen.getByText(/Send/i));
    expect(onReply).toHaveBeenCalledWith(ACTIONS.REPLY, 4127, "back-fill");
  });
});
