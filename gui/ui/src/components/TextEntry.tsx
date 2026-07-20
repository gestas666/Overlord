// Inline text-entry affordance for text-taking verbs (spec DECK-F04/F05):
// REDIRECT/PROMPT/PLAN/CREATE. Prefilled default supported (unused here; Tasks 11/12
// reuse it). Submits the trimmed value; empty is allowed only when the verb
// permits it (caller decides). Esc cancels. Text truncates via CSS (DECK-N05).
import { useState } from "react";

export default function TextEntry({ label, placeholder, defaultValue = "", onSubmit, onCancel }: {
  label: string; placeholder?: string; defaultValue?: string;
  onSubmit: (text: string) => void; onCancel: () => void;
}) {
  const [text, setText] = useState(defaultValue);
  const submit = () => onSubmit(text.trim());
  return (
    <div className="textentry" role="group" aria-label={label}>
      <input
        className="teinput" type="text" aria-label={label} placeholder={placeholder} autoFocus
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Enter") submit(); if (e.key === "Escape") onCancel(); }}
      />
      <button type="button" className="hcmd" onClick={submit}>SEND</button>
      <button type="button" className="hcmd" onClick={onCancel}>CANCEL</button>
    </div>
  );
}
