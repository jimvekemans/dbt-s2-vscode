import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import {
  CHOOSE_STATE_FOLDER,
  EMPTY_ACTIONS,
  MODE_HINTS,
  MODE_LABELS,
  MODIFIED_MODES,
  MODIFIED_VERBS,
  NOTHING_HINT,
  NOTHING_TO_BUILD,
  SCOPE_CHOICES,
  SCOPE_HINTS,
  STALE_NOTE,
  TIPS,
  compactSince,
  fileParts,
  manifestOlderThanSince,
  reasonParts,
  reasonTone,
  readOutcome,
  runLabel,
  scopeLabel,
  stateText,
  summaryText,
  tokenizeCommand,
  verbLabel,
  type CommandPreview,
  type ModifiedBody,
  type ModifiedView,
  type NoticeWhy,
  type RowView,
} from "../../modifiedText";
import { Icon, type IconName } from "./icons";
import { onHostMessage, vscode } from "./api";

const post = vscode.postMessage.bind(vscode);

/** A clock that ticks every half minute, so `12 min ago` does not stand still. */
function useNow(): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

export function ModifiedApp() {
  const [view, setView] = useState<ModifiedView | null>(null);
  const now = useNow();
  useEffect(() => onHostMessage((message) => setView(message.view)), []);
  useEffect(() => post({ type: "ready" }), []);
  if (!view) return <Skeleton />;
  const body = view.body;
  // Without a project, a repository or a readable one there is nothing to choose: the notice is the whole tab.
  const bare = body.kind === "notice" && (body.why === "noProject" || body.why === "noGit" || body.why === "failed");
  const working = view.loading || (body.kind === "notice" && body.why === "indexing");
  return (
    <div className="modified" aria-busy={view.loading}>
      <div className={working ? "load on" : "load"} aria-hidden="true" />
      <div className="scroll">
        {!bare && <Toolbar view={view} body={body} now={now} />}
        {body.kind === "result" && <Refusal view={view} />}
        {body.kind === "result" && view.drawer && <Drawer view={view} />}
        {body.kind === "result" ? <Result view={view} body={body} /> : <Empty body={body} view={view} />}
      </div>
    </div>
  );
}

/** The first look, before the host has answered: the shape of the tab, not a blank panel. */
function Skeleton() {
  return (
    <div className="modified" aria-busy="true" aria-label="Loading">
      <div className="load on" aria-hidden="true" />
      <div className="scroll">
        <div className="bar">
          <span className="bone" style={{ width: 180 }} />
          <span className="bone" style={{ width: 150 }} />
        </div>
        <div className="skeleton-rows" aria-hidden="true">
          {[0, 1, 2, 3].map((index) => (
            <div key={index} className="skeleton-row">
              <span className="bone" style={{ width: 56 }} />
              <span className="bone" style={{ width: `${110 + index * 18}px` }} />
              <span className="bone grow" />
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

function IconButton({ icon, label, title, pressed, onClick }: { icon: IconName; label: string; title?: string; pressed?: boolean; onClick(): void }) {
  return (
    <button type="button" className="icon-btn" aria-label={label} title={title ?? label} aria-pressed={pressed} onClick={onClick}>
      <Icon name={icon} />
    </button>
  );
}

/** One row of controls: what to compare with, what to run and how, and where the manifest is. */
function Toolbar({ view, body, now }: { view: ModifiedView; body: ModifiedBody; now: number }) {
  const hasSince = view.since.length > 0;
  const result = body.kind === "result" ? body : null;
  const older = manifestOlderThanSince(view);
  const warn = result !== null && (!view.state.hasManifest || older);
  const texts = compactSince(view.since, now);
  const chosen = view.since.find((option) => option.id === view.sinceId);
  const extra = result?.inChain.length ?? 0;
  const text = stateText(view.state, now);
  const tip = [`${TIPS.state}: ${view.state.path}`, view.state.manifest, older ? STALE_NOTE : ""].filter(Boolean).join("\n");
  const refused = view.preview?.refusal != null;
  return (
    <div className="bar" role="toolbar" aria-label="Modified">
      <label className="since">
        <span className="field-label">Since</span>
        <select value={view.sinceId ?? ""} disabled={!hasSince} aria-label={TIPS.since} title={chosen?.label ?? TIPS.since} onChange={(event) => post({ type: "since", id: event.target.value })}>
          {!hasSince && <option value="">No checkpoint</option>}
          {view.since.map((option, at) => (
            <option key={option.id} value={option.id} title={option.label}>
              {texts[at]}
            </option>
          ))}
        </select>
      </label>
      {result && (
        <>
          <Group label={TIPS.mode}>
            <Segmented
              label={TIPS.mode}
              value={view.mode}
              options={MODIFIED_MODES.map((mode) => ({ value: mode, text: MODE_LABELS[mode], hint: MODE_HINTS[mode] }))}
              onChange={(mode) => post({ type: "mode", mode })}
            />
          </Group>
          <Group label={TIPS.scope}>
            <Segmented
              label={TIPS.scope}
              value={view.scope}
              options={SCOPE_CHOICES.map((scope) => ({ value: scope, text: scopeLabel(scope, extra), hint: SCOPE_HINTS[scope] }))}
              onChange={(scope) => post({ type: "scope", scope })}
            />
          </Group>
          <div className="split">
            <button
              type="button"
              className="button primary split-main"
              disabled={view.loading || view.preview === null || refused || (view.scope === "modified" && view.count === 0)}
              onClick={() => post({ type: view.scope === "chain" ? "runChain" : "runAll" })}
            >
              {runLabel(view.verb, view.scope, view.count)}
            </button>
            <span className="split-caret button primary">
              <select value={view.verb} aria-label={TIPS.verb} title={TIPS.verb} onChange={(event) => post({ type: "verb", verb: event.target.value as ModifiedView["verb"] })}>
                {MODIFIED_VERBS.map((verb) => (
                  <option key={verb} value={verb}>
                    {verbLabel(verb)}
                  </option>
                ))}
              </select>
              <Icon name="chevron" className="caret" />
            </span>
          </div>
        </>
      )}
      <div className="bar-end">
        <span className={warn ? "manifest warn" : "manifest"} title={tip}>
          {warn && <Icon name="warning" />}
          <span className="state-path">{text.split(" · ")[0]}</span>
          <span className="state-age">· {text.split(" · ")[1]}</span>
        </span>
        <IconButton icon="edit" label={TIPS.chooseState} onClick={() => post({ type: "changeState" })} />
        {result && (
          <IconButton
            icon="terminal"
            label={view.drawer ? TIPS.commandHide : TIPS.command}
            pressed={view.drawer}
            onClick={() => post({ type: "drawer", open: !view.drawer })}
          />
        )}
      </div>
    </div>
  );
}

function Group({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="group-field">
      <span className="field-label">{label}</span>
      {children}
    </div>
  );
}

function Segmented<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: { value: T; text: string; hint: string }[]; onChange(value: T): void }) {
  const group = useRef<HTMLDivElement>(null);
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const at = options.findIndex((option) => option.value === value);
    const next = (at + step + options.length) % options.length;
    onChange(options[next].value);
    group.current?.querySelectorAll<HTMLButtonElement>("button")[next]?.focus();
  };
  return (
    <div className="modes" role="radiogroup" aria-label={label} ref={group} onKeyDown={move}>
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          tabIndex={option.value === value ? 0 : -1}
          className={option.value === value ? "seg on" : "seg"}
          title={option.hint}
          onClick={() => onChange(option.value)}
        >
          {option.text}
        </button>
      ))}
    </div>
  );
}

/** Why there is nothing to run, in one calm line under the toolbar: the drawer need not be open for it. */
function Refusal({ view }: { view: ModifiedView }) {
  const reason = view.preview?.refusal;
  if (reason == null) return null;
  return (
    <div className="refusal" role="note">
      <Icon name="info" />
      <span>
        {reason}
        {!view.state.hasManifest && (
          <>
            {" "}
            <button type="button" className="link" onClick={() => post({ type: "changeState" })}>
              {CHOOSE_STATE_FOLDER}
            </button>
          </>
        )}
      </span>
    </div>
  );
}

/** The command that the primary button runs: one block, monochrome, numbered when there are two lines. */
function Drawer({ view }: { view: ModifiedView }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  const preview: CommandPreview | null = view.preview;
  if (preview === null) return <div className="drawer idle">{NOTHING_TO_BUILD}</div>;
  if (preview.refusal !== null) return null;
  const numbered = preview.lines.length > 1;
  return (
    <div className="drawer">
      <div className="code-lines">
        {preview.lines.map((line, index) => (
          <div key={`${index}:${line}`} className="code-line">
            {numbered && (
              <span className="step" aria-hidden="true">
                {index + 1}
              </span>
            )}
            <code>
              {tokenizeCommand(line).map((token, at) => (
                <span key={at} className={`tok-${token.role}`}>
                  {breakable(token.text)}
                </span>
              ))}
            </code>
          </div>
        ))}
      </div>
      <button
        type="button"
        className="icon-btn copy"
        aria-label={TIPS.copy}
        title={copied ? TIPS.copied : TIPS.copy}
        onClick={() => {
          post({ type: "copy" });
          setCopied(true);
        }}
      >
        <Icon name={copied ? "check" : "copy"} />
      </button>
      <span className="visually-hidden" aria-live="polite">
        {copied ? TIPS.copied : ""}
      </span>
    </div>
  );
}

/** A selector can be long: it may break after a comma, and only then in the middle of a word. */
function breakable(text: string): ReactNode {
  const parts = text.split(",");
  return parts.map((part, at) => (
    <span key={at}>
      {part}
      {at < parts.length - 1 && (
        <>
          ,<wbr />
        </>
      )}
    </span>
  ));
}

function open(event: { preventDefault(): void }, file: string) {
  event.preventDefault();
  post({ type: "open", file });
}

function Result({ view, body }: { view: ModifiedView; body: Extract<ModifiedBody, { kind: "result" }> }) {
  return (
    <div className="found">
      <div className="summary">{summaryText(body.rows.length, view.count)}</div>
      <Rows rows={body.rows} verb={view.verb} busy={view.loading} />
      {body.inChain.length > 0 && (
        <Group2 title="Also in the chain" count={body.inChain.length}>
          <Rows rows={body.inChain} verb={view.verb} plain />
        </Group2>
      )}
      {body.notes.length > 0 && (
        <Group2 title="Notes" count={body.notes.length} open>
          <ul className="plain">
            {body.notes.map((note, index) => (
              <li key={`${index}:${note.file}`}>
                <FileLink file={note.file} /> <span className="muted">{note.text}</span>
              </li>
            ))}
          </ul>
        </Group2>
      )}
      {body.otherFiles.length > 0 && (
        <Group2 title="Other changed files" count={body.otherFiles.length}>
          <ul className="plain">
            {body.otherFiles.map((file) => (
              <li key={file}>
                <FileLink file={file} />
              </li>
            ))}
          </ul>
        </Group2>
      )}
    </div>
  );
}

function Group2({ title, count, open = false, children }: { title: string; count: number; open?: boolean; children: ReactNode }) {
  return (
    <details className="group" open={open}>
      <summary>
        <Icon name="chevron" className="twisty" />
        <span>{title}</span>
        <span className="count-badge">{count}</span>
      </summary>
      <div className="group-body">{children}</div>
    </details>
  );
}

function FileLink({ file, tabIndex }: { file: string; tabIndex?: number }) {
  const { dir, base } = fileParts(file);
  return (
    <a href="#" className="file" title={file} tabIndex={tabIndex} onClick={(event) => open(event, file)}>
      <span className="dir">{dir}</span>
      <span className="base">{base}</span>
    </a>
  );
}

/** About how wide the pills of a row are: the column of reasons is as wide as the widest, and no wider. */
function whyWidth(rows: readonly RowView[]): number {
  const widest = rows.reduce((most, row) => {
    const width = row.reasons.reduce((sum, reason) => {
      const { word, name } = reasonParts(reason);
      return sum + (word.length + (name ? name.length + 1 : 0)) * 6.4 + 16 + 4;
    }, 0);
    return Math.max(most, width);
  }, 0);
  return Math.min(Math.max(Math.ceil(widest), 56), 280);
}

/** A grid with the roles of a table: its columns line up from the one template, and it can reflow when narrow. */
function Rows({ rows, verb, plain = false, busy = false }: { rows: RowView[]; verb: ModifiedView["verb"]; plain?: boolean; busy?: boolean }) {
  const [active, setActive] = useState(0);
  const table = useRef<HTMLDivElement>(null);
  if (rows.length === 0) return null;
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(table.current?.querySelectorAll<HTMLElement>("[data-row]") ?? []);
    const at = items.indexOf(document.activeElement?.closest<HTMLElement>("[data-row]") ?? document.body);
    let to = at;
    if (event.key === "ArrowDown") to = Math.min(items.length - 1, at + 1);
    else if (event.key === "ArrowUp") to = Math.max(0, at - 1);
    else if (event.key === "Home") to = 0;
    else if (event.key === "End") to = items.length - 1;
    else return;
    if (at < 0) return;
    event.preventDefault();
    items[to]?.focus();
  };
  const style = { "--why": `${whyWidth(rows)}px` } as React.CSSProperties;
  return (
    <div className={plain ? "rows plain-rows" : "rows"} role="table" aria-label={plain ? "Nodes in the chain" : "Modified nodes"} ref={table} onKeyDown={move} style={style}>
      <div className="head" role="row">
        <span role="columnheader" className="c-kind">
          Kind
        </span>
        <span role="columnheader" className="c-name">
          Name
        </span>
        <span role="columnheader" className="c-why">
          Why
        </span>
        <span role="columnheader" className="c-file">
          File
        </span>
        <span role="columnheader" className="c-last">
          {plain ? "" : "Last run"}
        </span>
        <span role="columnheader" className="c-run">
          <span className="visually-hidden">Run</span>
        </span>
      </div>
      {rows.map((row, index) => {
        const here = index === active;
        const outcome = readOutcome(row.outcome);
        const skipped = !row.buildable;
        return (
          <div
            key={`${row.kind}:${row.name}:${row.file}`}
            role="row"
            className={skipped ? "row skip" : "row"}
            data-row=""
            tabIndex={here ? 0 : -1}
            onFocus={() => setActive(index)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && event.target === event.currentTarget) post({ type: "open", file: row.file });
            }}
          >
            <span role="cell" className="c-kind kind">
              <Icon name={row.kind} />
              <span>{row.kind}</span>
            </span>
            <span role="cell" className="c-name name" title={row.name}>
              {row.name}
            </span>
            <span role="cell" className="c-why">
              {row.reasons.map((reason, at) => {
                const { word, name } = reasonParts(reason);
                return (
                  <span key={`${at}:${reason}`} className={`pill pill-${reasonTone(reason)}`}>
                    {word}
                    {name && <span className="pill-name">{name}</span>}
                  </span>
                );
              })}
            </span>
            <span role="cell" className="c-file">
              <FileLink file={row.file} tabIndex={here ? 0 : -1} />
            </span>
            <span role="cell" className="c-last">
              {!plain && skipped && <span className="not-built">not built</span>}
              {!plain && !skipped && outcome && (
                <span className="last" title={outcome.stale ? `${outcome.full}: the file was saved since` : outcome.full}>
                  <span className={`dot dot-${outcome.tone}${outcome.stale ? " old" : ""}`} aria-hidden="true" />
                  <span>{outcome.word}</span>
                  {outcome.time && <span className="time">{outcome.time}</span>}
                </span>
              )}
              {!plain && !skipped && !outcome && (
                <span className="muted" title="Not run yet" aria-label="Not run yet">
                  &mdash;
                </span>
              )}
            </span>
            <span role="cell" className="c-run">
              {!plain && row.buildable && (
                <button
                  type="button"
                  className="icon-btn run-one"
                  disabled={busy}
                  tabIndex={here ? 0 : -1}
                  onClick={() => post({ type: "runOne", name: row.name })}
                  title={[`${verbLabel(verb)} ${row.name} only`, ...(row.command ?? [])].join("\n")}
                  aria-label={`${verbLabel(verb)} ${row.name} only`}
                >
                  <Icon name="play" className="filled" />
                </button>
              )}
            </span>
          </div>
        );
      })}
    </div>
  );
}

const EMPTY_ICONS: Record<NoticeWhy, IconName> = {
  noProject: "folder",
  noGit: "branch",
  noCheckpoint: "flag",
  indexing: "clock",
  nothing: "circleCheck",
  failed: "error",
};

/** A state without rows: one icon, one sentence, and the one thing to do next. */
function Empty({ body, view }: { body: Extract<ModifiedBody, { kind: "notice" }>; view: ModifiedView }) {
  const why = body.why ?? "nothing";
  let action: { label: string; run(): void } | null = null;
  if (why === "noProject") action = { label: EMPTY_ACTIONS.noProject, run: () => post({ type: "go", to: "folder" }) };
  else if (why === "noGit") action = { label: EMPTY_ACTIONS.noGit, run: () => post({ type: "go", to: "scm" }) };
  else if (why === "noCheckpoint") action = { label: EMPTY_ACTIONS.noCheckpoint, run: () => post({ type: "create" }) };
  else if (why === "nothing") action = { label: EMPTY_ACTIONS.nothing, run: () => post({ type: "refresh" }) };
  else if (why === "failed") action = { label: EMPTY_ACTIONS.failed, run: () => post({ type: "refresh" }) };
  return (
    <div className={`empty tone-${why}`} role={why === "failed" ? "alert" : "status"}>
      <Icon name={EMPTY_ICONS[why]} className="empty-icon" />
      <div className="empty-body">
        <p className="empty-text">{body.text}</p>
        {body.detail && <p className="empty-detail">{body.detail}</p>}
        {why === "nothing" && <p className="empty-detail">{NOTHING_HINT}</p>}
      </div>
      {action && (
        <button type="button" className="button primary" disabled={view.loading} onClick={action.run}>
          {action.label}
        </button>
      )}
    </div>
  );
}

