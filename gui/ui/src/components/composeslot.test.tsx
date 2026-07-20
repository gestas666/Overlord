import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import ComposeSlot from "./ComposeSlot";
import { roleColor, roleEmblem, isBuiltinRole } from "../lib/roles";
import type { LoadoutDto } from "../types";

const claudeCaps = { model: true, mcp: true, subagents: true };
const codexCaps = { model: false, mcp: false, subagents: false };
const coder: LoadoutDto = {
  class: "coder", emblem: "λ", runtime: "claude", model: "opus", model_tier: "APEX",
  tier_pips: 3, tier_sub: "opus", doctrine: "TDD", perks: ["p"],
  gear: ["context7", "socraticode"], subagents: [], missions: 4, level: 8, xp_pct: 70,
};
const roles = ["orchestrator", "worker", "coder", "reviewer", "researcher", "security"]; // security = custom
const rts = ["claude", "codex", "gemini"];
const noop = () => {};

describe("lib/roles custom-role fallback", () => {
  it("builtins get designed emblem/color; customs are stable, distinct, never blank", () => {
    expect(isBuiltinRole("coder")).toBe(true);
    expect(isBuiltinRole("security")).toBe(false);
    expect(roleEmblem("coder")).toBe("λ");
    expect(roleEmblem("security")).toBe("◆");                 // generic emblem
    expect(roleColor("security")).toMatch(/^hsl\(/);          // hash-derived, non-blank
    expect(roleColor("security")).toBe(roleColor("security")); // deterministic
    expect(roleColor("security")).not.toBe(roleColor("payments"));
  });
});

describe("ComposeSlot", () => {
  it("empty slot shows ADD UNIT + a role picker listing every role incl. custom", () => {
    const onPick = vi.fn();
    render(<ComposeSlot bay={3} slot={null} roles={roles} runtimes={rts} caps={claudeCaps}
      onPick={onPick} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText("ADD UNIT")).toBeInTheDocument();
    expect(screen.getByText("BAY 03")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /add unit/i }));
    const menu = screen.getByRole("menu", { name: /select role/i });
    for (const r of roles) expect(within(menu).getByText(r)).toBeInTheDocument();
    expect(within(menu).getByText("◆")).toBeInTheDocument();  // custom role's emblem in the picker
    fireEvent.click(within(menu).getByText("coder"));
    expect(onPick).toHaveBeenCalledWith("coder");
  });

  it("custom-role filled slot never renders blank (emblem + 'custom role' + tier)", () => {
    render(<ComposeSlot bay={1} slot={{ role: "security", runtime: null }} roles={roles}
      runtimes={rts} caps={claudeCaps} onPick={noop} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText("security")).toBeInTheDocument();
    expect(screen.getByText("◆")).toBeInTheDocument();
    expect(screen.getByText(/custom role/i)).toBeInTheDocument();
  });

  it("filled builtin slot: runtime override select + claude-caps loadout summary", () => {
    const onRuntime = vi.fn();
    render(<ComposeSlot bay={2} slot={{ role: "coder", runtime: null }} roles={roles}
      runtimes={rts} loadout={coder} caps={claudeCaps}
      onPick={noop} onClear={noop} onRuntime={onRuntime} onEditLoadout={noop} />);
    expect(screen.getByText("coder")).toBeInTheDocument();
    expect(screen.getByText("APEX")).toBeInTheDocument();
    expect(screen.getByText(/2 gear/)).toBeInTheDocument();     // claude → gear counted
    expect(screen.getByText(/0 summons/)).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/runtime override for bay 02/i), { target: { value: "codex" } });
    expect(onRuntime).toHaveBeenCalledWith("codex");            // non-claude → explicit override
  });

  it("non-claude override greys gear + summons with an honest cli_caps reason (DECK-N09)", () => {
    render(<ComposeSlot bay={4} slot={{ role: "coder", runtime: "codex" }} roles={roles}
      runtimes={rts} loadout={coder} caps={codexCaps}
      onPick={noop} onClear={noop} onRuntime={noop} onEditLoadout={noop} />);
    expect(screen.getByText(/gear off \(codex\)/)).toBeInTheDocument();
    expect(screen.getByText(/no summons/)).toBeInTheDocument();
    // model_flag None (caps.model=false) → the slot must not advertise opus/APEX.
    expect(screen.getByText(/model off \(codex\)/)).toBeInTheDocument();
    expect(screen.queryByText("opus")).toBeNull();
  });

  it("clear + edit-loadout wire to their callbacks", () => {
    const onClear = vi.fn(), onEdit = vi.fn();
    render(<ComposeSlot bay={1} slot={{ role: "reviewer", runtime: null }} roles={roles}
      runtimes={["claude"]} loadout={{ ...coder, class: "reviewer" }} caps={claudeCaps}
      onPick={noop} onClear={onClear} onRuntime={noop} onEditLoadout={onEdit} />);
    fireEvent.click(screen.getByRole("button", { name: /clear bay 01/i }));
    expect(onClear).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: /edit loadout/i }));
    expect(onEdit).toHaveBeenCalledWith("reviewer");
  });
});
