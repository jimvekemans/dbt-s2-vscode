import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import type { PreviewResult } from "../../generated/PreviewResult";
import type { ResultColumn } from "../../generated/ResultColumn";
import type { ResultPage } from "../../generated/ResultPage";
import {
  binaryAsText,
  byteCount,
  cellPlain,
  goesOn,
  incrementalEmptyText,
  isCancelling,
  isEmptyIncremental,
  LIVE_HINT,
  outcomeTone,
  panelHeader,
  prettyJson,
  previewHint,
  RERUN_FILE_CHANGED,
  rowsWord,
  runningText,
  showPage,
  toMarkdown,
  toTsv,
  VARIANT_LABELS,
  type BinaryFormat,
  type CellRange,
  type ResultsView,
} from "../../results";
import { limitNote, NO_QUERIES, RUN_WITHOUT_LIMIT, type QueriesView } from "../../queries";
import { summaryLine, type RunView } from "../../scratchRun";
import { vscode, onHostMessage } from "./api";
import { Grid, rangeOf, type CellPos } from "./Grid";
import { KeepAliveSwitch } from "./KeepAliveSwitch";
import { QueryTabs } from "./QueryTabs";
import { RerunButton } from "./RerunButton";
import { RowLimitSelect } from "./RowLimitSelect";
import { Strip } from "./Strip";

type CellTexts = Map<string, { text: string | null; error?: string }>;
const textKey = (resultId: number, row: number, col: number) => `${resultId}:${row}:${col}`;

/** How each binary column is shown: the setting's format, or what its header button switched it to. */
interface BinaryFormats {
  formatOf(column: ResultColumn): BinaryFormat;
  switchFormat(column: ResultColumn): void;
}

const BinaryFormatsContext = createContext<BinaryFormats>({ formatOf: () => "hex", switchFormat: () => undefined });

/** What the open query's views need of the rest of the panel: its time limit, and whether it can be run again. */
interface QueryControls {
  queries: QueriesView;
  fileChanged: boolean;
}

const QueryControlsContext = createContext<QueryControls>({ queries: NO_QUERIES, fileChanged: false });

/** The whole text of a value as `format` shows it: a binary one read as UTF-8 when its column is text. */
function shownText(text: string, column: ResultColumn, format: BinaryFormat): string {
  return column.kind === "binary" && format === "text" ? (binaryAsText(text, true) ?? text) : text;
}

export function ResultsApp() {
  const [view, setView] = useState<ResultsView | null>(null);
  const [rowLimit, setRowLimit] = useState(200);
  const [fileChanged, setFileChanged] = useState(false);
  const [texts, setTexts] = useState<CellTexts>(() => new Map());
  const [run, setRun] = useState(0);
  const [cancelledRun, setCancelledRun] = useState<number | undefined>(undefined);
  const [binaryDefault, setBinaryDefault] = useState<BinaryFormat>("hex");
  const [queries, setQueries] = useState<QueriesView>(NO_QUERIES);
  /** By column name, for as long as the panel lives: a rerun keeps what was switched. */
  const [switched, setSwitched] = useState<ReadonlyMap<string, BinaryFormat>>(() => new Map());
  useEffect(
    () =>
      onHostMessage((message) => {
        if (message.type === "view") {
          setView(message.view);
          setRowLimit(message.rowLimit);
          setFileChanged(message.fileChanged);
          setRun(message.run);
          setBinaryDefault(message.binaryFormat);
          setQueries(message.queries);
        } else if (message.type === "queries") {
          setQueries(message.queries);
        } else {
          setTexts((old) => new Map(old).set(textKey(message.resultId, message.row, message.column), { text: message.text, error: message.error }));
        }
      }),
    [],
  );
  useEffect(() => vscode.postMessage({ type: "ready" }), []);

  const cancel = useCallback(() => {
    setCancelledRun(run);
    vscode.postMessage({ type: "cancel" });
  }, [run]);

  const binaryFormats = useMemo<BinaryFormats>(() => {
    const formatOf = (column: ResultColumn) => switched.get(column.name) ?? binaryDefault;
    const switchFormat = (column: ResultColumn) =>
      setSwitched((old) => new Map(old).set(column.name, formatOf(column) === "hex" ? "text" : "hex"));
    return { formatOf, switchFormat };
  }, [switched, binaryDefault]);

  const controls = useMemo<QueryControls>(() => ({ queries, fileChanged }), [queries, fileChanged]);

  if (!view) return <div className="results" />;
  const cancelling = isCancelling(cancelledRun, { view, run });
  const several = queries.tabs.length > 1;
  return (
    <BinaryFormatsContext.Provider value={binaryFormats}>
      <QueryControlsContext.Provider value={controls}>
        <div className="results">
          <QueryTabs
            queries={queries}
            onSelect={(id) => vscode.postMessage({ type: "selectQuery", id })}
            onClose={(id) => vscode.postMessage({ type: "closeQuery", id })}
          />
          <div className="query-panel" id="query-panel" role={several ? "tabpanel" : undefined} aria-labelledby={several && queries.selected ? `query-${queries.selected}` : undefined}>
            <Toolbar view={view} rowLimit={rowLimit} fileChanged={fileChanged} cancelling={cancelling} onCancel={cancel} />
            <Body view={view} texts={texts} cancelling={cancelling} onCancel={cancel} />
          </div>
        </div>
      </QueryControlsContext.Provider>
    </BinaryFormatsContext.Provider>
  );
}

function CancelButton({ cancelling, onCancel }: { cancelling: boolean; onCancel(): void }) {
  return (
    <button className="button primary" disabled={cancelling} aria-busy={cancelling} onClick={onCancel}>
      {cancelling ? "Cancelling…" : "Cancel"}
    </button>
  );
}

function Toolbar({ view, rowLimit, fileChanged, cancelling, onCancel }: { view: ResultsView; rowLimit: number; fileChanged: boolean; cancelling: boolean; onCancel(): void }) {
  const { queries } = useContext(QueryControlsContext);
  const result = view.kind === "result" ? view.result : view.kind === "run" ? view.run.shown : null;
  /** The views of a query that was asked of the server, or was to be: idle and offline have none. */
  const isQuery = view.kind === "running" || view.kind === "result" || view.kind === "run" || view.kind === "error";
  const header = view.kind === "run" ? summaryLine(view.run) : panelHeader(view);
  return (
    <div className="toolbar" role="toolbar" aria-label="Results">
      <div className={`header${goesOn(view) ? " running" : ""}`} title={header} aria-live="polite">
        {header || "Results"}
      </div>
      <div className="actions">
        {goesOn(view) ? (
          <CancelButton cancelling={cancelling} onCancel={onCancel} />
        ) : (
          (view.kind === "result" || view.kind === "run" || view.kind === "error") && (
            <RerunButton fileChanged={fileChanged} onRerun={() => vscode.postMessage({ type: "rerun" })} />
          )
        )}
        {isQuery && <KeepAliveSwitch on={queries.keepAlive} timeoutSeconds={queries.timeoutSeconds} onToggle={(on) => vscode.postMessage({ type: "keepAlive", on })} />}
        <RowLimitSelect rowLimit={rowLimit} fileChanged={fileChanged} onRowLimit={(limit) => vscode.postMessage({ type: "rowLimit", rowLimit: limit })} />
        {result && result.variants.length > 1 && (
          <div className="segmented" role="group" aria-label="Version">
            {result.variants.map((variant) => (
              <button
                key={variant}
                className={`button${variant === result.variant ? " on" : ""}`}
                aria-pressed={variant === result.variant}
                onClick={() => variant !== result.variant && vscode.postMessage({ type: "variant", variant })}
              >
                {VARIANT_LABELS[variant]}
              </button>
            ))}
          </div>
        )}
        {result?.sql && (
          <button className="button" onClick={() => vscode.postMessage({ type: "openSql" })}>
            Open SQL
          </button>
        )}
        {result?.sql && (
          <button className="button" title="Keep this statement under a name: Show Bookmarks lists them" onClick={() => vscode.postMessage({ type: "bookmark" })}>
            Bookmark
          </button>
        )}
      </div>
    </div>
  );
}

function Body({ view, texts, cancelling, onCancel }: { view: ResultsView; texts: CellTexts; cancelling: boolean; onCancel(): void }) {
  switch (view.kind) {
    case "idle":
      return (
        <div className="state">
          <p className="state-title">Nothing previewed yet.</p>
          <p>{previewHint(/Mac/.test(navigator.platform))}</p>
          {!view.live && <p>{LIVE_HINT}</p>}
        </div>
      );
    case "offline":
      return (
        <div className="state">
          <p>{view.message}</p>
          <button className="button primary" onClick={() => vscode.postMessage({ type: "goLive" })}>
            Go Live
          </button>
        </div>
      );
    case "running":
      return <Running startedAt={view.startedAt} cancelling={cancelling} onCancel={onCancel} />;
    case "error":
      return (
        <div className="state tone-error" role="alert">
          <p>{view.message}</p>
        </div>
      );
    case "result":
      return <Result result={view.result} texts={texts} />;
    case "run":
      return <RunBody run={view.run} texts={texts} cancelling={cancelling} onCancel={onCancel} />;
  }
}

/** The strip, and under it the open statement as a single result looks: its own header, its rows or its message. */
function RunBody({ run, texts, cancelling, onCancel }: { run: RunView; texts: CellTexts; cancelling: boolean; onCancel(): void }) {
  const entry = run.entries[run.open];
  return (
    <div className="run">
      <Strip entries={run.entries} open={run.open} onOpen={(index) => vscode.postMessage({ type: "openEntry", index })} />
      <div className="entry-panel" id="entry-panel" role="tabpanel" aria-labelledby={`entry-${run.open}`}>
        {run.shown ? (
          <>
            <div className="entry-header" title={run.shown.header}>
              {run.shown.header}
            </div>
            <Result result={run.shown} texts={texts} />
          </>
        ) : entry.state === "running" ? (
          <Running startedAt={entry.startedAt ?? Date.now()} cancelling={cancelling} onCancel={onCancel} />
        ) : (
          <div className="state">
            <p>Waiting for the statements before it.</p>
          </div>
        )}
      </div>
    </div>
  );
}

function Running({ startedAt, cancelling, onCancel }: { startedAt: number; cancelling: boolean; onCancel(): void }) {
  const { queries } = useContext(QueryControlsContext);
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 100);
    return () => clearInterval(timer);
  }, []);
  return (
    <div className="state">
      <div className="progress" aria-hidden="true" />
      <p className="elapsed" aria-live="off">
        {runningText(cancelling, now - startedAt, limitNote(queries, startedAt))}
      </p>
      <CancelButton cancelling={cancelling} onCancel={onCancel} />
    </div>
  );
}

function Problem({ result }: { result: PreviewResult }) {
  const { fileChanged } = useContext(QueryControlsContext);
  const problem = result.problem;
  const tone = outcomeTone(result.outcome);
  if (!problem) return result.outcome === "cancelled" && !result.page ? <div className="problem tone-info">Cancelled. Nothing more was read.</div> : null;
  return (
    <div className={`problem tone-${tone}`} role={tone === "error" ? "alert" : "status"}>
      <p>{problem.message}</p>
      {problem.command && (
        <div className="command">
          <code>{problem.command}</code>
          <button className="button" onClick={() => vscode.postMessage({ type: "copy", text: problem.command!, what: "the command" })}>
            Copy
          </button>
        </div>
      )}
      {result.outcome === "timedOut" && (
        <div className="problem-actions">
          <button className="button primary" disabled={fileChanged} title={fileChanged ? RERUN_FILE_CHANGED : undefined} onClick={() => vscode.postMessage({ type: "rerunKeptAlive" })}>
            {RUN_WITHOUT_LIMIT}
          </button>
        </div>
      )}
    </div>
  );
}

function Result({ result, texts }: { result: PreviewResult; texts: CellTexts }) {
  const page = result.page;
  return (
    <div className="result">
      {isEmptyIncremental(result) && (
        <div className="stale" role="status">
          <span>{incrementalEmptyText(result.model)}</span>
          <button className="button" onClick={() => vscode.postMessage({ type: "variant", variant: "fullRefresh" })}>
            Preview full refresh
          </button>
        </div>
      )}
      <Problem result={result} />
      {page && <PageView key={result.resultId} result={result} page={page} texts={texts} />}
    </div>
  );
}

function PageView({ result, page, texts }: { result: PreviewResult; page: ResultPage; texts: CellTexts }) {
  const { formatOf, switchFormat } = useContext(BinaryFormatsContext);
  /** What the grid shows and what is copied: each binary column in its format. */
  const shown = useMemo(() => showPage(page, formatOf), [page, formatOf]);
  const [focus, setFocus] = useState<CellPos | null>(null);
  const [anchor, setAnchor] = useState<CellPos | null>(null);
  const [detail, setDetail] = useState(false);
  const range = rangeOf(anchor, focus);
  const multi = !!range && range.top >= 0 && (range.top !== range.bottom || range.left !== range.right);

  const requestText = useCallback(
    (pos: CellPos) => {
      const cell = page.rows[pos.row]?.[pos.col];
      if (cell === null || typeof cell !== "object" || texts.has(textKey(result.resultId, pos.row, pos.col))) return;
      vscode.postMessage({ type: "cellText", resultId: result.resultId, row: pos.row, column: pos.col });
    },
    [page, result.resultId, texts],
  );
  const onFocus = useCallback(
    (next: CellPos, nextAnchor: CellPos) => {
      setFocus(next);
      setAnchor(nextAnchor);
      if (detail && next.row >= 0) requestText(next);
    },
    [detail, requestText],
  );
  const onOpen = useCallback(
    (pos: CellPos) => {
      setFocus(pos);
      setAnchor(pos);
      setDetail(true);
      requestText(pos);
    },
    [requestText],
  );
  const onClose = useCallback(() => {
    if (!detail) return false;
    setDetail(false);
    return true;
  }, [detail]);
  const onTrace = useCallback((col: number) => vscode.postMessage({ type: "trace", column: col }), []);

  const copy = useCallback(
    (format: "tsv" | "markdown", selection?: CellRange) => {
      const text = format === "tsv" ? toTsv(shown, selection) : toMarkdown(shown, selection);
      const rows = selection ? selection.bottom - selection.top + 1 : shown.rows.length;
      const what = `${selection ? "the selection, " : ""}${rowsWord(rows)} as ${format === "tsv" ? "TSV" : "Markdown"}`;
      vscode.postMessage({ type: "copy", text, what });
    },
    [shown],
  );
  const onCopy = useCallback(
    (selection: CellRange) => {
      if (selection.top === selection.bottom && selection.left === selection.right) {
        const column = page.columns[selection.left];
        const cell = shown.rows[selection.top]?.[selection.left] ?? null;
        const full = texts.get(textKey(result.resultId, selection.top, selection.left))?.text;
        const text = full != null ? shownText(full, column, formatOf(column)) : (cellPlain(cell) ?? "");
        vscode.postMessage({ type: "copy", text, what: "the value" });
      } else copy("tsv", selection);
    },
    [copy, formatOf, page, result.resultId, shown, texts],
  );
  const saveCsv = useCallback(() => {
    const textColumns = page.columns.flatMap((column, index) => (column.kind === "binary" && formatOf(column) === "text" ? [index] : []));
    vscode.postMessage({ type: "saveCsv", textColumns });
  }, [formatOf, page]);
  const gridFormatOf = useCallback((col: number) => formatOf(page.columns[col]), [formatOf, page]);
  const onFormat = useCallback((col: number) => switchFormat(page.columns[col]), [page, switchFormat]);

  return (
    <div className="page">
      <div className="page-actions">
        <span className="count">
          {rowsWord(shown.rows.length)}
          {result.moreRows ? ", more exist" : ""} · {page.columns.length.toLocaleString("en-US")} columns
        </span>
        <button className="button" onClick={() => copy("tsv", multi ? range : undefined)}>
          {multi ? "Copy selection as TSV" : "Copy as TSV"}
        </button>
        <button className="button" onClick={() => copy("markdown", multi ? range : undefined)}>
          {multi ? "Copy selection as Markdown" : "Copy as Markdown"}
        </button>
        <button className="button" onClick={saveCsv}>
          Save as CSV…
        </button>
      </div>
      <div className={`page-main${detail ? " with-detail" : ""}`}>
        <Grid
          page={shown}
          source={page}
          idPrefix={`r${result.resultId}`}
          focus={focus}
          anchor={anchor}
          canTrace={result.node !== null}
          onFocus={onFocus}
          onOpen={onOpen}
          onClose={onClose}
          onTrace={onTrace}
          onCopy={onCopy}
          formatOf={gridFormatOf}
          onFormat={onFormat}
        />
        {detail && focus && focus.row >= 0 && (
          <Detail result={result} page={page} pos={focus} texts={texts} onClose={() => setDetail(false)} />
        )}
      </div>
    </div>
  );
}

function Detail({ result, page, pos, texts, onClose }: { result: PreviewResult; page: ResultPage; pos: CellPos; texts: CellTexts; onClose(): void }) {
  const { formatOf, switchFormat } = useContext(BinaryFormatsContext);
  const column = page.columns[pos.col];
  const binary = column.kind === "binary";
  const format = formatOf(column);
  const cell = page.rows[pos.row]?.[pos.col] ?? null;
  const loaded = texts.get(textKey(result.resultId, pos.row, pos.col));
  /** The whole value as its column shows it, once it is known. */
  const whole = cell === null ? null : typeof cell === "string" ? shownText(cell, column, format) : loaded?.text != null ? shownText(loaded.text, column, format) : null;
  const body = useMemo(() => {
    if (cell === null) return { look: "null", text: "NULL" };
    if (whole === "") return { look: "empty", text: binary && format === "hex" ? "No bytes" : "Empty string" };
    if (whole !== null) return { look: "value", text: column.kind === "json" ? prettyJson(whole) : whole };
    if (loaded?.error) return { look: "error", text: loaded.error };
    const size = typeof cell === "object" ? (binary ? `${byteCount(cell.length).toLocaleString("en-US")} bytes` : `${cell.length.toLocaleString("en-US")} characters`) : "";
    return { look: "loading", text: `Loading the whole value (${size})…` };
  }, [binary, cell, column.kind, format, loaded, whole]);
  const hexLength = cell === null ? null : typeof cell === "string" ? cell.length : cell.length;
  const size =
    cell === null ? "" : binary && hexLength !== null ? ` · ${byteCount(hexLength).toLocaleString("en-US")} bytes` : ` · ${(typeof cell === "string" ? [...cell].length : cell.length).toLocaleString("en-US")} characters`;
  const copyable = body.look === "value" || body.look === "empty";
  return (
    <aside
      className="detail"
      aria-label={`Value of ${column.name}, row ${pos.row + 1}`}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        onClose();
        document.querySelector<HTMLElement>(".grid")?.focus();
      }}
    >
      <div className="detail-head">
        <div>
          <div className="detail-name">{column.name}</div>
          <div className="detail-meta">
            {column.type} · row {(pos.row + 1).toLocaleString("en-US")}
            {size}
            {binary ? ` · shown as ${format === "hex" ? "hex" : "UTF-8 text"}` : ""}
          </div>
        </div>
        <div className="detail-actions">
          {binary && (
            <button className="button" title={`Switch ${column.name} to ${format === "hex" ? "text" : "hex"}, in the grid too`} onClick={() => switchFormat(column)}>
              {format === "hex" ? "Show as text" : "Show as hex"}
            </button>
          )}
          {copyable && (
            <button className="button" onClick={() => vscode.postMessage({ type: "copy", text: whole ?? "", what: "the value" })}>
              Copy
            </button>
          )}
          <button className="button" onClick={onClose} aria-label="Close (Escape)" title="Close (Escape)">
            ✕
          </button>
        </div>
      </div>
      <pre className={`detail-value look-${body.look} kind-${column.kind}`} tabIndex={0}>
        {body.text}
      </pre>
    </aside>
  );
}
