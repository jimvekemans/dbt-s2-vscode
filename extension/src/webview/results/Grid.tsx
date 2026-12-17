// A virtualized grid: only the rows and columns in view are in the DOM.
// Rows stay arrays and cells stay text, so odd column names and big numbers are safe.

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { ResultPage } from "../../generated/ResultPage";
import { cellView, columnWidths, type BinaryFormat, type CellRange } from "../../results";

export const ROW_HEIGHT = 22;
const HEAD_HEIGHT = 38;
const OVERSCAN_ROWS = 6;
const OVERSCAN_PX = 200;
/** Room for the button that switches a binary column between hex and text. */
const FORMAT_BUTTON_PX = 30;

export interface CellPos {
  row: number;
  col: number;
}

interface Props {
  /** As it is shown: each binary column in its format. */
  page: ResultPage;
  /** The page as the result holds it: a new one scrolls back to the start, a column shown in another format does not. */
  source: ResultPage;
  /** Prefix of element ids, unique per result. */
  idPrefix: string;
  focus: CellPos | null;
  anchor: CellPos | null;
  canTrace: boolean;
  onFocus(focus: CellPos, anchor: CellPos): void;
  onOpen(pos: CellPos): void;
  onClose(): boolean;
  onTrace(col: number): void;
  onCopy(range: CellRange): void;
  /** How a binary column is shown; asked of binary columns only. */
  formatOf(col: number): BinaryFormat;
  onFormat(col: number): void;
}

export function rangeOf(a: CellPos | null, b: CellPos | null): CellRange | undefined {
  if (!a || !b) return undefined;
  return { top: Math.min(a.row, b.row), bottom: Math.max(a.row, b.row), left: Math.min(a.col, b.col), right: Math.max(a.col, b.col) };
}

/** The first index whose offset ends after `x`. */
function firstAfter(offsets: number[], widths: number[], x: number): number {
  let lo = 0;
  let hi = widths.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (offsets[mid] + widths[mid] <= x) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

export const Grid = memo(function Grid(props: Props) {
  const { page, idPrefix, focus, anchor, canTrace } = props;
  const rows = page.rows.length;
  const cols = page.columns.length;
  // Room for the trace icon.
  const widths = useMemo(
    () => columnWidths(page).map((w, c) => w + (canTrace ? 20 : 0) + (page.columns[c].kind === "binary" ? FORMAT_BUTTON_PX : 0)),
    [page, canTrace],
  );
  const offsets = useMemo(() => {
    const out: number[] = [];
    let x = 0;
    for (const w of widths) {
      out.push(x);
      x += w;
    }
    return out;
  }, [widths]);
  const totalWidth = cols === 0 ? 0 : offsets[cols - 1] + widths[cols - 1];
  const rowNumberWidth = Math.max(44, String(rows).length * 8 + 20);

  const scroller = useRef<HTMLDivElement>(null);
  const [scroll, setScroll] = useState({ top: 0, left: 0, width: 800, height: 400 });
  const frame = useRef(0);
  const measure = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    setScroll({ top: el.scrollTop, left: el.scrollLeft, width: el.clientWidth, height: el.clientHeight });
  }, []);
  const headRow = useRef<HTMLDivElement>(null);
  const numbers = useRef<HTMLDivElement>(null);
  /** Header and row numbers follow at once; the rows in view are re-rendered on the next frame. */
  const follow = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    if (headRow.current) headRow.current.style.transform = `translateX(${-el.scrollLeft}px)`;
    if (numbers.current) numbers.current.style.transform = `translateY(${-el.scrollTop}px)`;
  }, []);
  const onScroll = useCallback(() => {
    follow();
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(measure);
  }, [follow, measure]);
  useLayoutEffect(follow);
  useLayoutEffect(() => {
    measure();
    const el = scroller.current;
    if (!el) return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [measure]);
  useEffect(() => {
    scroller.current?.scrollTo({ top: 0, left: 0 });
  }, [props.source]);

  const firstRow = Math.max(0, Math.floor(scroll.top / ROW_HEIGHT) - OVERSCAN_ROWS);
  const lastRow = Math.min(rows - 1, Math.ceil((scroll.top + scroll.height) / ROW_HEIGHT) + OVERSCAN_ROWS);
  const firstCol = cols === 0 ? 0 : firstAfter(offsets, widths, Math.max(0, scroll.left - OVERSCAN_PX));
  const lastCol = cols === 0 ? -1 : firstAfter(offsets, widths, scroll.left + scroll.width + OVERSCAN_PX);
  const visibleCols: number[] = [];
  for (let c = firstCol; c <= lastCol; c++) visibleCols.push(c);

  const range = rangeOf(anchor, focus);
  const selected = (r: number, c: number) =>
    !!range && (range.top !== range.bottom || range.left !== range.right) && r >= range.top && r <= range.bottom && c >= range.left && c <= range.right;

  /** Keeps the focused cell in view: the grid announces it through aria-activedescendant. */
  useEffect(() => {
    const el = scroller.current;
    if (!el || !focus) return;
    if (focus.row >= 0) {
      const top = focus.row * ROW_HEIGHT;
      if (top < el.scrollTop) el.scrollTop = top;
      else if (top + ROW_HEIGHT > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW_HEIGHT - el.clientHeight;
    }
    const left = offsets[focus.col] ?? 0;
    const right = left + (widths[focus.col] ?? 0);
    if (left < el.scrollLeft) el.scrollLeft = left;
    else if (right > el.scrollLeft + el.clientWidth) el.scrollLeft = Math.min(left, right - el.clientWidth);
    // The width too: opening the detail pane narrows the grid over the focused cell.
  }, [focus, offsets, widths, scroll.width]);

  const move = (to: CellPos, extend: boolean) => {
    const clamped = { row: Math.min(Math.max(to.row, canTrace ? -1 : 0), rows - 1), col: Math.min(Math.max(to.col, 0), cols - 1) };
    if (clamped.row < 0 && rows === 0 && !canTrace) return;
    props.onFocus(clamped, extend && anchor && clamped.row >= 0 ? anchor : clamped);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (cols === 0) return;
    const at = focus ?? { row: rows > 0 ? 0 : -1, col: 0 };
    const page_ = Math.max(1, Math.floor(scroll.height / ROW_HEIGHT) - 1);
    const mod = event.ctrlKey || event.metaKey;
    let handled = true;
    switch (event.key) {
      case "ArrowDown":
        move({ ...at, row: at.row + 1 }, event.shiftKey);
        break;
      case "ArrowUp":
        move({ ...at, row: at.row - 1 }, event.shiftKey);
        break;
      case "ArrowRight":
        move({ ...at, col: at.col + 1 }, event.shiftKey);
        break;
      case "ArrowLeft":
        move({ ...at, col: at.col - 1 }, event.shiftKey);
        break;
      case "PageDown":
        move({ ...at, row: at.row + page_ }, event.shiftKey);
        break;
      case "PageUp":
        move({ ...at, row: Math.max(0, at.row - page_) }, event.shiftKey);
        break;
      case "Home":
        move(mod ? { row: 0, col: 0 } : { ...at, col: 0 }, event.shiftKey);
        break;
      case "End":
        move(mod ? { row: rows - 1, col: cols - 1 } : { ...at, col: cols - 1 }, event.shiftKey);
        break;
      case "Enter":
        if (at.row < 0) props.onTrace(at.col);
        else if (focus) props.onOpen(at);
        else move(at, false);
        break;
      case "Escape":
        handled = props.onClose() || (anchor !== null && focus !== null && (anchor.row !== focus.row || anchor.col !== focus.col));
        if (focus) props.onFocus(focus, focus);
        break;
      default:
        if (mod && event.key.toLowerCase() === "a" && rows > 0) props.onFocus({ row: rows - 1, col: cols - 1 }, { row: 0, col: 0 });
        else if (mod && event.key.toLowerCase() === "c" && focus && focus.row >= 0) props.onCopy(range ?? rangeOf(focus, focus)!);
        else handled = false;
    }
    if (handled) event.preventDefault();
  };

  const cellAt = (event: MouseEvent<HTMLDivElement>): CellPos | undefined => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("[data-row]");
    if (!target) return undefined;
    return { row: Number(target.dataset.row), col: Number(target.dataset.col) };
  };
  const onMouseDown = (event: MouseEvent<HTMLDivElement>) => {
    const pos = cellAt(event);
    if (!pos) return;
    if (pos.col < 0) props.onFocus({ row: pos.row, col: cols - 1 }, { row: pos.row, col: 0 });
    else props.onFocus(pos, event.shiftKey && anchor ? anchor : pos);
  };
  const onDoubleClick = (event: MouseEvent<HTMLDivElement>) => {
    const pos = cellAt(event);
    if (pos && pos.col >= 0) props.onOpen(pos);
  };
  const onClickMore = (event: MouseEvent<HTMLDivElement>) => {
    if (!(event.target as HTMLElement).classList.contains("more")) return;
    const pos = cellAt(event);
    if (pos) props.onOpen(pos);
  };

  const cellId = (r: number, c: number) => `${idPrefix}-${r}-${c}`;
  const active = focus ? cellId(focus.row, focus.col) : undefined;

  const bodyRows = [];
  const numberRows = [];
  for (let r = firstRow; r <= lastRow; r++) {
    const row = page.rows[r];
    numberRows.push(
      <div key={r} className="rownum" data-row={r} data-col={-1} style={{ top: r * ROW_HEIGHT }}>
        {r + 1}
      </div>,
    );
    bodyRows.push(
      <div key={r} role="row" aria-rowindex={r + 2} className="grid-row" style={{ top: r * ROW_HEIGHT, width: totalWidth }}>
        {visibleCols.map((c) => {
          const column = page.columns[c];
          const view = cellView(row[c] ?? null, column.kind);
          const isFocus = focus?.row === r && focus.col === c;
          const classes = ["cell", `look-${view.look}`, `align-${view.align}`, `kind-${column.kind}`];
          if (isFocus) classes.push("focused");
          if (selected(r, c)) classes.push("selected");
          return (
            <div
              key={c}
              id={cellId(r, c)}
              role="gridcell"
              aria-colindex={c + 1}
              aria-selected={isFocus || selected(r, c)}
              className={classes.join(" ")}
              data-row={r}
              data-col={c}
              style={{ left: offsets[c], width: widths[c] }}
            >
              {view.look === "value" ? <span className="text">{view.text}</span> : <span className="marker">{view.text}</span>}
              {view.shortened && <span className="more" title="Show the whole value">⤢</span>}
            </div>
          );
        })}
      </div>,
    );
  }

  return (
    <div
      className="grid"
      role="grid"
      aria-label="Results"
      aria-rowcount={rows + 1}
      aria-colcount={cols}
      aria-activedescendant={active}
      tabIndex={0}
      onKeyDown={onKeyDown}
      onMouseDown={onMouseDown}
      onDoubleClick={onDoubleClick}
      onClick={onClickMore}
      style={{ ["--rownum-width" as string]: `${rowNumberWidth}px`, ["--head-height" as string]: `${HEAD_HEIGHT}px` }}
    >
      <div className="grid-corner" aria-hidden="true">
        #
      </div>
      <div className="grid-head" role="rowgroup">
        <div role="row" aria-rowindex={1} className="grid-head-row" ref={headRow} style={{ width: totalWidth }}>
          {visibleCols.map((c) => {
            const column = page.columns[c];
            const isFocus = focus?.row === -1 && focus.col === c;
            const binary = column.kind === "binary";
            const format = binary ? props.formatOf(c) : "hex";
            const switchTo = format === "hex" ? "text (UTF-8)" : "hex";
            return (
              <div
                key={c}
                id={cellId(-1, c)}
                role="columnheader"
                aria-colindex={c + 1}
                className={`head-cell align-${column.kind === "number" ? "right" : "left"}${isFocus ? " focused" : ""}${canTrace ? " traceable" : ""}${binary ? " formattable" : ""}`}
                style={{ left: offsets[c], width: widths[c] }}
                title={`${column.name} (${column.type}${binary ? `, shown as ${format}` : ""})`}
              >
                <span className="head-name">{column.name}</span>
                <span className="head-type">{column.type}</span>
                {binary && (
                  <button
                    className="format-button"
                    tabIndex={-1}
                    aria-pressed={format === "text"}
                    title={`Show ${column.name} as ${switchTo}`}
                    aria-label={`Show ${column.name} as text`}
                    onMouseDown={(event) => event.stopPropagation()}
                    onClick={(event) => {
                      event.stopPropagation();
                      props.onFormat(c);
                    }}
                  >
                    {format === "hex" ? "0x" : "abc"}
                  </button>
                )}
                {canTrace && (
                  <button
                    className="trace-button"
                    tabIndex={-1}
                    title={`Trace ${column.name} to its sources and uses`}
                    aria-label={`Trace ${column.name} to its sources and uses`}
                    onMouseDown={(event) => event.stopPropagation()}
                    onClick={(event) => {
                      event.stopPropagation();
                      props.onTrace(c);
                    }}
                  >
                    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
                      <path d="M3 2v12M3 4h5M3 8h5M3 12h5M10 4h3M10 8h3M10 12h3" stroke="currentColor" strokeWidth="1.3" fill="none" />
                    </svg>
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </div>
      <div className="grid-rownums" aria-hidden="true">
        <div ref={numbers} style={{ position: "relative" }}>
          {numberRows}
        </div>
      </div>
      <div className="grid-body" ref={scroller} onScroll={onScroll} role="rowgroup">
        <div className="grid-sizer" style={{ width: totalWidth, height: Math.max(rows * ROW_HEIGHT, 1) }} />
        {bodyRows}
        {rows === 0 && <div className="no-rows">No rows.</div>}
      </div>
    </div>
  );
});
