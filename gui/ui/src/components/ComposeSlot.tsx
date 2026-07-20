import { useState, type CSSProperties } from "react";
import type { LoadoutDto, SlotDraft } from "../types";
import { roleColor, roleEmblem, isBuiltinRole } from "../lib/roles";

export interface ComposeSlotProps {
  bay: number;                    // 1-based bay number for the "BAY 0N" tag
  slot: SlotDraft | null;         // null = open ghost slot
  roles: string[];                // loadoutOptions().roles (builtin + custom)
  runtimes: string[];             // loadoutOptions().runtimes (installed_runtimes)
  loadout?: LoadoutDto;           // inherited class loadout (undefined for custom / no file)
  caps: { model: boolean; mcp: boolean; subagents: boolean }; // options.caps entry for the slot's effective runtime (all-false when absent)
  onPick: (role: string) => void;
  onClear: () => void;
  onRuntime: (runtime: string | null) => void; // null = inherit team default (claude)
  onEditLoadout: (role: string) => void;
}

const bayTag = (n: number) => `BAY ${String(n).padStart(2, "0")}`;

export default function ComposeSlot(props: ComposeSlotProps) {
  const { bay, slot, roles, runtimes, loadout, caps } = props;
  const [picking, setPicking] = useState(false);

  // ---- empty ghost + role-picker popover (deck.html composeGhost 907–919) ----
  if (!slot) {
    return (
      <div className={"slot ghost" + (picking ? " picking" : "")} data-slot={bay - 1}>
        <span className="sbay">{bayTag(bay)}</span>
        <button type="button" className="gc" aria-expanded={picking}
          aria-label={`Add unit to ${bayTag(bay)}`} onClick={() => setPicking((p) => !p)}>
          <div className="plus">+</div>
          <div className="gt">ADD UNIT</div>
        </button>
        <div className="rolemenu" role="menu" aria-label="Select role">
          <div className="rmh">SELECT ROLE</div>
          {roles.map((r) => (
            <button key={r} type="button" role="menuitem" data-role={r}
              style={{ "--rc": roleColor(r) } as CSSProperties}
              onClick={() => { props.onPick(r); setPicking(false); }}>
              <span className="re">{roleEmblem(r)}</span>
              <span className="rn" title={r}>{r}</span>
              <span className="rd">{isBuiltinRole(r) ? "builtin" : "custom"}</span>
            </button>
          ))}
        </div>
      </div>
    );
  }

  // ---- filled slot (deck.html composeFilled 926–948) ----
  const rt = slot.runtime;                         // null = inherit (claude default)
  const effectiveRt = rt ?? "claude";
  const override = rt !== null && rt !== "claude";
  const gearN = loadout?.gear.length ?? 0;
  const sumN = loadout?.subagents.length ?? 0;
  const gearTxt = caps.mcp ? `${gearN} gear` : `gear off (${effectiveRt})`;
  const sumTxt = caps.subagents ? `${sumN} summon${sumN === 1 ? "" : "s"}` : "no summons";
  // A model-less override (e.g. droid: cli_caps model_flag None) spawns the CLI's
  // OWN default model — so the slot must not advertise the class's opus/APEX tier.
  const modelOff = override && !caps.model;
  const tier = modelOff ? "—" : (loadout?.model_tier ?? "—");
  const modelTxt = modelOff ? `model off (${effectiveRt})` : (loadout?.model ?? "—");
  const rtOptions = runtimes.includes("claude") ? runtimes : ["claude", ...runtimes];

  return (
    <div className="slot filled" data-slot={bay - 1}
      style={{ "--nc": roleColor(slot.role) } as CSSProperties}>
      <span className="lockring2" />
      <div className="sbay">{bayTag(bay)} · <span style={{ color: "var(--ok)" }}>LOCKED</span></div>
      <button className="srm" type="button" title="clear bay"
        aria-label={`clear ${bayTag(bay)}`} onClick={props.onClear}>✕</button>
      <div className="srole">
        <span className="em" style={{ background: roleColor(slot.role) } as CSSProperties}>
          {roleEmblem(slot.role)}
        </span>
        <div>
          <div className="rn" title={slot.role}>{slot.role}</div>
          <div className="rc">{isBuiltinRole(slot.role) ? "builtin role" : "custom role"} · {tier}</div>
        </div>
      </div>
      <div className="sfield">
        <label className="fl" htmlFor={`rt-bay${bay}`}>Runtime override</label>
        <select className="rtsel" id={`rt-bay${bay}`} value={rt ?? "claude"}
          aria-label={`Runtime override for ${bayTag(bay)}`}
          onChange={(e) => props.onRuntime(e.target.value === "claude" ? null : e.target.value)}>
          {rtOptions.map((r) => (
            <option key={r} value={r}>{r === "claude" ? "claude (default)" : r}</option>
          ))}
        </select>
      </div>
      <div className="lsum">
        <span className={`tier tier-${tier}`}>{tier}</span>
        <span className={"lc" + (modelOff ? " warn" : "")} title={loadout?.model ?? "—"}>◆ {modelTxt}</span>
        <span className={"lc" + (override && !caps.mcp ? " warn" : "")}>⚙ {gearTxt}</span>
        <span className={"lc" + (override && !caps.subagents ? " warn" : "")}>✦ {sumTxt}</span>
      </div>
      <button className="editld" type="button" data-edit={slot.role}
        onClick={() => props.onEditLoadout(slot.role)}>EDIT LOADOUT ▸ RE-ARM</button>
    </div>
  );
}
