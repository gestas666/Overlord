import React from "react";
import ReactDOM from "react-dom/client";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { InvokeArgs } from "@tauri-apps/api/core";
import arenaFixture from "./fixtures/arena.json";
import type { ActionOutcome, Arena, InitialPayload, OptionSources } from "./types";
import overlordImage from "../../../assets/personas/overlord-2.jpg?inline";
import workerImage from "../../../assets/personas/worker.png?inline";
import coderImage from "../../../assets/personas/coder.png?inline";
import reviewerImage from "../../../assets/personas/reviewer.png?inline";
import researcherImage from "../../../assets/personas/researcher.png?inline";
import droverImage from "../../../assets/personas/drover.png?inline";
import "./theme.css";

const arena = arenaFixture as unknown as Arena;
const qaArena: Arena = {
  ...arena,
  questions: [{
    id: 101,
    from_agent: "worker-1",
    text: "Should I proceed with the queued implementation plan?",
    ago: "1m",
    item_id: "t-q00001",
    default_answer: "Proceed",
  }],
};
const personaImages: Record<string, string> = {
  orchestrator: overlordImage,
  worker: workerImage,
  coder: coderImage,
  reviewer: reviewerImage,
  researcher: researcherImage,
  // The overseer: the Deck's overseer chrome and the gate's intro splash both
  // ask for it, and both are things only a real browser can check (the splash
  // is a mask + object-position problem, which jsdom does not compute).
  drover: droverImage,
};
const options: OptionSources = {
  roles: ["orchestrator", "worker", "coder", "reviewer", "researcher"],
  runtimes: ["claude", "codex", "gemini"],
  models: ["opus", "sonnet", "haiku"],
  mcp: ["exa", "context7", "socraticode"],
  subagents: ["code-reviewer", "web-researcher"],
  caps: {
    claude: { model: true, mcp: true, subagents: true },
    codex: { model: true, mcp: false, subagents: false },
    gemini: { model: true, mcp: false, subagents: false },
  },
};
const actionOutcome: ActionOutcome = { ok: true, code: 0, stdout: "", stderr: "" };
const initial: InitialPayload = {
  workspace: "/tmp/drover-browser-qa",
  arena: qaArena,
  feed: [],
  selected: "orchestrator",
};

function isRecord(value: InvokeArgs | undefined): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value) &&
    !(value instanceof ArrayBuffer) && !(value instanceof Uint8Array);
}

// `?gate` holds the app at the WorkspaceGate — the first screen, and the only
// one that shows the overseer's portrait whole. Without this the harness always
// auto-opens a workspace and the gate is unreachable in a real browser.
const gateOnly = new URLSearchParams(window.location.search).has("gate");

mockWindows("main");
mockIPC((command: string, args?: InvokeArgs) => {
  switch (command) {
    case "list_recents":
      return gateOnly
        ? { recents: [], last_valid: null }
        : { recents: [initial.workspace], last_valid: initial.workspace };
    case "open_workspace":
      return initial;
    case "persona_image":
      return isRecord(args) && typeof args.class === "string"
        ? personaImages[args.class] ?? null
        : null;
    case "announcer_status":
      return { available: true, reason: null, muted: false };
    case "loadout_options":
      return options;
    case "list_teams":
      return ["dev", "duo"];
    case "herd_action":
      return actionOutcome;
    case "save_team":
      return `${initial.workspace}/.drover/teams/qa.yaml`;
    case "save_loadout":
    case "set_selected_hero":
      return null;
    case "set_announcer_muted":
      return Boolean(isRecord(args) && "muted" in args && args.muted);
    case "plugin:dialog|open":
      return null;
    default:
      return null;
  }
}, { shouldMockEvents: true });

const tauriWindow = window as unknown as {
  __TAURI_INTERNALS__?: Record<string, unknown>;
  __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
};
tauriWindow.__TAURI_INTERNALS__ ??= {};
tauriWindow.__TAURI_INTERNALS__.transformCallback = () => 1;
tauriWindow.__TAURI_INTERNALS__.unregisterCallback = () => undefined;
tauriWindow.__TAURI_EVENT_PLUGIN_INTERNALS__ ??= {};
tauriWindow.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => undefined;

const { default: App } = await import("./App");

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
