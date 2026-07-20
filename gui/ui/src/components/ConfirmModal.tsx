// The irreversible-order confirm modal (spec DECK-F05/N03). Ports gui/design/
// deck.html's .modal consequence-list. Names the exact, data-honest consequence
// (built by consequence()) and shows the real drover command. STAND DOWN /
// AUTHORIZE. role=alertdialog, AUTHORIZE auto-focused, Esc stands down.
import { useEffect, useRef } from "react";
import type { ActionDef } from "../lib/actions";

export default function ConfirmModal({ action, consequence, command, onAuthorize, onClose }: {
  action: ActionDef; consequence: string; command: string;
  onAuthorize: () => void; onClose: () => void;
}) {
  const authRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { authRef.current?.focus(); }, []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") onClose(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <>
      <div className="modalscrim on" onClick={onClose} />
      <div className="modal on" role="alertdialog" aria-modal="true" aria-labelledby="mTitle">
        <div className="mtop">
          <div className="meyebrow"><span className="warnglyph" aria-hidden="true">⬢</span>IRREVERSIBLE ORDER</div>
          <div className="mtitle" id="mTitle">{action.label}</div>
        </div>
        <div className="mbody">
          <div className="conseq">
            <div className="ch"><span aria-hidden="true">⚠</span>CONSEQUENCE</div>
            <ul>{consequence.split("\n").map((l, i) => <li key={i}>{l}</li>)}</ul>
          </div>
          <div className="cmdline"><span className="p">$</span><span className="cx">{command}</span></div>
        </div>
        <div className="mfoot">
          <button type="button" className="standdown" onClick={onClose}>STAND DOWN</button>
          <button type="button" className="authorize" ref={authRef} onClick={onAuthorize}>AUTHORIZE</button>
        </div>
      </div>
    </>
  );
}
