import "@testing-library/jest-dom/vitest";

// Register React Testing Library's auto-cleanup. Without vitest `globals:true`,
// RTL cannot self-register its `afterEach(cleanup)`, so rendered DOM would leak
// across tests in a file (breaking per-test isolation). Wire it explicitly.
import { afterEach } from "vitest";
import { cleanup } from "@testing-library/react";

afterEach(() => cleanup());
