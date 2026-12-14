import { memo, useCallback, useDeferredValue, useId, useMemo, useState, useSyncExternalStore } from "react";
import {
  LABELS,
  NO_COLUMNS,
  OVER_LIMIT_ROW,
  READ_ONLY_REASON,
  STATE_HINTS,
  STATE_LABELS,
  WIDE_COLUMNS,
  cleanDescription,
  columnLabel,
  columnsLabel,
  descriptionOverLimit,
  filterCountText,
  rowsFor,
  stateTone,
  visibleColumns,
} from "../../docsText";
import type { DocColumn } from "../../generated/DocColumn";
import type { ModelDocs } from "../../generated/ModelDocs";
import { columnKey, type Drafts } from "./drafts";

/** The text typed in a field, or undefined when it holds what the model has: the field is drawn again when its own text changes, and for no other. */
export function useDraft(drafts: Drafts, node: string, key: string): string | undefined {
  const subscribe = useCallback((listener: () => void) => drafts.subscribe(node, key, listener), [drafts, node, key]);
  const read = useCallback(() => drafts.getText(node, key), [drafts, node, key]);
  return useSyncExternalStore(subscribe, read, read);
}

/** A number that changes with every edit: for what shows the totals. */
export function useRevision(drafts: Drafts): number {
  return useSyncExternalStore(drafts.subscribeAll, drafts.revision, drafts.revision);
}

function autosize(field: HTMLTextAreaElement): void {
  field.style.height = "auto";
  field.style.height = `${field.scrollHeight + 2}px`;
}

export interface FieldProps {
  value: string;
  label: string;
  placeholder: string;
  readOnly: boolean;
  /** Why it cannot be edited here, under the field. */
  reason?: string | null;
  overLimit: boolean;
  large?: boolean;
  onChange(text: string): void;
}

/** A description, edited in place. Its text is plain text: the project's words are never read as markup. */
export function Field({ value, label, placeholder, readOnly, reason = null, overLimit, large = false, onChange }: FieldProps) {
  const note = useId();
  const described = reason !== null || overLimit;
  return (
    <div className={large ? "field-box large" : "field-box"}>
      <textarea
        className="field"
        value={value}
        rows={rowsFor(value)}
        readOnly={readOnly}
        aria-label={label}
        aria-invalid={overLimit || undefined}
        aria-describedby={described ? note : undefined}
        placeholder={readOnly ? undefined : placeholder}
        spellCheck={false}
        onChange={(event) => {
          onChange(event.target.value);
          autosize(event.target);
        }}
        onFocus={(event) => autosize(event.target)}
      />
      {reason !== null && (
        <p id={note} className="field-note">
          {reason}
        </p>
      )}
      {reason === null && overLimit && (
        <p id={note} className="field-note field-error" role="alert">
          {OVER_LIMIT_ROW}
        </p>
      )}
    </div>
  );
}

interface RowProps {
  node: string;
  column: DocColumn;
  editable: boolean;
  drafts: Drafts;
}

/** One column. Drawn again only when its column, or its own draft, changes: a keystroke elsewhere does not touch it. */
const Row = memo(function Row({ node, column, editable, drafts }: RowProps) {
  const key = columnKey(column.name);
  const draft = useDraft(drafts, node, key);
  const edited = draft !== undefined && cleanDescription(draft) !== cleanDescription(column.description);
  const onChange = useCallback((text: string) => drafts.edit(node, key, text, column.description), [drafts, node, key, column.description]);
  const readOnly = column.readOnly || !editable;
  return (
    <div role="row" className={edited ? "row edited" : "row"} data-edited={edited ? "true" : undefined}>
      <span role="cell" className="c-name name" title={column.name}>
        {column.name}
      </span>
      <span role="cell" className="c-type type" title={column.dataType ?? undefined}>
        {column.dataType ?? (
          <>
            <span aria-hidden="true">&mdash;</span>
            <span className="visually-hidden">{LABELS.typeUnknown}</span>
          </>
        )}
      </span>
      <span role="cell" className="c-desc">
        <Field
          value={draft ?? column.description}
          label={columnLabel(column.name)}
          placeholder={LABELS.columnPlaceholder}
          readOnly={readOnly}
          reason={column.readOnly ? READ_ONLY_REASON : null}
          overLimit={draft !== undefined && descriptionOverLimit(draft)}
          onChange={onChange}
        />
      </span>
      <span role="cell" className="c-state">
        <span className={`pill pill-${stateTone(column.state)}`} title={STATE_HINTS[column.state]}>
          {STATE_LABELS[column.state]}
        </span>
        {edited && <span className="edited-mark">{LABELS.edited}</span>}
      </span>
      <span role="cell" className="c-tests">
        {column.tests.map((test, at) => (
          <span key={`${at}:${test}`} className="pill pill-test">
            {test}
          </span>
        ))}
      </span>
    </div>
  );
});

/** The table of columns, with a filter once the model is wide. */
export const ColumnsSection = memo(function ColumnsSection({ docs, drafts }: { docs: ModelDocs; drafts: Drafts }) {
  const heading = useId();
  const [text, setText] = useState("");
  const [notDescribedOnly, setNotDescribedOnly] = useState(false);
  const deferred = useDeferredValue(text);
  const wide = docs.columns.length > WIDE_COLUMNS;
  const shown = useMemo(
    () => visibleColumns(docs.columns, { text: wide ? deferred : "", notDescribedOnly: wide && notDescribedOnly }),
    [docs.columns, wide, deferred, notDescribedOnly],
  );
  const filtering = wide && (text.trim() !== "" || notDescribedOnly);
  const editable = docs.notEditable === null;
  if (docs.columns.length === 0) {
    return (
      <section aria-labelledby={heading} className="columns">
        <h3 id={heading} className="section-title">
          {LABELS.columns}
        </h3>
        <p className="none">{NO_COLUMNS}</p>
      </section>
    );
  }
  return (
    <section aria-labelledby={heading} className="columns">
      <div className="section-bar">
        <h3 id={heading} className="section-title">
          {LABELS.columns}
        </h3>
        {wide && (
          <>
            <input
              type="search"
              className="filter"
              aria-label={LABELS.filter}
              placeholder={LABELS.filter}
              value={text}
              onChange={(event) => setText(event.target.value)}
            />
            <button type="button" className={notDescribedOnly ? "chip on" : "chip"} aria-pressed={notDescribedOnly} onClick={() => setNotDescribedOnly((on) => !on)}>
              {LABELS.notDescribedOnly}
            </button>
            <span className="muted filter-count" aria-live="polite">
              {filtering ? filterCountText(shown.length, docs.columns.length) : ""}
            </span>
          </>
        )}
      </div>
      {shown.length === 0 ? (
        <div className="no-match" role="status">
          <p>{LABELS.noMatch}</p>
          <button
            type="button"
            className="button"
            onClick={() => {
              setText("");
              setNotDescribedOnly(false);
            }}
          >
            {LABELS.clearFilter}
          </button>
        </div>
      ) : (
        <div className="rows" role="table" aria-label={columnsLabel(docs.name)} aria-rowcount={shown.length + 1}>
          <div className="rows-head" role="row">
            <span role="columnheader" className="c-name">
              {LABELS.headers.name}
            </span>
            <span role="columnheader" className="c-type">
              {LABELS.headers.type}
            </span>
            <span role="columnheader" className="c-desc">
              {LABELS.headers.description}
            </span>
            <span role="columnheader" className="c-state">
              {LABELS.headers.state}
            </span>
            <span role="columnheader" className="c-tests">
              {LABELS.headers.tests}
            </span>
          </div>
          {shown.map((column) => (
            <Row key={column.name} node={docs.node} column={column} editable={editable} drafts={drafts} />
          ))}
        </div>
      )}
    </section>
  );
});
