import { useEffect, useState } from "react";
import { ACTIONS, type ActionDef } from "../lib/actions";
import { useGui } from "../store";
import { personaImage } from "../api";
import { roleColor, roleEmblem } from "../lib/roles";

/** The pending-clarification tray (P4d): each open operator question as an
 * immersive "hail" from the asking agent, with the recommended default, the
 * backlog item, and a reply keyed on MESSAGE ID (never the agent — the P4c
 * misnavigation fix). Sits beside GatesTray on the write-capable Deck; empty →
 * renders nothing. Own inline reply input because the deck's onText seam carries
 * a single value with no id. */
export default function QuestionsTray({
  onReply,
}: {
  onReply: (action: ActionDef, id: number, text: string) => void;
}) {
  const questions = useGui((s) => s.arena?.questions ?? []);
  const roster = useGui((s) => s.arena?.roster ?? []);
  const personas = useGui((s) => s.personas);
  const [replying, setReplying] = useState<number | null>(null);
  const [draft, setDraft] = useState("");

  // Warm any uncached asker personas (SquadGrid pattern; render never blocks).
  useEffect(() => {
    for (const q of questions) {
      const cls = roster.find((r) => r.id === q.from_agent)?.class;
      if (cls && !useGui.getState().personas[cls]) void personaImage(cls);
    }
  }, [questions, roster]);

  if (questions.length === 0) return null;

  return (
    <div className="psec questions">
      <h4>
        Clarification <span className="r">{questions.length} awaiting you</span>
      </h4>
      <div className="qrows">
        {questions.map((q) => {
          const asker = roster.find((r) => r.id === q.from_agent);
          const cls = asker?.class ?? "orchestrator";
          const portrait = personas[cls];
          return (
            <div className="qrow" key={q.id}>
              <div className="qhead">
                <span className="pf" style={{ borderColor: roleColor(cls) }}>
                  {portrait ? (
                    <img src={portrait} alt={q.from_agent} />
                  ) : (
                    <span className="emb" style={{ color: roleColor(cls) }}>{roleEmblem(cls)}</span>
                  )}
                </span>
                <span className="who">{q.from_agent}</span>
                <span className="wait">◷ {q.ago}</span>
              </div>
              <div className="qtext">{q.text}</div>
              {q.default_answer && (
                <div className="qdefault">
                  <span className="lbl">Recommended</span>
                  <span className="pill">{q.default_answer}</span>
                </div>
              )}
              <div className="qmeta">
                {q.item_id && <span className="item">◈ {q.item_id}</span>}
                <span className="mid">#{q.id}</span>
              </div>
              {replying === q.id ? (
                <div className="qreply">
                  <input
                    autoFocus
                    value={draft}
                    placeholder="your answer…"
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && draft.trim()) {
                        onReply(ACTIONS.REPLY, q.id, draft.trim());
                        setReplying(null); setDraft("");
                      }
                      if (e.key === "Escape") { setReplying(null); setDraft(""); }
                    }}
                  />
                  <button
                    type="button"
                    className="qbtn send"
                    onClick={() => {
                      if (draft.trim()) { onReply(ACTIONS.REPLY, q.id, draft.trim()); setReplying(null); setDraft(""); }
                    }}
                  >
                    ▸ Send
                  </button>
                </div>
              ) : (
                <div className="qbtns">
                  <button type="button" className="qbtn respond" onClick={() => { setReplying(q.id); setDraft(""); }}>
                    Respond
                  </button>
                  {q.default_answer && (
                    <button
                      type="button"
                      className="qbtn accept"
                      onClick={() => onReply(ACTIONS.REPLY, q.id, q.default_answer as string)}
                    >
                      Accept recommended
                    </button>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
