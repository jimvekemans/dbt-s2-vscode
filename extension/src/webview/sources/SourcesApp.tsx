import { memo, useCallback, useDeferredValue, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import type { MissingSource } from "../../generated/MissingSource";
import { finalSource, plainText } from "../../sourcesText";
import {
  LABELS,
  NONE_MISSING,
  FIX_FIELDS,
  NOTHING_TICKED,
  WIDE_LIST,
  addTyped,
  allItems,
  changeCountText,
  choicesOf,
  columnsText,
  counterText,
  declareLabel,
  declareTitle,
  defaultFile,
  draftProblems,
  emptyDraft,
  fileOptions,
  hasProblems,
  filterCountText,
  groupHeading,
  isDeclareKey,
  itemKey,
  listGroups,
  moreLinesText,
  namesOf,
  databasesText,
  readersOf,
  rowName,
  tableText,
  tickedFor,
  tickedItems,
  type Draft,
  type FileChoice,
  type FilePreview,
  type ListGroup,
  type PlanAnswer,
  type SourcesHostMessage,
  type SourcesList,
  type SourcesNoticeWhy,
  type SourcesView,
  type SourcesWebviewMessage,
} from "../../sourcesView";
import { Icon, type IconName } from "../modified/icons";

/** What the app needs of VS Code. The app never reaches for the API itself, so that a test can draw it. */
export interface SourcesHost {
  post(message: SourcesWebviewMessage): void;
  subscribe(handler: (message: SourcesHostMessage) => void): () => void;
}

/** How the last declaration went, as a line above what scrolls. */
export interface Status {
  ok: boolean;
  text: string;
  useSource: string | null;
}

const PLAN_DELAY_MS = 200;
const isMac = (): boolean => typeof navigator !== "undefined" && /Mac/.test(navigator.platform);

export function SourcesApp({ host }: { host: SourcesHost }) {
  const [view, setView] = useState<SourcesView | null>(null);
  const [draft, setDraft] = useState<Draft>(emptyDraft);
  const [plan, setPlan] = useState<PlanAnswer | null>(null);
  const [planning, setPlanning] = useState(false);
  const [declaring, setDeclaring] = useState(false);
  const [status, setStatus] = useState<Status | null>(null);
  const session = useRef<number | null>(null);
  const seq = useRef(0);
  /** The keys a declaration sent: they leave the draft once it is written. */
  const sent = useRef<Set<string>>(new Set());

  useEffect(() => {
    const stop = host.subscribe((message) => {
      if (message.type === "view") {
        setView(message.view);
        if (message.view.kind !== "list") return;
        const list = message.view.list;
        const same = session.current === list.session;
        session.current = list.session;
        if (!same) {
          setStatus(null);
          setPlan(null);
        }
        setDraft((previous) => {
          const base = same ? previous : emptyDraft();
          const typedKeys = base.typed.map(itemKey).filter((key) => base.ticked.has(key));
          const ticked = tickedFor(list.items, list.ticks, base);
          return { ...base, ticked: new Set([...ticked, ...typedKeys]), seen: new Set([...base.seen, ...list.items.map(itemKey)]) };
        });
        return;
      }
      if (message.session !== session.current) return;
      if (message.type === "planned") {
        if (message.seq !== seq.current) return;
        setPlan(message.answer);
        setPlanning(false);
        return;
      }
      setDeclaring(false);
      setStatus({ ok: message.ok, text: message.message, useSource: message.useSource });
      if (!message.ok) return;
      const gone = sent.current;
      setDraft((previous) => ({
        ...previous,
        ticked: new Set([...previous.ticked].filter((key) => !gone.has(key))),
        typed: previous.typed.filter((item) => !gone.has(itemKey(item))),
      }));
    });
    host.post({ type: "ready" });
    return stop;
  }, [host]);

  const list = view?.kind === "list" ? view.list : null;
  const choices = useMemo(() => (list ? choicesOf(list.session, list.items, draft, list.sourceFiles, list.newFile) : undefined), [list, draft]);

  // The YAML follows the ticks: asked again shortly after the last change, and the answer to an older ask is dropped.
  useEffect(() => {
    // Counted now, not when it is sent: an answer to an earlier ask that arrives meanwhile is dropped.
    const mine = ++seq.current;
    if (!choices) {
      setPlan(null);
      setPlanning(false);
      return;
    }
    setPlanning(true);
    const timer = setTimeout(() => host.post({ type: "plan", seq: mine, choices }), PLAN_DELAY_MS);
    return () => clearTimeout(timer);
  }, [host, choices]);

  const change = useCallback((next: (draft: Draft) => Draft) => {
    setStatus((previous) => (previous?.ok ? previous : null));
    setDraft(next);
  }, []);

  const declare = useCallback(() => {
    if (declaring || !choices || plan?.outcome !== "changes") return;
    sent.current = new Set([...choices.ticked, ...(list ? tickedItems(list.items, draft).map(itemKey) : [])]);
    setDeclaring(true);
    setStatus(null);
    host.post({ type: "declare", choices });
  }, [host, choices, declaring, draft, list, plan]);

  return (
    <SourcesScreen
      view={view}
      draft={draft}
      plan={plan}
      planning={planning}
      declaring={declaring}
      canDeclare={choices !== undefined && plan?.outcome === "changes" && !planning}
      status={status}
      mac={isMac()}
      post={host.post}
      onChange={change}
      onDeclare={declare}
    />
  );
}

export interface ScreenProps {
  view: SourcesView | null;
  draft: Draft;
  plan: PlanAnswer | null;
  planning: boolean;
  declaring: boolean;
  canDeclare: boolean;
  status: Status | null;
  mac: boolean;
  post(message: SourcesWebviewMessage): void;
  onChange(next: (draft: Draft) => Draft): void;
  onDeclare(): void;
}

/** What the tab draws: the tables and what they write, or the one sentence that says why there are none. */
export function SourcesScreen(props: ScreenProps) {
  const { view, planning, declaring, mac, onDeclare } = props;
  if (view === null) return <Skeleton />;
  const busy = (view.kind === "notice" && view.why === "indexing") || planning || declaring;
  return (
    <div
      className="docs sources"
      onKeyDown={(event) => {
        if (view.kind === "list" && isDeclareKey(event, mac)) {
          event.preventDefault();
          onDeclare();
        }
      }}
    >
      <div className={busy ? "load on" : "load"} aria-hidden="true" />
      {view.kind === "list" ? <List {...props} list={view.list} /> : <Empty view={view} post={props.post} />}
    </div>
  );
}

function Skeleton() {
  return (
    <div className="docs sources" aria-busy="true" aria-label={LABELS.loading}>
      <div className="load on" aria-hidden="true" />
      <div className="top">
        <span className="bone" style={{ width: 160 }} />
      </div>
      <div className="skeleton-rows" aria-hidden="true">
        {[0, 1, 2, 3].map((index) => (
          <div key={index} className="skeleton-row">
            <span className="bone" style={{ width: 16 }} />
            <span className="bone" style={{ width: 140 }} />
            <span className="bone grow" />
          </div>
        ))}
      </div>
    </div>
  );
}

function List(props: ScreenProps & { list: SourcesList }) {
  const { list, draft, plan, declaring, canDeclare, status, mac, post, onChange, onDeclare } = props;
  const items = useMemo(() => allItems(list.items, draft), [list.items, draft]);
  const ticked = useMemo(() => tickedItems(list.items, draft), [list.items, draft]);
  return (
    <>
      <div className="top">
        <div className="identity">
          <h2 className="model-name">{LABELS.title}</h2>
          <span className="pill" title={LABELS.project}>
            {plainText(list.project)}
          </span>
        </div>
        <div className="summary">
          {items.length > 0 && <span className="counter">{counterText(ticked.length, items.length)}</span>}
          {list.waiting !== null && (
            <button type="button" className="button" disabled={declaring} onClick={() => post({ type: "cancel", session: list.session })}>
              {LABELS.cancel}
            </button>
          )}
          {items.length > 0 && (
            <button
              type="button"
              className="button primary"
              disabled={declaring || !canDeclare}
              title={declareTitle(mac)}
              aria-keyshortcuts={mac ? "Meta+Enter" : "Control+Enter"}
              onClick={onDeclare}
            >
              {declaring ? LABELS.declaring : ticked.length === 0 ? LABELS.declare : declareLabel(ticked.length)}
            </button>
          )}
        </div>
      </div>
      {/* Above what scrolls: how a declaration went is said where it is seen, also from a row far down. */}
      <div className="live" aria-live="polite">
        {status !== null && (
          <Banner icon={status.ok ? "circleCheck" : "error"} tone={status.ok ? "ok" : "error"} text={status.text} role={status.ok ? "status" : "alert"}>
            {status.useSource !== null && (
              <button type="button" className="button" onClick={() => post({ type: "useSource", session: list.session })}>
                {status.useSource}
              </button>
            )}
          </Banner>
        )}
      </div>
      <div className="scroll">
        {list.waiting !== null && <Banner icon="info" text={list.waiting} />}
        {plan !== null && plan.outcome !== "changes" && ticked.length > 0 && <Banner icon="warning" text={plan.message} />}
        <div className={items.length === 0 ? "layout sources-layout alone" : "layout sources-layout"}>
          <div className="main">
            <Tables list={list} items={items} draft={draft} post={post} onChange={onChange} />
          </div>
          {items.length > 0 && (
            <aside className="written" aria-label={LABELS.written}>
              <h3 className="section-title">{LABELS.written}</h3>
              <Written plan={plan} ticked={ticked.length} blocked={hasProblems(draftProblems(draft))} post={post} />
            </aside>
          )}
        </div>
      </div>
    </>
  );
}

interface TablesProps {
  list: SourcesList;
  items: MissingSource[];
  draft: Draft;
  post(message: SourcesWebviewMessage): void;
  onChange(next: (draft: Draft) => Draft): void;
}

/** The tables, by source, with a filter once there are many, and the field to type one more. */
function Tables({ list, items, draft, post, onChange }: TablesProps) {
  const heading = useId();
  const [text, setText] = useState("");
  const [tickedOnly, setTickedOnly] = useState(false);
  const deferred = useDeferredValue(text);
  const wide = items.length > WIDE_LIST;
  const groups = useMemo(() => listGroups(items), [items]);
  const needle = (wide ? deferred : "").trim().toLowerCase();
  const visible = useCallback(
    (item: MissingSource) => (!wide || !tickedOnly || draft.ticked.has(itemKey(item))) && (needle === "" || tableText(item).toLowerCase().includes(needle) || item.source.toLowerCase().includes(needle)),
    [wide, tickedOnly, draft.ticked, needle],
  );
  const shown = items.filter(visible).length;
  const filtering = wide && (text.trim() !== "" || tickedOnly);
  const problems = useMemo(() => draftProblems(draft), [draft]);
  return (
    <section aria-labelledby={heading} className="columns tables">
      <div className="section-bar">
        <h3 id={heading} className="section-title">
          {LABELS.tables} <span className="count-badge">{items.length}</span>
        </h3>
        {wide && (
          <>
            <input type="search" className="filter" aria-label={LABELS.filter} placeholder={LABELS.filter} value={text} onChange={(event) => setText(event.target.value)} />
            <button type="button" className={tickedOnly ? "chip on" : "chip"} aria-pressed={tickedOnly} onClick={() => setTickedOnly((on) => !on)}>
              {LABELS.tickedOnly}
            </button>
            <span className="muted filter-count" aria-live="polite">
              {filtering ? filterCountText(shown, items.length) : ""}
            </span>
          </>
        )}
      </div>
      {items.length === 0 ? (
        <div className="none-missing" role="status">
          <Icon name="circleCheck" />
          <span>{NONE_MISSING}</span>
        </div>
      ) : shown === 0 ? (
        <div className="no-match" role="status">
          <p>{LABELS.noMatch}</p>
          <button
            type="button"
            className="button"
            onClick={() => {
              setText("");
              setTickedOnly(false);
            }}
          >
            {LABELS.clearFilter}
          </button>
        </div>
      ) : (
        <div className="rows" role="table" aria-label={LABELS.tables} aria-rowcount={shown + 1}>
          <div className="rows-head" role="row">
            <span role="columnheader" className="c-tick">
              <span className="visually-hidden">{LABELS.tick("")}</span>
            </span>
            <span role="columnheader" className="c-name">
              {LABELS.headers.table}
            </span>
            <span role="columnheader" className="c-read">
              {LABELS.headers.readBy}
            </span>
            <span role="columnheader" className="c-cols">
              {LABELS.headers.columns}
            </span>
          </div>
          {groups.map((group) => {
            const rows = group.items.filter(visible);
            return rows.length === 0 ? null : <Group key={group.id} group={group} rows={rows} list={list} draft={draft} problems={problems} post={post} onChange={onChange} />;
          })}
        </div>
      )}
      <AddTable list={list} draft={draft} onChange={onChange} />
    </section>
  );
}

interface GroupProps {
  group: ListGroup;
  rows: MissingSource[];
  list: SourcesList;
  draft: Draft;
  problems: ReturnType<typeof draftProblems>;
  post(message: SourcesWebviewMessage): void;
  onChange(next: (draft: Draft) => Draft): void;
}

const NEW_FILE_VALUE = "\u0000new";

/** A source: its name (typed for tables written by hand), the file that declares it, and its tables. */
function Group({ group, rows, list, draft, problems, post, onChange }: GroupProps) {
  const names = namesOf(draft);
  const source = finalSource(group.items[0], names);
  const tickedHere = rows.filter((item) => draft.ticked.has(itemKey(item)));
  const all = tickedHere.length === rows.length;
  const some = tickedHere.length > 0 && !all;
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (box.current) box.current.indeterminate = some;
  }, [some]);
  const sameSource = allItems(list.items, draft).filter((item) => draft.ticked.has(itemKey(item)) && finalSource(item, names) === source);
  const fallback = defaultFile({ source, items: sameSource.length > 0 ? sameSource : group.items }, list.sourceFiles, list.newFile);
  const choice: FileChoice = draft.files.get(source) ?? fallback;
  const options = fileOptions({ source, items: group.items }, list.sourceFiles);
  if (choice.kind === "file" && !options.includes(choice.file)) options.unshift(choice.file);
  const setFile = (next: FileChoice) => onChange((previous) => ({ ...previous, files: new Map(previous.files).set(source, next) }));
  const nameProblem = group.handWritten ? problems.names.get(group.suggested) : undefined;
  const fileProblem = problems.files.get(source);
  const tickAll = (on: boolean) =>
    onChange((previous) => {
      const next = new Set(previous.ticked);
      for (const item of rows) {
        if (on) next.add(itemKey(item));
        else next.delete(itemKey(item));
      }
      return { ...previous, ticked: next };
    });
  return (
    <div role="rowgroup" className="group" data-group={group.id}>
      <div role="row" className="group-head">
        <span role="cell" className="c-tick">
          <input ref={box} type="checkbox" checked={all} aria-label={LABELS.tickGroup(group.suggested)} onChange={(event) => tickAll(event.target.checked)} />
        </span>
        <span role="cell" className="group-source">
          <Icon name="source" />
          {group.handWritten ? (
            <input
              className={nameProblem ? "inline-field invalid" : "inline-field"}
              aria-label={LABELS.sourceName(group.suggested)}
              aria-invalid={nameProblem !== undefined || undefined}
              title={nameProblem}
              spellCheck={false}
              value={draft.names.get(group.suggested) ?? group.suggested}
              onChange={(event) => {
                const value = event.target.value;
                onChange((previous) => ({ ...previous, names: new Map(previous.names).set(group.suggested, value) }));
              }}
            />
          ) : (
            <span className="source-name">{plainText(group.suggested)}</span>
          )}
          {group.handWritten && <span className="muted from">{databasesText(group.items)}</span>}
          <span className="pill" title={groupHeading(group)}>
            {group.handWritten ? LABELS.kinds.hand : LABELS.kinds.call}
          </span>
        </span>
        <span role="cell" className="group-file">
          <span className="muted">in</span>
          <select
            aria-label={LABELS.fileOf(source)}
            value={choice.kind === "new" ? NEW_FILE_VALUE : choice.file}
            onChange={(event) => setFile(event.target.value === NEW_FILE_VALUE ? { kind: "new", file: list.newFile } : { kind: "file", file: event.target.value })}
          >
            {options.map((file) => (
              <option key={file} value={file}>
                {plainText(file, 120)}
              </option>
            ))}
            <option value={NEW_FILE_VALUE}>{LABELS.newFile}</option>
          </select>
          {choice.kind === "new" && (
            <input
              className={fileProblem ? "inline-field path invalid" : "inline-field path"}
              aria-label={LABELS.newFilePath(source)}
              aria-invalid={fileProblem !== undefined || undefined}
              title={fileProblem}
              spellCheck={false}
              value={choice.file}
              onChange={(event) => setFile({ kind: "new", file: event.target.value })}
            />
          )}
        </span>
        {(nameProblem ?? fileProblem) !== undefined && (
          <span role="cell" className="group-problem">
            {nameProblem ?? fileProblem}
          </span>
        )}
      </div>
      {rows.map((item) => (
        <Row key={itemKey(item)} item={item} ticked={draft.ticked.has(itemKey(item))} typed={draft.typed.includes(item)} post={post} onChange={onChange} />
      ))}
    </div>
  );
}

interface RowProps {
  item: MissingSource;
  ticked: boolean;
  typed: boolean;
  post(message: SourcesWebviewMessage): void;
  onChange(next: (draft: Draft) => Draft): void;
}

const Row = memo(function Row({ item, ticked, typed, post, onChange }: RowProps) {
  const key = itemKey(item);
  const name = tableText(item);
  const first = item.readBy[0];
  const toggle = (on: boolean) =>
    onChange((previous) => {
      const next = new Set(previous.ticked);
      if (on) next.add(key);
      else next.delete(key);
      return { ...previous, ticked: next };
    });
  return (
    <div role="row" className={ticked ? "row ticked" : "row"} data-ticked={ticked ? "true" : "false"}>
      <span role="cell" className="c-tick">
        <input type="checkbox" checked={ticked} aria-label={LABELS.tick(name)} onChange={(event) => toggle(event.target.checked)} />
      </span>
      <span role="cell" className="c-name name" title={name}>
        {rowName(item)}
        {typed && <span className="typed-mark">{LABELS.typed}</span>}
      </span>
      <span role="cell" className="c-read">
        {first === undefined ? (
          <span className="muted">{readersOf(item)}</span>
        ) : (
          <button type="button" className="link-btn reader" title={`Open ${readersOf(item)}`} onClick={() => post({ type: "open", uri: first.uri })}>
            {readersOf(item)}
          </button>
        )}
      </span>
      <span role="cell" className="c-cols">
        {item.knownColumns > 0 && <span className="pill">{columnsText(item.knownColumns)}</span>}
      </span>
    </div>
  );
});

/** A table that no model reads yet, typed as database.table. */
function AddTable({ list, draft, onChange }: { list: SourcesList; draft: Draft; onChange(next: (draft: Draft) => Draft): void }) {
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const note = useId();
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (list.typeFirst) field.current?.focus();
  }, [list.typeFirst, list.session]);
  const add = () => {
    if (text.trim() === "") return;
    const done = addTyped(list.items, draft, text);
    if (done.problem !== undefined) return setProblem(done.problem);
    setProblem(null);
    setText("");
    onChange(() => done.draft);
  };
  return (
    <div className="add-table">
      <label className="section-title add-label" htmlFor={`${note}-field`}>
        {LABELS.addTable}
      </label>
      <input
        id={`${note}-field`}
        ref={field}
        className={problem ? "filter invalid" : "filter"}
        placeholder={LABELS.addPlaceholder}
        spellCheck={false}
        value={text}
        aria-invalid={problem !== null || undefined}
        aria-describedby={problem !== null ? note : undefined}
        onChange={(event) => {
          setText(event.target.value);
          setProblem(null);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter" && !event.ctrlKey && !event.metaKey) {
            event.preventDefault();
            add();
          }
        }}
      />
      <button type="button" className="button" disabled={text.trim() === ""} onClick={add}>
        {LABELS.add}
      </button>
      {problem !== null && (
        <span id={note} className="problem" role="alert">
          {problem}
        </span>
      )}
    </div>
  );
}

/** The YAML the declaration writes, file by file, with the lines around it. */
function Written({ plan, ticked, blocked, post }: { plan: PlanAnswer | null; ticked: number; blocked: boolean; post(message: SourcesWebviewMessage): void }) {
  if (ticked === 0) return <p className="none">{NOTHING_TICKED}</p>;
  if (blocked) return <p className="none">{FIX_FIELDS}</p>;
  if (plan === null) return <div className="written-wait" aria-hidden="true" />;
  if (plan.outcome !== "changes") return <p className="none">{plan.message}</p>;
  return (
    <>
      <p className="written-title">{plan.title}</p>
      {plan.files.map((file) => (
        <FileBlock key={file.uri} file={file} post={post} />
      ))}
    </>
  );
}

function FileBlock({ file, post }: { file: FilePreview; post(message: SourcesWebviewMessage): void }) {
  return (
    <div className="file-preview">
      <div className="file-head">
        <button type="button" className="link-btn file-name" title={`Open ${file.file}`} onClick={() => post({ type: "open", uri: file.uri })} disabled={file.created}>
          {plainText(file.file, 160)}
        </button>
        {file.created && <span className="pill pill-ok">{LABELS.newFilePill}</span>}
        <span className="muted change-count">{changeCountText(file)}</span>
      </div>
      <div className="code" role="table" aria-label={file.file}>
        {file.lines.map((line, index) =>
          line.kind === "gap" ? (
            <div key={index} role="row" className="code-row gap" aria-hidden="true">
              <span className="ln" />
              <span className="mark" />
              <span className="text">⋯</span>
            </div>
          ) : (
            <div key={index} role="row" className={`code-row ${line.kind}`}>
              <span role="cell" className="ln">
                {line.line ?? ""}
              </span>
              <span role="cell" className="mark" aria-label={line.kind === "added" ? "added" : line.kind === "removed" ? "removed" : undefined}>
                {line.kind === "added" ? "+" : line.kind === "removed" ? "−" : ""}
              </span>
              <span role="cell" className="text">
                {line.text}
              </span>
            </div>
          ),
        )}
      </div>
      {file.more > 0 && <p className="none more">{moreLinesText(file.more)}</p>}
    </div>
  );
}

function Banner({ icon, text, tone = "note", role = "note", children }: { icon: IconName; text: string; tone?: "note" | "ok" | "error"; role?: "note" | "status" | "alert"; children?: ReactNode }) {
  return (
    <div className={`banner banner-${tone}`} role={role}>
      <Icon name={icon} />
      <span>{text}</span>
      {children}
    </div>
  );
}

const EMPTY_ICONS: Record<SourcesNoticeWhy, IconName> = { noProject: "folder", indexing: "clock", serverDown: "error", failed: "error" };

function Empty({ view, post }: { view: Extract<SourcesView, { kind: "notice" }>; post(message: SourcesWebviewMessage): void }) {
  const action = view.action;
  const press = () => {
    if (action === null) return;
    if (action.to === "refresh") post({ type: "refresh" });
    else post({ type: "go", to: action.to });
  };
  return (
    <div className={`empty tone-${view.why}`} role={view.why === "failed" ? "alert" : "status"}>
      <Icon name={EMPTY_ICONS[view.why]} className="empty-icon" />
      <div className="empty-body">
        <p className="empty-text">{view.text}</p>
        {view.detail !== undefined && <p className="empty-detail">{view.detail}</p>}
      </div>
      {action !== null && (
        <button type="button" className="button primary" onClick={press}>
          {action.label}
        </button>
      )}
    </div>
  );
}
