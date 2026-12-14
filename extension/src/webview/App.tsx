import { ReactFlowProvider } from "@xyflow/react";
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import type { GraphRequest, Notice, NoticeActionId, PanelState } from "../bridge";
import type { GraphPayload } from "../generated/GraphPayload";
import type { TextRange } from "../generated/TextRange";
import { layerColours, type LayerColours } from "./colours";
import { Graph } from "./Graph";
import { KeyMark } from "./NodeCard";
import { SlideText } from "./SlideText";
import { onHostMessage, vscode } from "./vscode";

const same = (a: GraphRequest | null, b: GraphRequest | null) =>
  !!a && !!b && a.node === b.node && a.column === b.column && a.upstream === b.upstream && a.downstream === b.downstream;

export function App() {
  const [state, setState] = useState<PanelState>({ kind: "loading" });
  const [shown, setShown] = useState<{ graph: GraphPayload; request: GraphRequest } | null>(null);
  const [history, setHistory] = useState<GraphRequest[]>(() => vscode.getState()?.history ?? []);
  const [transforms, setTransforms] = useState(() => !vscode.getState()?.hideTransforms);
  const [announce, setAnnounce] = useState("");
  const goingBack = useRef(false);

  const shownRef = useRef(shown);
  useEffect(
    () =>
      onHostMessage(({ state: next }) => {
        setState(next);
        if (next.kind !== "graph") return;
        const prev = shownRef.current;
        if (prev && !goingBack.current && !same(prev.request, next.request)) {
          setHistory((h) => [...h.slice(-29), prev.request]);
        }
        goingBack.current = false;
        shownRef.current = { graph: next.graph, request: next.request };
        setShown(shownRef.current);
      }),
    [],
  );
  useEffect(() => {
    vscode.postMessage({ type: "ready" });
  }, []);
  useEffect(() => {
    vscode.setState({ history, hideTransforms: !transforms });
  }, [history, transforms]);

  const request = useCallback((r: GraphRequest) => vscode.postMessage({ type: "request", request: r }), []);
  const current = shown?.request ?? null;

  const back = useCallback(() => {
    const previous = history[history.length - 1];
    if (!previous) return;
    goingBack.current = true;
    setHistory((h) => h.slice(0, -1));
    request(previous);
  }, [history, request]);

  const pick = useCallback(
    (node: string, column: string) => current && request({ ...current, node, column }),
    [current, request],
  );
  const recentre = useCallback((node: string) => current && request({ ...current, node, column: null }), [current, request]);
  const clearColumn = useCallback(() => current && request({ ...current, column: null }), [current, request]);
  const open = useCallback((uri: string, range?: TextRange) => vscode.postMessage(range ? { type: "open", uri, range } : { type: "open", uri }), []);
  const act = useCallback((action: NoticeActionId) => vscode.postMessage({ type: "action", action }), []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && current?.column) {
        event.preventDefault();
        clearColumn();
      } else if (event.altKey && event.key === "ArrowLeft") {
        event.preventDefault();
        back();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [current, clearColumn, back]);

  const colours = useMemo(() => layerColours(shown?.graph.nodes ?? []), [shown]);
  const onLaidOut = useCallback(() => {
    if (!shown) return;
    const centre = shown.graph.nodes.find((n) => n.id === shown.graph.centre);
    const name = centre?.display ?? shown.graph.centre;
    setAnnounce(
      shown.graph.column
        ? `Path of ${name}.${shown.graph.column}: ${shown.graph.nodes.length} models.`
        : `${name}: ${shown.graph.nodes.filter((n) => n.distance < 0).length} upstream, ${shown.graph.nodes.filter((n) => n.distance > 0).length} downstream.`,
    );
  }, [shown]);

  const notice = state.kind === "notice" ? state.notice : null;
  const loading = state.kind === "loading";

  return (
    <div className="app">
      <div className="sr-only" aria-live="polite">
        {announce}
      </div>
      <p id="card-help" className="sr-only">
        Enter opens the file. Arrow keys move between models. Escape shows all columns again.
      </p>
      {shown && !notice && (
        <Toolbar
          graph={shown.graph}
          request={shown.request}
          canGoBack={history.length > 0}
          onBack={back}
          onRequest={request}
          onClearColumn={clearColumn}
          onPick={pick}
          transforms={transforms}
          onTransforms={() => setTransforms((on) => !on)}
        />
      )}
      {shown && !notice && shown.graph.nodes.length === 1 && (
        <p className="lonely">
          {shown.graph.column ? "This column is not read from, or fed into, any other model." : "No other model reads from or feeds this one."}
        </p>
      )}
      <div className={`progress${loading ? " progress-on" : ""}`} role="progressbar" aria-hidden={!loading} aria-label="Loading lineage" />
      <main className="stage">
        {notice ? (
          <NoticeView notice={notice} onAct={act} />
        ) : shown ? (
          <>
            <ReactFlowProvider>
              <Graph
                graph={shown.graph}
                colours={colours}
                onOpen={open}
                onRecentre={recentre}
                onPick={pick}
                onLaidOut={onLaidOut}
                transforms={transforms}
              />
            </ReactFlowProvider>
          </>
        ) : null}
      </main>
      {shown && !notice && <Legend graph={shown.graph} colours={colours} />}
    </div>
  );
}

function Toolbar(props: {
  graph: GraphPayload;
  request: GraphRequest;
  canGoBack: boolean;
  onBack(): void;
  onRequest(r: GraphRequest): void;
  onClearColumn(): void;
  onPick(node: string, column: string): void;
  transforms: boolean;
  onTransforms(): void;
}) {
  const { graph, request } = props;
  const centre = graph.nodes.find((n) => n.id === graph.centre);
  const columns = centre?.columns.map((c) => c.name) ?? [];
  const [query, setQuery] = useState("");
  useEffect(() => {
    setQuery("");
  }, [graph.centre, graph.column]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const q = query.trim().toLowerCase();
    const found = columns.find((c) => c === q) ?? columns.find((c) => c.startsWith(q)) ?? columns.find((c) => c.includes(q));
    if (found) props.onPick(graph.centre, found);
  };
  const hops = (side: "upstream" | "downstream", delta: number) => {
    const value = Math.max(0, Math.min(10, request[side] + delta));
    if (value !== request[side]) props.onRequest({ ...request, [side]: value });
  };

  return (
    <header className="toolbar">
      <button type="button" className="icon-button" onClick={props.onBack} disabled={!props.canGoBack} aria-label="Back" title="Back (Alt+Left)">
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M10 3L5 8l5 5" fill="none" strokeWidth="1.5" />
        </svg>
      </button>
      <h1 className="crumb">
        <SlideText className="crumb-model" text={centre?.display ?? graph.centre} />
        {graph.column && (
          <span className="chip">
            <span className="chip-text">{graph.column}</span>
            <button type="button" className="chip-close" onClick={props.onClearColumn} aria-label={`Show all of ${centre?.display ?? "the model"} again`} title="Show the whole model (Esc)">
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" fill="none" strokeWidth="1.5" />
              </svg>
            </button>
          </span>
        )}
        {graph.stale && (
          <span className="badge" title="Older than your last save. It refreshes after the project is read again.">
            stale
          </span>
        )}
      </h1>
      {!graph.column && columns.length > 0 && (
        <form className="find" onSubmit={submit} role="search">
          <label className="sr-only" htmlFor="find-column">
            Trace a column of {centre?.display}
          </label>
          <input
            id="find-column"
            list="centre-columns"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              if (columns.includes(e.target.value)) props.onPick(graph.centre, e.target.value);
            }}
            placeholder="Trace a column…"
            autoComplete="off"
            spellCheck={false}
          />
          <datalist id="centre-columns">
            {columns.map((c) => (
              <option key={c} value={c} />
            ))}
          </datalist>
        </form>
      )}
      {graph.column && (
        <button
          type="button"
          className="toggle"
          aria-pressed={props.transforms}
          onClick={props.onTransforms}
          title={props.transforms ? "Hide how each column is transformed, to see only the lineage" : "Show how each column is transformed"}
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M2.5 3.5h5.8l5.2 5.2-4.8 4.8-5.2-5.2z" />
            <circle cx="5.5" cy="6" r="1" />
          </svg>
          Transformations
        </button>
      )}
      <div className="hops" role="group" aria-label="How far to look">
        <Stepper label="Upstream" value={request.upstream} onChange={(d) => hops("upstream", d)} />
        <Stepper label="Downstream" value={request.downstream} onChange={(d) => hops("downstream", d)} />
      </div>
    </header>
  );
}

function Stepper({ label, value, onChange }: { label: string; value: number; onChange(delta: number): void }) {
  return (
    <span className="stepper">
      <span className="stepper-label" aria-hidden="true">
        {label}
      </span>
      <button type="button" className="icon-button small" onClick={() => onChange(-1)} disabled={value <= 0} aria-label={`${label}: one model fewer`}>
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M4 8h8" fill="none" strokeWidth="1.5" />
        </svg>
      </button>
      <output className="stepper-value" aria-label={`${label}: ${value} ${value === 1 ? "model" : "models"}`}>
        {value}
      </output>
      <button type="button" className="icon-button small" onClick={() => onChange(1)} disabled={value >= 10} aria-label={`${label}: one model more`}>
        <svg viewBox="0 0 16 16" aria-hidden="true">
          <path d="M4 8h8M8 4v8" fill="none" strokeWidth="1.5" />
        </svg>
      </button>
    </span>
  );
}

function Legend({ graph, colours }: { graph: GraphPayload; colours: LayerColours }) {
  const hasColumns = graph.column !== null;
  const hasRows = graph.edges.some((e) => e.kind === "rows");
  const hasUntraced = graph.nodes.some((n) => n.columns.some((c) => c.coverage === "untraced" || c.coverage === "uncertain"));
  const hasKeys = graph.nodes.some((n) => n.columns.some((c) => c.primaryKey));
  return (
    <aside className="legend" aria-label="Legend">
      <ul className="legend-row">
        {[...colours.layers].map(([layer, colour]) => (
          <li key={layer}>
            <span className="swatch" style={{ background: colour }} aria-hidden="true" />
            {layer}
          </li>
        ))}
      </ul>
      {hasKeys && (
        <ul className="legend-row">
          <li>
            <KeyMark on />
            primary key
          </li>
        </ul>
      )}
      {hasColumns && (
        <ul className="legend-row">
          <li>
            <svg className="legend-line" viewBox="0 0 24 8" aria-hidden="true">
              <path d="M0 4h24" />
            </svg>
            value flows
          </li>
          {hasRows && (
            <li>
              <svg className="legend-line legend-line-rows" viewBox="0 0 24 8" aria-hidden="true">
                <path d="M0 4h24" />
              </svg>
              filters or joins
            </li>
          )}
          {hasUntraced && (
            <>
              <li>
                <svg className="mark mark-uncertain" viewBox="0 0 10 10" aria-hidden="true">
                  <circle cx="5" cy="5" r="3.5" fill="none" strokeWidth="1.5" />
                  <path d="M5 1.5 A3.5 3.5 0 0 1 5 8.5 Z" />
                </svg>
                more than one possible origin
              </li>
              <li>
                <svg className="mark mark-untraced" viewBox="0 0 10 10" aria-hidden="true">
                  <circle cx="5" cy="5" r="3.5" fill="none" strokeWidth="1.5" />
                </svg>
                not traced
              </li>
            </>
          )}
        </ul>
      )}
    </aside>
  );
}

function NoticeView({ notice, onAct }: { notice: Notice; onAct(action: NoticeActionId): void }) {
  return (
    <section className={`notice notice-${notice.tone}`} aria-labelledby="notice-title" role={notice.tone === "error" ? "alert" : "status"}>
      <NoticeIcon tone={notice.tone} />
      <h2 id="notice-title">{notice.title}</h2>
      <p>{notice.body}</p>
      {notice.tone === "progress" && <div className="notice-bar" aria-hidden="true" />}
      {notice.actions.length > 0 && (
        <div className="notice-actions">
          {notice.actions.map((a) => (
            <button key={a.id} type="button" className={a.primary ? "button" : "button button-secondary"} onClick={() => onAct(a.id)}>
              {a.label}
            </button>
          ))}
        </div>
      )}
    </section>
  );
}

function NoticeIcon({ tone }: { tone: Notice["tone"] }) {
  const common = { viewBox: "0 0 24 24", "aria-hidden": true, className: `notice-icon notice-icon-${tone}` } as const;
  switch (tone) {
    case "error":
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="9" fill="none" strokeWidth="1.6" />
          <path d="M12 7.5v5.5M12 16v.5" fill="none" strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      );
    case "warning":
      return (
        <svg {...common}>
          <path d="M12 3.5l9 16H3z" fill="none" strokeWidth="1.6" strokeLinejoin="round" />
          <path d="M12 9.5v4.5M12 16.8v.4" fill="none" strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      );
    case "progress":
      return (
        <svg {...common}>
          <circle cx="6" cy="12" r="2.5" />
          <circle cx="18" cy="6" r="2.5" />
          <circle cx="18" cy="18" r="2.5" />
          <path d="M8.5 12h3l4-5M11.5 12l4 5" fill="none" strokeWidth="1.4" />
        </svg>
      );
    default:
      return (
        <svg {...common}>
          <rect x="3" y="8" width="6" height="8" rx="1.5" fill="none" strokeWidth="1.5" />
          <rect x="15" y="3.5" width="6" height="7" rx="1.5" fill="none" strokeWidth="1.5" />
          <rect x="15" y="13.5" width="6" height="7" rx="1.5" fill="none" strokeWidth="1.5" />
          <path d="M9 12h3m0 0V7h3m-3 5v5h3" fill="none" strokeWidth="1.5" />
        </svg>
      );
  }
}
