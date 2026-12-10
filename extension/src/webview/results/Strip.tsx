import { useEffect, useRef, type KeyboardEvent } from "react";
import { stripLabel, stripSpoken, stripTooltip, type RunEntry } from "../../scratchRun";

/** The statements of a run, one tab each: the word says how it ended, the colour only adds to it. */
export function Strip({ entries, open, onOpen }: { entries: RunEntry[]; open: number; onOpen(index: number): void }) {
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  // The strip scrolls: the open entry stays in sight.
  useEffect(() => {
    tabs.current[open]?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [open]);
  const move = (event: KeyboardEvent, from: number) => {
    const last = entries.length - 1;
    const to = { ArrowRight: Math.min(from + 1, last), ArrowLeft: Math.max(from - 1, 0), Home: 0, End: last }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    tabs.current[to]?.focus();
  };
  return (
    <div className="strip" role="tablist" aria-label="Statements of this run" aria-orientation="horizontal">
      {entries.map((entry, index) => (
        <button
          key={index}
          ref={(element) => {
            tabs.current[index] = element;
          }}
          id={`entry-${index}`}
          role="tab"
          className={`entry state-${entry.state}${index === open ? " open" : ""}`}
          aria-selected={index === open}
          aria-controls="entry-panel"
          aria-label={stripSpoken(index, entries.length, entry)}
          tabIndex={index === open ? 0 : -1}
          title={stripTooltip(entry)}
          onClick={() => onOpen(index)}
          onKeyDown={(event) => move(event, index)}
        >
          {stripLabel(index, entry)}
        </button>
      ))}
    </div>
  );
}
