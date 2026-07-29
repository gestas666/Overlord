// The COMMAND DECK view root (spec P3c / DECK-F01). Full-page console like the
// HUD: it owns its own sub-bar mode toggle, hangar grid and right dock, so the
// shell hides ObjectiveHeader + RosterRail for it (App). Modes: COMMAND (issue
// live herd orders) / COMPOSE (build + DEPLOY a squad, Tasks 11/12). The default
// mode is derived from herd liveness on open (DECK-F01), then user-toggled via
// the sub-bar buttons or key "C" (handled in App). Ports gui/design/deck.html.
import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { useGui } from "../store";
import { herdAction, saveTeam, loadoutOptions, listTeams } from "../api";
import { LONG, commandLabel, consequence, type ActionDef } from "../lib/actions";
import SquadGrid from "../components/SquadGrid";
import Overseer from "../components/Overseer";
import ComposeSlot from "../components/ComposeSlot";
import ActionRail from "../components/ActionRail";
import OrderLedger from "../components/OrderLedger";
import MissionControlBar from "../components/MissionControlBar";
import GatesTray from "../components/GatesTray";
import QuestionsTray from "../components/QuestionsTray";
import TextEntry from "../components/TextEntry";
import ConfirmModal from "../components/ConfirmModal";
import LoadoutEditor from "../components/LoadoutEditor";
import type { AgentCard, SlotDraft, OptionSources, AgentSpecJs, LoadoutDto, Order } from "../types";

/** A live herd opens in COMMAND; an idle/empty herd opens in COMPOSE (DECK-F01). */
function livenessMode(arena: ReturnType<typeof useGui.getState>["arena"]): "command" | "compose" {
  return arena && arena.roster.length > 0 && arena.objective.live ? "command" : "compose";
}

/** First "squad" / "squad-N" not already taken (avoids an accidental overwrite). */
export function proposeName(existing: string[]): string {
  if (!existing.includes("squad")) return "squad";
  for (let i = 2; i < 1000; i++) if (!existing.includes(`squad-${i}`)) return `squad-${i}`;
  return `squad-${Date.now()}`;
}

/** Compose draft → AgentSpecJs list. Singleton roles stay bare ("orchestrator"),
 *  duplicates are numbered ("worker-1","worker-2") — matches teams.rs ids. */
export function specsFromSlots(slots: (SlotDraft | null)[]): AgentSpecJs[] {
  const filled = slots.filter((s): s is SlotDraft => s !== null);
  const total: Record<string, number> = {};
  for (const s of filled) total[s.role] = (total[s.role] ?? 0) + 1;
  const seen: Record<string, number> = {};
  return filled.map((s) => {
    let id = s.role;
    if (total[s.role] > 1) { seen[s.role] = (seen[s.role] ?? 0) + 1; id = `${s.role}-${seen[s.role]}`; }
    return { id, role: s.role, runtime: s.runtime };
  });
}

export default function Deck() {
  const deckMode = useGui((s) => s.deckMode);
  const setDeckMode = useGui((s) => s.setDeckMode);
  const pushOrder = useGui((s) => s.pushOrder);
  const setPending = useGui((s) => s.setPending);
  const arena = useGui((s) => s.arena);
  // Grid size is shared by both deck grids (R6) and lives in the store for the
  // same reason the compose draft does: this component is unmounted whenever
  // the operator looks at another view, and a bay count that silently resets
  // to 8 puts the grid back to a shape nobody chose (SP-01).
  const gridSize = useGui((s) => s.gridSize);
  const setGridSize = useGui((s) => s.setGridSize);
  // Irreversible orders (COMPLETE/FRESH/ABORT/RECALL) route to a confirm seam that
  // <ConfirmModal/> reads; text-taking herd orders (REDIRECT/PROMPT/PLAN/CREATE)
  // open <TextEntry/>. Fire-then-observe never mutates domain state (N04). RE-ARM
  // opens the loadout drawer (Task 14 mounts <LoadoutEditor/> off editorTarget).
  const [confirm, setConfirm] = useState<{ action: ActionDef; args: string[]; target?: AgentCard } | null>(null);
  const [text, setText] = useState<{ action: ActionDef; def: string } | null>(null);
  // The shared loadout drawer target: a command-card RE-ARM sets { cls, agentId }
  // (agent scope), the compose slot's EDIT LOADOUT sets { cls } (class scope). Both
  // open the SAME <LoadoutEditor/> off this state (Task 14).
  const [editorTarget, setEditorTarget] = useState<{ cls: string; agentId?: string } | null>(null);
  // The squad name THIS deck launched (Task 12 fires the setter on DEPLOY); until
  // then no deck-launched team is known, so FRESH RESTART names "the running herd"
  // (R7/N03). The Compose branch records the launched squad here via onDeployed.
  const [deployedTeam, setDeployedTeam] = useState<string | null>(null);
  // Transient failure banner (N07): a shell-out/writer non-ok surfaces here.
  const [toast, setToast] = useState<{ label: string; command: string } | null>(null);

  // Derive the default mode from liveness each time the deck is opened. The
  // panel is lazily mounted (App), so this runs on every open — matching the
  // spec's "opens in Compose / opens in Command" language.
  useEffect(() => {
    setDeckMode(livenessMode(useGui.getState().arena));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Fire a verb, then rely on the watcher (no optimistic domain mutation, N04).
  const fire = useCallback(async (action: ActionDef, args: string[]) => {
    const command = commandLabel(action, args);
    const long = LONG.has(action.key);
    if (long) setPending(command);
    let ok = false;
    try { ok = (await herdAction(action.key, args)).ok; }
    catch { ok = false; }
    finally { if (long) setPending(null); }
    pushOrder({ ts: Date.now(), label: action.label, command, ok });
    // (N07) a failed order surfaces a toast alongside its Order-Ledger entry.
    if (!ok) setToast({ label: action.label, command });
  }, [pushOrder, setPending]);

  // Per-card orders: reversible+no-text → fire; irreversible → confirm. Per-card
  // actions never need text — that path is mission-control-only (onText below).
  const onOrder = useCallback((action: ActionDef, args: string[], target?: AgentCard) => {
    if (action.irreversible) setConfirm({ action, args, target });
    else void fire(action, args);
  }, [fire]);

  // Text-taking herd orders (REDIRECT/PROMPT/PLAN/CREATE) open the inline entry.
  const onText = useCallback((action: ActionDef, def = "") => setText({ action, def }), []);

  // The supervisor is present in every herd by default and is not something the
  // operator composes, so it arrives as arena chrome rather than in the roster.
  // The split is done in `dto.rs:build_arena_dto`, not here: a client-side
  // filter has to be repeated by every consumer, and the first view that forgets
  // puts the supervisor back among the crew. See Overseer.tsx for why.
  const crew = useGui((s) => s.arena?.roster ?? []);
  const overseer = useGui((s) => s.arena?.overseer ?? null);

  return (
    <div className="deck-full-inner">
      <div className="sub">
        <div className="modetog" role="group" aria-label="Deck mode">
          <button
            type="button"
            aria-pressed={deckMode === "command"}
            onClick={() => setDeckMode("command")}
          >
            <span className="g" aria-hidden="true">▦</span>COMMAND
          </button>
          <button
            type="button"
            aria-pressed={deckMode === "compose"}
            onClick={() => setDeckMode("compose")}
          >
            <span className="g" aria-hidden="true">＋</span>COMPOSE
          </button>
        </div>
      </div>

      {deckMode === "command" ? (
        <div className="deckbody" data-testid="deck-command">
          {overseer && <Overseer card={overseer} watching={crew.length} />}
          <SquadGrid cards={crew} gridSize={gridSize} onGridSize={setGridSize}
            control={<MissionControlBar onText={onText} onOrder={(a, args) => onOrder(a, args)} />}
            renderRail={(c) => (
              <ActionRail card={c}
                onOrder={(a, args) => onOrder(a, args, c)}
                onReArm={(card) => setEditorTarget({ cls: card.class, agentId: card.id })} />
            )} />
          <aside className="dock">
            <QuestionsTray onReply={(a, id, text) => onOrder(a, [String(id), text])} />
            <GatesTray onGate={(a, id) => onOrder(a, [id])} />
            <OrderLedger />
          </aside>

          {text && (
            <TextEntry
              label={text.action.label}
              placeholder={`${text.action.label.toLowerCase()}…`}
              defaultValue={text.def}
              onSubmit={(v) => { setText(null); void fire(text.action, [v]); }}
              onCancel={() => setText(null)}
            />
          )}
          {confirm && arena && (
            <ConfirmModal
              action={confirm.action}
              consequence={consequence(confirm.action, arena, confirm.target, deployedTeam)}
              command={commandLabel(confirm.action, confirm.args)}
              onAuthorize={() => { const c = confirm; setConfirm(null); void fire(c.action, c.args); }}
              onClose={() => setConfirm(null)}
            />
          )}
        </div>
      ) : (
        <div className="deckbody" data-testid="deck-compose">
          <ComposeBranch
            gridSize={gridSize}
            onGridSize={setGridSize}
            onEditLoadout={(cls) => setEditorTarget({ cls })}
            onDeployed={setDeployedTeam}
            onFail={setToast}
          />
        </div>
      )}

      {/* Failure toast (N06/N07): rendered at the Deck level so a write failure is
          visible in BOTH modes — a DEPLOY that fails during COMPOSE (before the
          watcher-driven flip to Command) must surface here, not only in Command. */}
      {toast && (
        <div className="toastwrap">
          <div className="toast" role="alert" onClick={() => setToast(null)}>
            <span className="ti" aria-hidden="true">✕</span>{toast.label} failed
            <span className="cc">{toast.command}</span>
          </div>
        </div>
      )}

      {/* The shared loadout drawer (deck.html .scrim-dim + .drawer), rendered off
          the Deck-owned editorTarget for BOTH modes. Agent scope when the target
          carries an agentId (a command-card RE-ARM), else class scope (a compose
          slot's EDIT LOADOUT). Opening it is reversible navigation — no confirm (F03). */}
      {editorTarget && (
        <>
          <div className="scrim-dim on" onClick={() => setEditorTarget(null)} aria-hidden="true" />
          <aside className="drawer on" aria-label="Loadout editor drawer">
            <LoadoutEditor
              class={editorTarget.cls}
              scope={editorTarget.agentId ? "agent" : "class"}
              agentId={editorTarget.agentId}
              onClose={() => setEditorTarget(null)} />
          </aside>
        </>
      )}
    </div>
  );
}

// gridSize + onGridSize are the SAME state the command grid uses (R6), passed
// down so the compose .gridsel shares it. onEditLoadout opens the Deck's loadout
// drawer in CLASS scope (Deck wires it to setEditorTarget({ cls })). onDeployed
// records the launched squad name in Deck's deployedTeam (R7).
//
// The draft itself is NOT local to this branch (SP-01): this function is mounted
// only while deckMode === "compose", so `useState` here meant that clicking
// COMMAND — or pressing "C", or opening the HUD for a second — destroyed the
// whole composed squad with nothing on screen to say it was gone. It reads and
// writes `composeDraft` in the store instead.
function ComposeBranch({ gridSize, onGridSize, onEditLoadout, onDeployed, onFail }: {
  gridSize: number;
  onGridSize: (n: number) => void;
  onEditLoadout: (cls: string) => void;
  onDeployed: (team: string) => void;
  onFail: (t: { label: string; command: string }) => void;
}) {
  const arena = useGui((s) => s.arena);
  const draft = useGui((s) => s.composeDraft);
  const patchCompose = useGui((s) => s.patchCompose);
  const { slots, squadName, objective, planMode } = draft;
  // `opts`/`teams` stay local: they are re-fetched from the backend on every
  // mount, so losing them costs a round trip, not the operator's work.
  const [opts, setOpts] = useState<OptionSources | null>(null);
  const [teams, setTeams] = useState<string[]>([]);
  const pushOrder = useGui((s) => s.pushOrder);
  const setPending = useGui((s) => s.setPending);
  const setDeckMode = useGui((s) => s.setDeckMode);
  const rosterLen = useGui((s) => s.arena?.roster.length ?? 0);
  const deployingRef = useRef(false);

  // Caps come from the ONE OptionSources.caps map (no separate cli_caps call, N09).
  const NO_CAPS = { model: false, mcp: false, subagents: false };

  useEffect(() => {
    let live = true;
    void (async () => {
      const [o, t] = await Promise.all([loadoutOptions(), listTeams()]);
      if (!live) return;
      setOpts(o); setTeams(t);
      // Only ever PROPOSE a name — a remount must not overwrite one the
      // operator typed, and after SP-01 remounts are routine.
      patchCompose((d) => ({ squadName: d.squadName || proposeName(t) }));
    })();
    return () => { live = false; };
  }, []);

  // Watcher-driven Command-mode flip: when agents appear during a deploy, flip —
  // decoupled from the `up` child's exit (DECK-N04/T-16).
  useEffect(() => {
    if (deployingRef.current && rosterLen > 0) {
      setDeckMode("command");
      deployingRef.current = false;
    }
  }, [rosterLen, setDeckMode]);

  const visible = slots.slice(0, gridSize);
  const filled = visible.filter((s): s is SlotDraft => s !== null);
  const units = filled.length;
  const openBays = gridSize - units;
  const overrides = filled.filter((s) => s.runtime !== null && s.runtime !== "claude").length;
  const nameExists = teams.includes(squadName.trim());
  const loadoutFor = (role: string): LoadoutDto | undefined =>
    arena?.loadouts.find((l) => l.class === role);

  const pick = (i: number, role: string) =>
    patchCompose((d) => ({ slots: d.slots.map((x, k) => (k === i ? { role, runtime: null } : x)) }));
  const clear = (i: number) =>
    patchCompose((d) => ({ slots: d.slots.map((x, k) => (k === i ? null : x)) }));
  const setRt = (i: number, rt: string | null) =>
    patchCompose((d) => ({ slots: d.slots.map((x, k) => (k === i && x ? { ...x, runtime: rt } : x)) }));

  const order = (label: string, command: string, ok: boolean): Order =>
    ({ ts: Date.now(), label, command, ok });

  // Run one herd verb, ALWAYS ledgering the outcome — even when the IPC itself
  // REJECTS (e.g. resolve_drover_bin throws "Couldn't find the drover CLI"), so a
  // failure never slips through without an Order-Ledger row (N06/N07). Throws a
  // labeled error on any non-ok/reject so the outer catch can surface one toast.
  async function step(verb: string, args: string[], label: string, command: string): Promise<void> {
    let ok = false;
    let detail = "";
    try {
      const r = await herdAction(verb, args);
      ok = r.ok;
      detail = r.stderr || `exit ${r.code}`;
    } catch (e) {
      detail = e instanceof Error ? e.message : String(e);
    }
    pushOrder(order(label, command, ok));
    if (!ok) throw new Error(`${command} — ${detail}`);
  }

  async function deploy(): Promise<void> {
    const specs = specsFromSlots(slots.slice(0, gridSize));
    if (specs.length === 0) return;
    const name = squadName.trim();
    const goal = objective.trim();
    // (1) overwrite guard — window.confirm is the executable fallback; Task 9's
    //     <ConfirmModal> may later replace it for visual parity (behavior identical).
    if (teams.includes(name) &&
        !window.confirm(`Team "${name}" already exists — overwrite its file?`)) return;

    deployingRef.current = true;
    setPending(`Deploying ${name} …`);
    try {
      // (2) write the team file (in-proc crate writer, no DB handle)
      try {
        await saveTeam(name, specs);
        pushOrder(order(`SAVE TEAM ${name}`, `teams::save_team ${name}`, true));
      } catch (e) {
        const detail = e instanceof Error ? e.message : String(e);
        pushOrder(order(`SAVE TEAM ${name}`, detail, false));
        throw new Error(`teams::save_team ${name} — ${detail}`);
      }
      // (3) record the goal BEFORE anything is spawned (E2E-01-9).
      //     `up` briefs the orchestrator at join time (herd.rs stage 7), composing
      //     the brief from whatever `store.goal()` says AT THAT MOMENT. Launching
      //     first therefore hands a herd whose operator has already typed the
      //     mission the BRIEF_NO_GOAL_LINE — "ask the human to SET one" — and the
      //     goal lands milliseconds later. The first live run caught all three
      //     rows in the same second, and the herd went and asked what to build at
      //     all. `drover plan|create` with no orchestrator online writes the goal
      //     and says so ("no orchestrator online yet; `drover up` will brief it",
      //     main.rs:cmd_goal_mode) — the CLI was already written for this order;
      //     only the Deck ran it backwards.
      //
      //     Failing this step now aborts before four agents are spawned, which is
      //     the right way round: a goal that cannot be recorded should not cost a
      //     herd, whereas the old order left a live herd running with no mission.
      //
      //     An EMPTY objective skips the step. BRIEF_NO_GOAL_LINE is not the
      //     defect — briefing it over a goal that exists is; with nothing typed it
      //     is simply true. Recording `create ""` would leave `store.goal()` as
      //     `Some("")` and render "GOAL (create mode): " with nothing after it.
      if (goal) {
        const verb = planMode === "plan" ? "plan" : "create";
        await step(verb, [goal], `${verb.toUpperCase()} GOAL`, `drover ${verb} "${goal}"`);
      }
      // (4) launch the herd (long verb — may block for tens of seconds)
      await step("up", ["--team", name], `UP ${name}`, `drover up --team ${name}`);
      onDeployed(name); // record the launched squad name — Deck names it in the FRESH RESTART consequence (R7/N03)
    } catch (e) {
      deployingRef.current = false;
      // (N06/N07) surface the failure as a toast — the per-step Order-Ledger row is
      // already recorded above. This is the flagship write path: no silent no-op.
      onFail({ label: `DEPLOY ${name}`, command: e instanceof Error ? e.message : String(e) });
    } finally {
      setPending(null); // pending clears when the chain settles; the flip is watcher-driven
    }
  }

  const SIZES = [2, 4, 6, 8] as const;

  return (
    <div className="body">
      <div className="hangar">
        {/* The compose .control reuses the Deck-owned gridSize/onGridSize (R6) —
            the SAME 2/4/6/8 .gridsel the command grid uses. */}
        <div className="control">
          <div className="ctitle"><span className="em" aria-hidden="true">＋</span><b>SQUAD BUILDER</b></div>
          <div className="gridsel">
            <span className="gl">BAYS</span>
            <div className="opts" role="group" aria-label="Grid size">
              {SIZES.map((s) => (
                <button key={s} type="button" aria-pressed={gridSize === s} onClick={() => onGridSize(s)}>{s}</button>
              ))}
            </div>
          </div>
        </div>
        <div className="deck"><div className="baygrid"
          style={{ gridTemplateColumns: `repeat(${({ 2: 2, 4: 2, 6: 3, 8: 4 } as Record<number, number>)[gridSize] ?? 4},1fr)` }}>
          {visible.map((s, i) => (
            <ComposeSlot key={i} bay={i + 1} slot={s}
              roles={opts?.roles ?? []} runtimes={opts?.runtimes ?? []}
              loadout={s ? loadoutFor(s.role) : undefined}
              caps={opts?.caps[s?.runtime ?? "claude"] ?? NO_CAPS}
              onPick={(r) => pick(i, r)} onClear={() => clear(i)}
              onRuntime={(rt) => setRt(i, rt)}
              onEditLoadout={(role) => onEditLoadout(role)} />
          ))}
        </div></div>
      </div>

      <aside className="dock">
        <div className="manifest" style={{ display: "flex" } as CSSProperties}>
          <div className="dockhead"><span className="h">LAUNCH MANIFEST</span>
            <span className="line" /><span className="idx">{units} QUEUED</span></div>
          <div className="mfield">
            <label className="fl" htmlFor="mfName">Squad name</label>
            <input id="mfName" aria-label="Squad name" className="rtsel" value={squadName}
              onChange={(e) => patchCompose({ squadName: e.target.value })}
              style={{ width: "100%" } as CSSProperties} />
            {nameExists && (
              <div data-testid="mf-overwrite" className="applybanner" role="alert">
                <span className="b">⚠ OVERWRITE</span> — a team named
                “{squadName.trim()}” exists; DEPLOY will replace its file.
              </div>
            )}
          </div>
          <div className="mfield">
            <label className="fl" htmlFor="mfObj">Objective</label>
            <textarea id="mfObj" aria-label="Objective" value={objective}
              onChange={(e) => patchCompose({ objective: e.target.value })} />
          </div>
          <div className="mfield">
            <label className="fl">Launch mode</label>
            <div className="planmode" role="group" aria-label="Launch mode">
              <button type="button" className="plan" aria-pressed={planMode === "plan"}
                onClick={() => patchCompose({ planMode: "plan" })}>PLAN</button>
              <button type="button" className="create" aria-pressed={planMode === "create"}
                onClick={() => patchCompose({ planMode: "create" })}>CREATE</button>
            </div>
          </div>
          <div className="mfield">
            <label className="fl">Squad</label>
            <div className="squadsum">
              <div className="row"><span className="k">Units queued</span>
                <span className="v" data-testid="mf-units">{units}</span></div>
              <div className="row"><span className="k">Open bays</span>
                <span className="v" data-testid="mf-open">{openBays}</span></div>
              <div className="row"><span className="k">Runtime overrides</span>
                <span className="v" data-testid="mf-over">{overrides}</span></div>
              <div className="row"><span className="k">Target team</span>
                <span className="v" data-testid="mf-team" title={squadName.trim()}>{squadName.trim() || "—"}</span></div>
            </div>
          </div>
          <button className="deploybtn" type="button" disabled={units === 0}
            aria-label={`DEPLOY ${units} units as ${squadName.trim() || "squad"}`}
            onClick={() => void deploy()}>
            DEPLOY SQUAD
            {/* The chain, in EXECUTION order — this is the only place an operator can
                read what DEPLOY is about to run, and it is what §4 of the E2E accepts
                against. It said `up` before the mode for as long as the code ran them
                that way; keeping the two in step is what makes it evidence. The goal
                step disappears when there is no objective, because then it is skipped. */}
            <span className="cc" data-testid="mf-chain">
              teams::save_team{objective.trim() ? ` · drover ${planMode}` : ""} · drover up --team {squadName.trim() || "…"}
            </span>
          </button>
        </div>
      </aside>
    </div>
  );
}
