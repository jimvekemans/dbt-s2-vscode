import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { closeLabel, tabLabel, tabSpoken, tabTooltip, type QueriesView } from "../../queries";

/** The time, once a second while a tab runs: only the row of tabs is drawn again by it. `fixed` stands in for the clock. */
function useNow(active: boolean, fixed: number | undefined): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!active || fixed !== undefined) return undefined;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active, fixed]);
  return fixed ?? now;
}

/**
 * The queries of the panel, one tab each: the word says how it stands, the mark beside it only helps the eye find it. The
 * row is not drawn for a single query, so the panel looks as it did. A running tab counts its seconds by the clock, or by
 * `now` when one is given.
 */
export function QueryTabs({ queries, now, onSelect, onClose }: { queries: QueriesView; now?: number; onSelect(id: string): void; onClose(id: string): void }) {
  const { tabs, selected } = queries;
  const clock = useNow(tabs.some((tab) => tab.state === "running"), now);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const open = tabs.findIndex((tab) => tab.id === selected);
  // The row scrolls: the open tab stays in sight, its close button with it.
  useEffect(() => {
    buttons.current[open]?.parentElement?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [open, tabs.length]);
  if (tabs.length < 2) return null;
  const move = (event: KeyboardEvent, from: number) => {
    const last = tabs.length - 1;
    if (event.key === "Delete") {
      event.preventDefault();
      onClose(tabs[from].id);
      return;
    }
    const to = { ArrowRight: Math.min(from + 1, last), ArrowLeft: Math.max(from - 1, 0), Home: 0, End: last }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    buttons.current[to]?.focus();
  };
  return (
    <div className="query-tabs" role="tablist" aria-label="Queries" aria-orientation="horizontal">
      {tabs.map((tab, index) => {
        const isOpen = index === open;
        return (
          <div key={tab.id} className={`qtab state-${tab.state}${isOpen ? " open" : ""}${tab.unseen ? " unseen" : ""}`} role="presentation">
            <button
              ref={(element) => {
                buttons.current[index] = element;
              }}
              id={`query-${tab.id}`}
              role="tab"
              className="qtab-main"
              aria-selected={isOpen}
              aria-controls="query-panel"
              aria-label={tabSpoken(index, tabs.length, tab)}
              tabIndex={isOpen ? 0 : -1}
              title={tabTooltip(tab)}
              onClick={() => onSelect(tab.id)}
              onKeyDown={(event) => move(event, index)}
            >
              {tab.state === "running" ? <span className="spin" aria-hidden="true" /> : tab.unseen ? <span className="dot" aria-hidden="true" /> : null}
              <span className="qtab-label">{tabLabel(tab, clock)}</span>
            </button>
            <button type="button" className="qtab-close" tabIndex={isOpen ? 0 : -1} aria-label={closeLabel(tab)} title={closeLabel(tab)} onClick={() => onClose(tab.id)}>
              ✕
            </button>
          </div>
        );
      })}
    </div>
  );
}
