import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import App from "./App";

describe("App shell", () => {
  it("renders the DROVER brand", () => {
    render(<App />);
    expect(screen.getByText(/drover/i)).toBeInTheDocument();
  });
});
