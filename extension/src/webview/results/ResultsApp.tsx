import { useCallback, useEffect, useMemo, useState } from "react";
import type { PreviewResult } from "../../generated/PreviewResult";
import type { ResultPage } from "../../generated/ResultPage";
import {
  cellPlain,
  incrementalEmptyText,
  isEmptyIncremental,
  LIVE_HINT,
  outcomeTone,
  panelHeader,
  prettyJson,
  previewHint,
  ROW_LIMITS,
  rowsWord,
  runningText,
  toMarkdown,
  toTsv,
  VARIANT_LABELS,
  type CellRange,
  type ResultsView,
} from "../../results";
import { summaryLine, type RunView } from "../../scratchRun";
import { vscode, onHostMessage } from "./api";
import { Grid, rangeOf, type CellPos } from "./Grid";
import { RerunButton } from "./RerunButton";
import { Strip } from "./Strip";

type CellTexts = Map<string, { text: string | null; error?: string }>;
const textKey = (resultId: number, row: number, col: number) => `${resultId}:${row}:${col}`;

export function ResultsApp() {
  const [view, setView] = useState<ResultsView | null>(null);
  const [rowLimit, setRowLimit] = useState(200);
  const [fileChanged, setFileChanged] = useState(false);
  const [texts, setTexts] = useState<CellTexts>(() => new Map());
  const [cancelling, setCancelling] = useState(false);
  useEffect(
    () =>
      onHostMessage((message) => {
        if (message.type === "view") {
          setView(message.view);
          setRowLimit(message.rowLimit);
          setFileChanged(message.fileChanged);
          // A run keeps telling its statements while it stops: Cancel stays "Cancelling…" until it has ended.
          setCancelling((was) => was && goesOn(message.view) && message.view.kind === "run");
        } else {
          setTexts((old) => new Map(old).set(textKey(message.resultId, message.row, message.column), { text: message.text, error: message.error }));
        }
      }),
    [],
  );
  useEffect(() => vscode.postMessage({ type: "ready" }), []);

  const cancel = useCallback(() => {
    setCancelling(true);
    vscode.postMessage({ type: "cancel" });
  }, []);

  if (!view) return <div className="results" />;
  return (
    <div className="results">
      <Toolbar view={view} rowLimit={rowLimit} fileChanged={fileChanged} cancelling={cancelling} onCancel={cancel} />
      <Body view={view} texts={texts} cancelling={cancelling} onCancel={cancel} />
    </div>
  );
}

function CancelButton({ cancelling, onCancel }: { cancelling: boolean; onCancel(): void }) {
  return (
    <button className="button primary" disabled={cancelling} aria-busy={cancelling} onClick={onCancel}>
      {cancelling ? "Cancelling…" : "Cancel"}
    </button>
  );
}

/** A run that still sends statements. */
const goesOn = (view: ResultsView) => view.kind === "running" || (view.kind === "run" && view.run.elapsedMs === undefined);

function Toolbar({ view, rowLimit, fileChanged, cancelling, onCancel }: { view: ResultsView; rowLimit: number; fileChanged: boolean; cancelling: boolean; onCancel(): void }) {
  const result = view.kind === "result" ? view.result : view.kind === "run" ? view.run.shown : null;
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
        <label className="limit">
          <span>Rows</span>
          <select value={rowLimit} onChange={(e) => vscode.postMessage({ type: "rowLimit", rowLimit: Number(e.target.value) })}>
            {ROW_LIMITS.map((n) => (
              <option key={n} value={n}>
                {n.toLocaleString("en-US")}
              </option>
            ))}
          </select>
        </label>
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
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 100);
    return () => clearInterval(timer);
  }, []);
  return (
    <div className="state">
      <div className="progress" aria-hidden="true" />
      <p className="elapsed" aria-live="off">
        {runningText(cancelling, now - startedAt)}
      </p>
      <CancelButton cancelling={cancelling} onCancel={onCancel} />
    </div>
  );
}

function Problem({ result }: { result: PreviewResult }) {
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
      const text = format === "tsv" ? toTsv(page, selection) : toMarkdown(page, selection);
      const rows = selection ? selection.bottom - selection.top + 1 : page.rows.length;
      const what = `${selection ? "the selection, " : ""}${rowsWord(rows)} as ${format === "tsv" ? "TSV" : "Markdown"}`;
      vscode.postMessage({ type: "copy", text, what });
    },
    [page],
  );
  const onCopy = useCallback(
    (selection: CellRange) => {
      if (selection.top === selection.bottom && selection.left === selection.right) {
        const cell = page.rows[selection.top]?.[selection.left] ?? null;
        const full = texts.get(textKey(result.resultId, selection.top, selection.left))?.text;
        vscode.postMessage({ type: "copy", text: full ?? cellPlain(cell) ?? "", what: "the value" });
      } else copy("tsv", selection);
    },
    [copy, page, result.resultId, texts],
  );

  return (
    <div className="page">
      <div className="page-actions">
        <span className="count">
          {rowsWord(page.rows.length)}
          {result.moreRows ? ", more exist" : ""} · {page.columns.length.toLocaleString("en-US")} columns
        </span>
        <button className="button" onClick={() => copy("tsv", multi ? range : undefined)}>
          {multi ? "Copy selection as TSV" : "Copy as TSV"}
        </button>
        <button className="button" onClick={() => copy("markdown", multi ? range : undefined)}>
          {multi ? "Copy selection as Markdown" : "Copy as Markdown"}
        </button>
        <button className="button" onClick={() => vscode.postMessage({ type: "saveCsv" })}>
          Save as CSV…
        </button>
      </div>
      <div className={`page-main${detail ? " with-detail" : ""}`}>
        <Grid
          page={page}
          idPrefix={`r${result.resultId}`}
          focus={focus}
          anchor={anchor}
          canTrace={result.node !== null}
          onFocus={onFocus}
          onOpen={onOpen}
          onClose={onClose}
          onTrace={onTrace}
          onCopy={onCopy}
        />
        {detail && focus && focus.row >= 0 && (
          <Detail result={result} page={page} pos={focus} texts={texts} onClose={() => setDetail(false)} />
        )}
      </div>
    </div>
  );
}

function Detail({ result, page, pos, texts, onClose }: { result: PreviewResult; page: ResultPage; pos: CellPos; texts: CellTexts; onClose(): void }) {
  const column = page.columns[pos.col];
  const cell = page.rows[pos.row]?.[pos.col] ?? null;
  const loaded = texts.get(textKey(result.resultId, pos.row, pos.col));
  const body = useMemo(() => {
    if (cell === null) return { look: "null", text: "NULL" };
    if (cell === "") return { look: "empty", text: "Empty string" };
    if (typeof cell === "string") return { look: "value", text: column.kind === "json" ? prettyJson(cell) : cell };
    if (loaded?.text != null) return { look: "value", text: column.kind === "json" ? prettyJson(loaded.text) : loaded.text };
    if (loaded?.error) return { look: "error", text: loaded.error };
    return { look: "loading", text: `Loading the whole value (${cell.length.toLocaleString("en-US")} characters)…` };
  }, [cell, column.kind, loaded]);
  const length = cell === null ? null : typeof cell === "string" ? [...cell].length : cell.length;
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
            {length !== null ? ` · ${length.toLocaleString("en-US")} characters` : ""}
          </div>
        </div>
        <div className="detail-actions">
          {copyable && (
            <button className="button" onClick={() => vscode.postMessage({ type: "copy", text: typeof cell === "string" ? cell : (loaded?.text ?? ""), what: "the value" })}>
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
