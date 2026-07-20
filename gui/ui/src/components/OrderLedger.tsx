// The session Order Ledger (spec DECK-F09): each issued order with its real
// command + fired/failed outcome, newest-first (store.ledger, no domain state).
// Ports gui/design/deck.html's .ledgersec/.ledger/.lentry.
import { useGui } from "../store";

export default function OrderLedger() {
  const ledger = useGui((s) => s.ledger);
  return (
    <div className="ledgersec">
      <h4>ORDER LEDGER <span className="r">{ledger.length} issued</span></h4>
      <div className="ledger" data-testid="order-ledger">
        {ledger.length === 0 ? (
          <div className="empty">No orders issued this session.</div>
        ) : (
          ledger.map((o, i) => (
            <div key={o.ts + "-" + i} className="lentry" style={{ ["--lc" as string]: o.ok ? "var(--ok)" : "var(--danger)" }}>
              <span className="lt">{o.label} · {o.ok ? "fired" : "failed"}</span>
              <span className="lc" title={o.command}>$ {o.command}</span>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
