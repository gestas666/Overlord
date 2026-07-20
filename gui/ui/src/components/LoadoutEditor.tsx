// The shared LOADOUT EDITOR ("RE-ARM" surface, DECK-F08) — the six real loadout
// fields (runtime · model · doctrine · perks · gear · subagents) with live
// cli_caps gating (N09), an ATOMIC in-proc save (loadout::save, apply-on-next-
// spawn) and a guarded RE-ARM NOW (drover respawn). Mounted inline in the Armory
// (scope="class") and inside a Deck-card drawer (scope="agent"). PORTS deck.html
// §"LOADOUT DRAWER (ARMORY BAY · RE-FIT)": .dh/.applybanner/.dsec/.cycler/
// .tiergauge/.doctedit/.chipwrap/.chip/.chipadd/.gatemsg/.df/.rearmnow classes.

import { useEffect, useState } from "react";
import { useGui } from "../store";
import { loadoutOptions, saveLoadout, herdAction } from "../api";
import type { OptionSources, LoadoutSpecJs } from "../types";
import { ACTIONS } from "../lib/actions";
import ConfirmModal from "./ConfirmModal";

// Cosmetic model→tier labels for the gauge (matches snapshot::model_tier /
// deck.html MODEL_TIER); the preset list itself comes from the backend.
const TIER: Record<string, { label: string; pips: number }> = {
  opus: { label: "APEX", pips: 3 },
  sonnet: { label: "ELITE", pips: 2 },
  haiku: { label: "SCOUT", pips: 1 },
};

export interface LoadoutEditorProps {
  class: string;               // loadout::save is ALWAYS per-class (D5)
  scope: "class" | "agent";    // who RE-ARM NOW targets
  agentId?: string;            // required when scope==="agent"
  onClose?: () => void;        // present ⇒ render the esc✕ close (Deck drawer)
}

export default function LoadoutEditor({ class: cls, scope, agentId, onClose }: LoadoutEditorProps) {
  const arena = useGui((s) => s.arena);
  const pushOrder = useGui((s) => s.pushOrder);
  const seed = arena?.loadouts.find((l) => l.class === cls);

  const [opts, setOpts] = useState<OptionSources | null>(null);
  const [runtime, setRuntime] = useState(seed?.runtime ?? "claude");
  const [model, setModel] = useState<string | null>(seed?.model ?? null);
  const [doctrine, setDoctrine] = useState(seed?.doctrine ?? "");
  const [perks, setPerks] = useState<string[]>(seed?.perks ?? []);
  const [gear, setGear] = useState<string[]>(seed?.gear ?? []);
  const [subagents, setSubagents] = useState<string[]>(seed?.subagents ?? []);
  const [newPerk, setNewPerk] = useState("");
  const [saved, setSaved] = useState(false);
  const [confirming, setConfirming] = useState(false);

  useEffect(() => { void loadoutOptions().then(setOpts); }, []);

  // Escape closes the drawer (the "esc ✕" affordance). Only wired when onClose is
  // present (the Deck drawer — the inline Armory editor has none) and skipped while
  // the RE-ARM confirm is open so ConfirmModal's own Escape stands that down first
  // (no double-bind).
  useEffect(() => {
    if (!onClose || confirming) return;
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, confirming]);

  const dirty = () => setSaved(false);

  const runtimes = opts?.runtimes.length ? opts.runtimes : [runtime];
  const cap = opts?.caps[runtime];                 // undefined until options load
  const modelOff = !!cap && !cap.model;            // droid: cli_caps model_flag None
  const gearOff = !!cap && !cap.mcp;               // non-claude: no --mcp-config
  const subOff = !!cap && !cap.subagents;          // non-claude: no --agents
  const cycle = (dir: number) => {
    const i = Math.max(0, runtimes.indexOf(runtime));
    setRuntime(runtimes[(i + dir + runtimes.length) % runtimes.length]);
    dirty();
  };

  const scopeTitle = `editing the ${cls} class — affects all ${cls}s`;
  const respawnCmd = scope === "agent" ? `drover respawn ${agentId}` : `drover respawn --class ${cls}`;
  const respawnConseq = scope === "agent"
    ? `Respawns ${agentId} with the ${cls} loadout — its pane is killed and a fresh one arms with the current build. In-flight work on this pane is lost.`
    : `Respawns every live ${cls} with the ${cls} loadout — each pane is killed and re-armed. In-flight work on those panes is lost.`;

  const onSave = async () => {
    const spec: LoadoutSpecJs = {
      class: cls, runtime, model, doctrine: doctrine.trim() || null, perks, gear, subagents,
    };
    try {
      await saveLoadout(spec);                     // ONE atomic in-proc loadout::save
      setSaved(true);
      pushOrder({ ts: Date.now(), label: `STAGE · ${cls}`, command: `loadout save ${cls}`, ok: true });
    } catch {
      pushOrder({ ts: Date.now(), label: `STAGE · ${cls}`, command: `loadout save ${cls}`, ok: false });
    }
  };
  const doRespawn = async () => {
    setConfirming(false);
    const args = scope === "agent" ? [agentId as string] : ["--class", cls];
    const label = `RE-ARM NOW · ${scope === "agent" ? agentId : cls}`;
    try {
      const r = await herdAction("respawn", args);
      pushOrder({ ts: Date.now(), label, command: respawnCmd, ok: r.ok });
    } catch {
      pushOrder({ ts: Date.now(), label, command: respawnCmd, ok: false });
    }
    onClose?.();
  };

  return (
    <section className="loadout-editor" aria-label={`Loadout editor — ${cls} class`}>
      <div className="dh">
        <div className="who">
          <div className="eyebrow">ARMORY BAY · RE-FIT</div>
          <div className="n">{(scope === "agent" ? agentId ?? cls : cls).toUpperCase()}</div>
          <div className="cls scope-note" title={scopeTitle}>{scopeTitle}</div>
        </div>
        {onClose && (
          <button className="close" type="button" onClick={onClose} aria-label="Close loadout editor">esc ✕</button>
        )}
      </div>

      <div className="db">
        {saved && (
          <div className="applybanner" role="status">
            <span className="b">⚡ SAVED — applies on next spawn</span> — the running pane keeps its current build until re-armed.
          </div>
        )}

        {/* Runtime — deck.html .cycler */}
        <div className="dsec">
          <div className="dlab"><span className="t">Runtime</span><span className="line" /></div>
          <div className="cycler">
            <button className="arw" type="button" aria-label="Previous runtime" onClick={() => cycle(-1)}>‹</button>
            <div className="cur">
              <div className="rt" title={runtime}>{runtime}</div>
              <div className="cap">{cap ? (cap.mcp ? "MCP gear + subagents supported" : "no MCP / no subagents (cli_caps)") : "…"}</div>
            </div>
            <button className="arw" type="button" aria-label="Next runtime" onClick={() => cycle(1)}>›</button>
          </div>
        </div>

        {/* Model tier — deck.html .tiergauge; gated when cli_caps model_flag is None */}
        <div className={"dsec" + (modelOff ? " gated" : "")}>
          <div className="dlab"><span className="t">Model tier</span><span className="line" />{modelOff && <span className="gated">CLI default</span>}</div>
          <div className="tiergauge" role="group" aria-label="Model tier">
            {(opts?.models ?? ["opus", "sonnet", "haiku"]).map((m) => {
              const t = TIER[m] ?? { label: m.toUpperCase(), pips: 1 };
              return (
                <button key={m} type="button" className="tierbtn" data-t={t.label}
                  aria-pressed={model === m} disabled={modelOff}
                  onClick={() => { setModel(m); dirty(); }}>
                  <div className="tn">{t.label}</div>
                  <div className="tm" title={m}>{m}</div>
                  <div className="tpips">{Array.from({ length: t.pips }).map((_, i) => <i key={i} />)}</div>
                </button>
              );
            })}
          </div>
          {modelOff && (
            <div className="gatemsg"><span>⚠</span><span>{runtime} exposes no --model flag (cli_caps) — model stays the CLI default.</span></div>
          )}
        </div>

        {/* Doctrine — deck.html .doctedit */}
        <div className="dsec">
          <div className="dlab"><span className="t">Doctrine</span><span className="line" /></div>
          <textarea className="doctedit" aria-label="Doctrine" value={doctrine}
            onChange={(e) => { setDoctrine(e.target.value); dirty(); }} />
        </div>

        {/* Perks — free-text chips (all truncate: DECK-N05) */}
        <div className="dsec">
          <div className="dlab"><span className="t">Perks</span><span className="line" /></div>
          <div className="chipwrap">
            {perks.map((p, i) => (
              <span className="chip" key={i} title={p}>
                <span className="di">◈</span><span className="chiptext">{p}</span>
                <button className="x" type="button" aria-label={`remove perk ${p}`}
                  onClick={() => { setPerks(perks.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <form onSubmit={(e) => { e.preventDefault(); const v = newPerk.trim(); if (v) { setPerks([...perks, v]); setNewPerk(""); dirty(); } }}>
              <input className="perkadd" aria-label="Add perk" placeholder="+ perk"
                value={newPerk} onChange={(e) => setNewPerk(e.target.value)} />
            </form>
          </div>
        </div>

        {/* Gear · MCP — deck.html #secGear; claude-only via cli_caps.mcp */}
        <div className={"dsec" + (gearOff ? " gated" : "")} id="secGear">
          <div className="dlab"><span className="t">Gear · MCP servers</span><span className="line" />{gearOff && <span className="gated">claude only</span>}</div>
          <div className="chipwrap">
            {gear.map((g, i) => (
              <span className="chip gear" key={i} title={g}>
                <span className="di">▪</span><span className="chiptext">{g}</span>
                <button className="x" type="button" aria-label={`remove gear ${g}`}
                  onClick={() => { setGear(gear.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <ChipAdd label="+ GEAR" disabled={gearOff}
              options={(opts?.mcp ?? []).filter((m) => !gear.includes(m))}
              onPick={(v) => { setGear([...gear, v]); dirty(); }} />
          </div>
          {gearOff && <div className="gatemsg"><span>⚠</span><span>{runtime} has no MCP support — gear applies on claude only.</span></div>}
        </div>

        {/* Subagents · summons — deck.html #secSum; claude-only via cli_caps.subagents */}
        <div className={"dsec" + (subOff ? " gated" : "")} id="secSum">
          <div className="dlab"><span className="t">Subagents · summons</span><span className="line" />{subOff && <span className="gated">claude only</span>}</div>
          <div className="chipwrap">
            {subagents.map((s, i) => (
              <span className="chip summon" key={i} title={s}>
                <span className="di">✦</span><span className="chiptext">{s}</span>
                <button className="x" type="button" aria-label={`remove subagent ${s}`}
                  onClick={() => { setSubagents(subagents.filter((_, j) => j !== i)); dirty(); }}>✕</button>
              </span>
            ))}
            <ChipAdd label="+ SUMMON" disabled={subOff}
              options={(opts?.subagents ?? []).filter((s) => !subagents.includes(s))}
              onPick={(v) => { setSubagents([...subagents, v]); dirty(); }} />
          </div>
          {subOff && <div className="gatemsg"><span>⚠</span><span>{runtime} cannot spawn subagents — summons apply on claude only.</span></div>}
        </div>
      </div>

      {/* Footer — deck.html .df */}
      <div className="df">
        <button className="rearmnow" type="button" onClick={() => setConfirming(true)}>
          RE-ARM NOW<span className="cc">{respawnCmd}</span>
        </button>
        <button className="ghost" type="button" onClick={onSave}>SAVE</button>
      </div>

      {confirming && (
        <ConfirmModal action={ACTIONS.RE_ARM_NOW} consequence={respawnConseq}
          command={respawnCmd} onAuthorize={doRespawn} onClose={() => setConfirming(false)} />
      )}
    </section>
  );
}

// A gear/summon adder: a native <select> styled as deck.html's .chipadd. Greyed
// (claude-only) or when the pool is exhausted; picking appends and self-resets.
function ChipAdd({ label, options, disabled, onPick }: {
  label: string; options: string[]; disabled: boolean; onPick: (v: string) => void;
}) {
  const empty = options.length === 0;
  return (
    <select className="chipadd" aria-label={label.replace("+", "add").trim()} value=""
      disabled={disabled || empty}
      onChange={(e) => { if (e.target.value) onPick(e.target.value); }}>
      <option value="">{disabled ? `${label} (claude only)` : empty ? "none left" : label}</option>
      {options.map((o) => <option key={o} value={o}>{o}</option>)}
    </select>
  );
}
