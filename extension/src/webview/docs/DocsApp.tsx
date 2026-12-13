import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  LABELS,
  READ_ONLY_REASON,
  STALE,
  changeCount,
  changesOf,
  counterText,
  descriptionOverLimit,
  describedCount,
  isSaveKey,
  openTitle,
  saveLabel,
  saveProblem,
  saveTitle,
  shareView,
  willBeWritten,
  withSaved,
  type DocsHostMessage,
  type DocsNoticeWhy,
  type DocsView,
  type DocsWebviewMessage,
  type SaveRequest,
  type SavedDrafts,
} from "../../docsText";
import type { DocNeighbour } from "../../generated/DocNeighbour";
import type { ModelDocs } from "../../generated/ModelDocs";
import { Icon, type IconName } from "../modified/icons";
import { ColumnsSection, Field, useDraft, useRevision } from "./Columns";
import { Drafts, MODEL_KEY } from "./drafts";

/** What the app needs of VS Code. The app never reaches for the API itself, so that a test can draw it. */
export interface DocsHost {
  post(message: DocsWebviewMessage): void;
  subscribe(handler: (message: DocsHostMessage) => void): () => void;
  loadDrafts(): SavedDrafts | undefined;
  saveDrafts(saved: SavedDrafts): void;
}

/** The answer to the last save, as a line above the table. */
export interface Status {
  ok: boolean;
  text: string;
}

const isMac = (): boolean => typeof navigator !== "undefined" && /Mac/.test(navigator.platform);

export function DocsApp({ host }: { host: DocsHost }) {
  const [view, setView] = useState<DocsView | null>(null);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState<Status | null>(null);
  const [written, setWritten] = useState(0);
  const drafts = useMemo(() => new Drafts(host.loadDrafts(), (saved) => host.saveDrafts(saved)), [host]);
  /** The save that was posted and has not been answered. */
  const sent = useRef<SaveRequest | null>(null);
  /** A save the host wrote: its drafts go once the tab shows what was written. */
  const settled = useRef<SaveRequest | null>(null);

  useEffect(() => {
    const stop = host.subscribe((message) => {
      if (message.type === "view") {
        setView((previous) => shareView(previous, message.view));
        return;
      }
      const request = sent.current;
      if (request === null || request.node !== message.node) return;
      sent.current = null;
      setSaving(false);
      setStatus({ ok: message.ok, text: message.message });
      if (!message.ok) return;
      // The tab shows the descriptions as written until the host's own view arrives, so nothing flickers back to the old text.
      settled.current = request;
      setView((previous) => (previous?.kind === "docs" && previous.docs.node === request.node ? { kind: "docs", docs: withSaved(previous.docs, request) } : previous));
      setWritten((times) => times + 1);
    });
    host.post({ type: "ready" });
    return stop;
  }, [host]);

  useEffect(() => {
    const request = settled.current;
    if (request === null) return;
    settled.current = null;
    drafts.dropSent(request);
  }, [written, drafts]);

  // Typing clears the line that says how the last save went.
  useEffect(() => {
    return drafts.subscribeEdits(() => setStatus(null));
  }, [drafts]);

  const save = useCallback(() => {
    if (saving || view?.kind !== "docs") return;
    const request = changesOf(view.docs, drafts.draftOf(view.docs.node));
    if (request === null || saveProblem(request) !== null) return;
    sent.current = request;
    setSaving(true);
    setStatus(null);
    host.post({ type: "save", ...request });
  }, [host, drafts, saving, view]);

  const discard = useCallback(() => {
    if (view?.kind !== "docs") return;
    drafts.discard(view.docs.node);
    setStatus(null);
  }, [drafts, view]);

  return <DocsScreen view={view} drafts={drafts} saving={saving} status={status} mac={isMac()} post={host.post} onSave={save} onDiscard={discard} />;
}

export interface ScreenProps {
  view: DocsView | null;
  drafts: Drafts;
  saving: boolean;
  status: Status | null;
  mac: boolean;
  post(message: DocsWebviewMessage): void;
  onSave(): void;
  onDiscard(): void;
}

/** What the tab draws for a view: the model, or the one sentence that says why there is none. */
export function DocsScreen({ view, drafts, saving, status, mac, post, onSave, onDiscard }: ScreenProps) {
  if (view === null) return <Skeleton />;
  return (
    <div
      className="docs"
      onKeyDown={(event) => {
        if (view.kind === "docs" && isSaveKey(event, mac)) {
          event.preventDefault();
          onSave();
        }
      }}
    >
      <div className={view.kind === "notice" && view.why === "indexing" ? "load on" : "load"} aria-hidden="true" />
      {view.kind === "docs" ? (
        <Model docs={view.docs} drafts={drafts} saving={saving} status={status} mac={mac} post={post} onSave={onSave} onDiscard={onDiscard} />
      ) : (
        <Empty view={view} post={post} />
      )}
    </div>
  );
}

/** The first look, before the host has answered: the shape of the tab, not a blank panel. */
function Skeleton() {
  return (
    <div className="docs" aria-busy="true" aria-label={LABELS.loading}>
      <div className="load on" aria-hidden="true" />
      <div className="top">
        <span className="bone" style={{ width: 160 }} />
      </div>
      <div className="skeleton-rows" aria-hidden="true">
        {[0, 1, 2, 3].map((index) => (
          <div key={index} className="skeleton-row">
            <span className="bone" style={{ width: 96 }} />
            <span className="bone" style={{ width: 64 }} />
            <span className="bone grow" />
          </div>
        ))}
      </div>
    </div>
  );
}

interface ModelProps {
  docs: ModelDocs;
  drafts: Drafts;
  saving: boolean;
  status: Status | null;
  mac: boolean;
  post(message: DocsWebviewMessage): void;
  onSave(): void;
  onDiscard(): void;
}

function Model({ docs, drafts, saving, status, mac, post, onSave, onDiscard }: ModelProps) {
  const editable = docs.notEditable === null;
  return (
    <>
      <div className="top">
        <div className="identity">
          <h2 className="model-name">
            <button type="button" className="link-btn" title={LABELS.openModel} onClick={() => post({ type: "open", uri: docs.uri })}>
              {docs.name}
            </button>
          </h2>
          <span className="pill" title={LABELS.kind}>
            {docs.kind}
          </span>
          <span className="pill" title={LABELS.materialization}>
            {docs.materialization}
          </span>
          {docs.tags.map((tag, at) => (
            <span key={`${at}:${tag}`} className="pill pill-tag" title={LABELS.tag}>
              {tag}
            </span>
          ))}
          {docs.entry !== null && (
            <button type="button" className="link-btn file-link" title={LABELS.openEntry} onClick={() => post({ type: "open", uri: docs.entry!.uri })}>
              {docs.writesTo}
            </button>
          )}
        </div>
        <Summary docs={docs} drafts={drafts} saving={saving} mac={mac} onSave={onSave} onDiscard={onDiscard} />
      </div>
      {/* Above what scrolls: how a save went is said where it is seen, also from a row far down. */}
      <div className="live" aria-live="polite">
        {status !== null && <Banner icon={status.ok ? "circleCheck" : "error"} tone={status.ok ? "ok" : "error"} text={status.text} role={status.ok ? "status" : "alert"} />}
      </div>
      <div className="scroll">
        {docs.stale && <Banner icon="warning" text={STALE} />}
        {docs.notEditable !== null && <Banner icon="warning" text={docs.notEditable} />}
        {docs.entry === null && editable && <Banner icon="info" text={willBeWritten(docs.writesTo, docs.createsFile)} />}
        <div className="layout">
          <div className="main">
            <DescriptionSection docs={docs} drafts={drafts} />
            <ColumnsSection key={docs.node} docs={docs} drafts={drafts} />
          </div>
          <aside className="links">
            <Neighbours title={LABELS.dependsOn} items={docs.parents} post={post} />
            <Neighbours title={LABELS.usedBy} items={docs.children} post={post} />
            {docs.tests.length > 0 && (
              <section className="links-block" aria-label={LABELS.tests}>
                <h3 className="section-title">{LABELS.tests}</h3>
                <div className="tests">
                  {docs.tests.map((test, at) => (
                    <span key={`${at}:${test}`} className="pill pill-test">
                      {test}
                    </span>
                  ))}
                </div>
              </section>
            )}
          </aside>
        </div>
      </div>
    </>
  );
}

/** The counter, and, once something changed, *Discard* and *Save N descriptions*. Listens to every edit; the rows do not. */
function Summary({ docs, drafts, saving, mac, onSave, onDiscard }: { docs: ModelDocs; drafts: Drafts; saving: boolean; mac: boolean; onSave(): void; onDiscard(): void }) {
  useRevision(drafts);
  const draft = drafts.draftOf(docs.node);
  const request = changesOf(docs, draft);
  const { described, total } = describedCount(docs, draft.columns);
  const changes = request === null ? 0 : changeCount(request);
  const problem = request === null ? null : saveProblem(request);
  return (
    <div className="summary">
      <span className="counter">{counterText(described, total)}</span>
      {changes > 0 && (
        <>
          {problem !== null && (
            <span className="problem" role="alert">
              {problem}
            </span>
          )}
          <button type="button" className="button" disabled={saving} onClick={onDiscard}>
            {LABELS.discard}
          </button>
          <button
            type="button"
            className="button primary"
            disabled={saving || problem !== null}
            title={saveTitle(mac)}
            aria-keyshortcuts={mac ? "Meta+Enter" : "Control+Enter"}
            onClick={onSave}
          >
            {saving ? LABELS.saving : saveLabel(changes)}
          </button>
        </>
      )}
    </div>
  );
}

function DescriptionSection({ docs, drafts }: { docs: ModelDocs; drafts: Drafts }) {
  const heading = useId();
  const draft = useDraft(drafts, docs.node, MODEL_KEY);
  const onChange = useCallback((text: string) => drafts.edit(docs.node, MODEL_KEY, text, docs.description), [drafts, docs.node, docs.description]);
  return (
    <section aria-labelledby={heading} className="description">
      <h3 id={heading} className="section-title">
        {LABELS.description}
      </h3>
      <Field
        large
        value={draft ?? docs.description}
        label={LABELS.modelDescription}
        placeholder={LABELS.modelPlaceholder}
        readOnly={docs.descriptionReadOnly || docs.notEditable !== null}
        reason={docs.descriptionReadOnly ? READ_ONLY_REASON : null}
        overLimit={draft !== undefined && descriptionOverLimit(draft)}
        onChange={onChange}
      />
    </section>
  );
}

const NEIGHBOUR_ICONS: Record<string, IconName> = { model: "model", source: "source", seed: "seed", snapshot: "snapshot" };

function Neighbours({ title, items, post }: { title: string; items: DocNeighbour[]; post(message: DocsWebviewMessage): void }) {
  const heading = useId();
  return (
    <section aria-labelledby={heading} className="links-block">
      <h3 id={heading} className="section-title">
        {title} <span className="count-badge">{items.length}</span>
      </h3>
      {items.length === 0 ? (
        <p className="none">{LABELS.none}</p>
      ) : (
        <ul className="plain">
          {items.map((item) => {
            const uri = item.uri;
            const content = (
              <>
                <Icon name={NEIGHBOUR_ICONS[item.kind] ?? "model"} />
                <span className="neighbour-name">{item.name}</span>
                <span className="visually-hidden"> ({item.kind})</span>
              </>
            );
            return (
              <li key={`${item.kind}:${item.name}`}>
                {uri === null ? (
                  <span className="neighbour">
                    {content}
                  </span>
                ) : (
                  <button type="button" className="neighbour link-btn" title={openTitle(uri)} onClick={() => post({ type: "open", uri })}>
                    {content}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

function Banner({ icon, text, tone = "note", role = "note" }: { icon: IconName; text: string; tone?: "note" | "ok" | "error"; role?: "note" | "status" | "alert" }) {
  return (
    <div className={`banner banner-${tone}`} role={role}>
      <Icon name={icon} />
      <span>{text}</span>
    </div>
  );
}

const EMPTY_ICONS: Record<DocsNoticeWhy, IconName> = {
  noProject: "folder",
  noEditor: "open",
  notAModel: "info",
  notAnEntry: "info",
  scratch: "edit",
  indexing: "clock",
  serverDown: "error",
  failed: "error",
};

/** A state without a model: one icon, one sentence, and at most one thing to do next. */
function Empty({ view, post }: { view: Extract<DocsView, { kind: "notice" }>; post(message: DocsWebviewMessage): void }) {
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
