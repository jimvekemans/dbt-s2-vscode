// The Documentation tab: what the host and the webview tell each other, what a save sends, and the
// words on the tab. No `vscode` import: shared by both bundles, and unit-tested.

import type { ColumnDescription } from "./generated/ColumnDescription";
import type { DocColumn } from "./generated/DocColumn";
import type { DocColumnState } from "./generated/DocColumnState";
import type { ModelDocs } from "./generated/ModelDocs";

// Limits

/** One description, in bytes of UTF-8: the host refuses a bigger one, and the tab says so before it is sent. */
export const MAX_DESCRIPTION_BYTES = 8 * 1024;
/** The descriptions one save can carry. */
export const MAX_COLUMNS_PER_SAVE = 2000;
const MAX_NAME_LENGTH = 1024;
const MAX_URI_LENGTH = 4096;
/** From this many columns on the table has a filter. */
export const WIDE_COLUMNS = 12;

// What the host and the webview post

/** Why the tab shows a sentence instead of a model. */
export type DocsNoticeWhy = "noProject" | "noEditor" | "notAModel" | "notAnEntry" | "scratch" | "indexing" | "serverDown" | "failed";

/** What the one button of a state without rows asks: VS Code's own commands, or a look again. */
export type DocsGo = "folder" | "file" | "restart" | "convert";
const GO_TARGETS: readonly DocsGo[] = ["folder", "file", "restart", "convert"];

export interface DocsAction {
  label: string;
  to: DocsGo | "refresh";
}

export type DocsView =
  | { kind: "docs"; docs: ModelDocs }
  | { kind: "notice"; why: DocsNoticeWhy; text: string; detail?: string; action: DocsAction | null };

export type DocsHostMessage =
  | { type: "view"; view: DocsView }
  /** The answer to a save: `ok` says the edit was made (or there was nothing to write), and `message` is the sentence to show. */
  | { type: "saved"; node: string; ok: boolean; message: string };

/** What a save sends: only what changed. */
export interface SaveRequest {
  node: string;
  /** The model's description; left out when it did not change. */
  description?: string;
  columns: ColumnDescription[];
}

export type DocsWebviewMessage =
  | { type: "ready" }
  | { type: "refresh" }
  | ({ type: "save" } & SaveRequest)
  | { type: "open"; uri: string }
  | { type: "go"; to: DocsGo };

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

/** Control characters a description cannot hold: all but the line feed and the tab. */
const FORBIDDEN_IN_TEXT = /[\u0000-\u0008\u000b-\u001f\u007f]/;
const CONTROL = /[\u0000-\u001f\u007f]/;

export const byteLength = (text: string): number => new TextEncoder().encode(text).length;

/** A description is at most 8 KB and holds no control character but line feeds and tabs. */
function isDescription(value: unknown): value is string {
  // A UTF-16 unit is at least one byte: a text with more units than the limit has more bytes than it.
  return typeof value === "string" && value.length <= MAX_DESCRIPTION_BYTES && byteLength(value) <= MAX_DESCRIPTION_BYTES && !FORBIDDEN_IN_TEXT.test(value);
}

const isName = (value: unknown): value is string => typeof value === "string" && value !== "" && value.length <= MAX_NAME_LENGTH && !CONTROL.test(value);

/** Validates what the webview posts; anything else is dropped. */
export function parseDocsMessage(raw: unknown): DocsWebviewMessage | undefined {
  if (!isRecord(raw) || typeof raw.type !== "string") return undefined;
  switch (raw.type) {
    case "ready":
    case "refresh":
      return { type: raw.type };
    case "open":
      return typeof raw.uri === "string" && raw.uri !== "" && raw.uri.length <= MAX_URI_LENGTH ? { type: "open", uri: raw.uri } : undefined;
    case "go":
      return GO_TARGETS.includes(raw.to as DocsGo) ? { type: "go", to: raw.to as DocsGo } : undefined;
    case "save":
      return parseSave(raw);
    default:
      return undefined;
  }
}

function parseSave(raw: Record<string, unknown>): DocsWebviewMessage | undefined {
  if (!isName(raw.node)) return undefined;
  if (raw.description !== undefined && !isDescription(raw.description)) return undefined;
  if (!Array.isArray(raw.columns) || raw.columns.length > MAX_COLUMNS_PER_SAVE) return undefined;
  const columns: ColumnDescription[] = [];
  const seen = new Set<string>();
  for (const item of raw.columns as unknown[]) {
    // A name twice would make the server write one of the two: the webview keeps one text per column, so it never sends that.
    if (!isRecord(item) || !isName(item.name) || !isDescription(item.description) || seen.has(item.name)) return undefined;
    seen.add(item.name);
    columns.push({ name: item.name, description: item.description });
  }
  if (raw.description === undefined && columns.length === 0) return undefined;
  return raw.description === undefined ? { type: "save", node: raw.node, columns } : { type: "save", node: raw.node, description: raw.description, columns };
}

// The words of the tab

export const NO_PROJECT = "Open a dbt project to see the documentation of its models.";
export const NO_EDITOR = "Open a model, or the properties file of one, to see its documentation.";
export const NOT_A_MODEL = "This file is not a model. Open a model, or the properties file of one, to see its documentation.";
export const NOT_AN_ENTRY = "The cursor is not in the entry of a model. Put it in one to see its documentation.";
export const SCRATCH = "This SQL is not a model of the project, so there is nothing to document yet.";
export const INDEXING = "dbt S2 is still indexing the project. The documentation follows.";
export const SERVER_DOWN = "The dbt S2 server is not running.";
export const FAILED = "The documentation could not be read.";
export const NO_COLUMNS = "dbt S2 can read no column of this model. They appear here once the SQL compiles.";
export const STALE = "The columns are from the last analysis: the SQL has changed since.";
export const READ_ONLY_REASON = "Written with Jinja. Edit it in the properties file.";
export const SAVED = "Saved.";

/** What a state without rows offers as its one next step. */
export const EMPTY_ACTIONS = {
  folder: "Open Folder",
  file: "Go to File…",
  restart: "Restart Server",
  convert: "Convert to dbt Model",
  refresh: "Retry",
} as const;

export const LABELS = {
  region: "Documentation",
  description: "Description",
  modelDescription: "Model description",
  modelPlaceholder: "Describe this model",
  columnPlaceholder: "Add a description",
  columns: "Columns",
  dependsOn: "Depends on",
  usedBy: "Used by",
  tests: "Tests",
  kind: "Kind",
  materialization: "Materialization",
  tag: "Tag",
  none: "None",
  edited: "edited",
  openModel: "Open the model's file",
  openEntry: "Open the properties file",
  filter: "Filter columns",
  notDescribedOnly: "Not described only",
  noMatch: "No column matches.",
  clearFilter: "Clear filter",
  discard: "Discard",
  saving: "Saving…",
  loading: "Loading",
  typeUnknown: "unknown",
  headers: { name: "Column", type: "Type", description: "Description", state: "State", tests: "Tests" },
} as const;

export const STATE_LABELS: Record<DocColumnState, string> = {
  described: "described",
  listed: "listed",
  notInYaml: "not in YAML",
  notReturned: "no longer returned",
};

/** The tooltip of each state's pill. */
export const STATE_HINTS: Record<DocColumnState, string> = {
  described: "Listed in the properties file, with a description.",
  listed: "Listed in the properties file, without a description.",
  notInYaml: "The model returns it and the properties file does not list it. Saving a description adds it.",
  notReturned: "The properties file lists it and the model no longer returns it.",
};

export type StateTone = "ok" | "neutral" | "warn";

export const stateTone = (state: DocColumnState): StateTone => (state === "described" ? "ok" : state === "listed" ? "neutral" : "warn");

export function noticeView(why: DocsNoticeWhy, more: { detail?: string; canConvert?: boolean } = {}): DocsView {
  const act = (to: DocsAction["to"]): DocsAction => ({ label: EMPTY_ACTIONS[to], to });
  switch (why) {
    case "noProject":
      return { kind: "notice", why, text: NO_PROJECT, action: act("folder") };
    case "noEditor":
      return { kind: "notice", why, text: NO_EDITOR, action: act("file") };
    case "notAModel":
      return { kind: "notice", why, text: NOT_A_MODEL, action: act("file") };
    case "notAnEntry":
      return { kind: "notice", why, text: NOT_AN_ENTRY, action: null };
    case "scratch":
      return { kind: "notice", why, text: SCRATCH, action: more.canConvert ? act("convert") : null };
    case "indexing":
      return { kind: "notice", why, text: INDEXING, action: null };
    case "serverDown":
      return { kind: "notice", why, text: SERVER_DOWN, action: act("restart") };
    case "failed":
      return { kind: "notice", why, text: FAILED, ...(more.detail ? { detail: more.detail } : {}), action: act("refresh") };
  }
}

const number = (value: number): string => value.toLocaleString("en-US");

/** `12 of 40 columns described`. */
export function counterText(described: number, total: number): string {
  if (total === 0) return "No columns";
  return `${number(described)} of ${number(total)} ${total === 1 ? "column" : "columns"} described`;
}

/** `3 of 60 columns shown`, beside a filter. */
export const filterCountText = (shown: number, total: number): string => `${number(shown)} of ${number(total)} ${total === 1 ? "column" : "columns"} shown`;

/** The label of the save button: `Save 3 descriptions`, `Save 1 description`. */
export const saveLabel = (changes: number): string => `Save ${number(changes)} ${changes === 1 ? "description" : "descriptions"}`;

export const shortcutText = (mac: boolean): string => (mac ? "Cmd+Enter" : "Ctrl+Enter");

/** The tooltip of the save button. */
export const saveTitle = (mac: boolean): string => `Save (${shortcutText(mac)})`;

/** Ctrl+Enter, Cmd+Enter on a Mac. */
export function isSaveKey(event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }, mac: boolean): boolean {
  return event.key === "Enter" && (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey) && !event.altKey && !event.shiftKey;
}

/** Where a save writes, when the model has no entry yet. */
export function willBeWritten(writesTo: string, createsFile: boolean): string {
  return createsFile ? `Will be written to ${writesTo}, a new file` : `Will be written to ${writesTo}`;
}

/** The tooltip of a link to a file. */
export const openTitle = (uri: string): string => `Open ${uriBase(uri)}`;

export const columnLabel = (name: string): string => `Description of ${name}`;
export const columnsLabel = (model: string): string => `Columns of ${model}`;
/** Under a field whose text is too long. */
export const OVER_LIMIT_ROW = `Over ${MAX_DESCRIPTION_BYTES / 1024} KB.`;
export const OVER_LIMIT = `A description is over ${MAX_DESCRIPTION_BYTES / 1024} KB. Shorten it to save.`;
export const TOO_MANY = `One save writes ${number(MAX_COLUMNS_PER_SAVE)} columns at most.`;

// What a save refuses, on the host, before the server is asked

export const SAVE_OTHER_MODEL = "The model on screen is not the one these descriptions are for. Nothing was saved.";
export const SAVE_RUNNING = "A save is already running.";
export const SAVE_NOT_APPLIED = "VS Code did not apply the edit. Nothing was saved.";
export const saveUnknownColumn = (name: string): string => `${name} is not a column of this model any more. Nothing was saved.`;
export const saveReadOnly = (name: string): string => `The description of ${name} is written with Jinja and cannot be saved from here. Nothing was saved.`;
export const SAVE_MODEL_READ_ONLY = "The description of the model is written with Jinja and cannot be saved from here. Nothing was saved.";
/** YAML of a dbt project that holds no entry of a model, by its name: the tab says such a file is no model, not where to put the cursor. */
const NOT_PROPERTIES = new Set(["dbt_project", "profiles", "packages", "dependencies", "package-lock", "selectors", "dbt_s2"]);

/** What the tab asks the server about a file: the model of a `.sql`, the entry at the cursor of a properties file, or nothing. */
export function docsFileKind(file: string): "sql" | "properties" | undefined {
  if (/\.sql$/i.test(file)) return "sql";
  const yaml = /([^/\\]+)\.ya?ml$/i.exec(file);
  return yaml && !NOT_PROPERTIES.has(yaml[1].toLowerCase()) ? "properties" : undefined;
}

export const savedNotWritten = (files: string[]): string => `${files.join(", ")} changed but could not be saved: save ${files.length === 1 ? "it" : "them"} yourself.`;
export const savedLeftOpen = (files: string[]): string =>
  `${files.join(", ")} had changes of your own, so ${files.length === 1 ? "it is" : "they are"} not saved: the descriptions are in the editor until you save ${files.length === 1 ? "it" : "them"}.`;

/** What the tab says after a save: the server's sentence, then the files whose text changed in the editor and not on disk. */
export function closingOfSave(message: string, left: { open: string[]; failed: string[] }): string {
  const parts = [message.trim() || SAVED, left.open.length > 0 ? savedLeftOpen(left.open) : "", left.failed.length > 0 ? savedNotWritten(left.failed) : ""];
  return parts.filter((part) => part !== "").join(" ");
}

/** Why the model on screen cannot take this save, or null. */
export function saveRefusal(docs: ModelDocs, request: SaveRequest): string | null {
  if (docs.node !== request.node) return SAVE_OTHER_MODEL;
  if (docs.notEditable !== null) return docs.notEditable;
  if (request.description !== undefined && docs.descriptionReadOnly) return SAVE_MODEL_READ_ONLY;
  const columns = new Map(docs.columns.map((column) => [column.name, column]));
  for (const { name } of request.columns) {
    const column = columns.get(name);
    if (!column) return saveUnknownColumn(name);
    if (column.readOnly) return saveReadOnly(name);
  }
  return null;
}

/** The files the view was given: the host opens these and no other. */
export function listedUris(docs: ModelDocs): string[] {
  const uris = [docs.uri, docs.entry?.uri, ...docs.parents.map((each) => each.uri), ...docs.children.map((each) => each.uri)];
  return uris.filter((uri): uri is string => typeof uri === "string" && uri !== "");
}

export const isListedUri = (docs: ModelDocs | undefined, uri: string): boolean => docs !== undefined && listedUris(docs).includes(uri);

/** The edit with nothing left to confirm: a description is saved at once, not through a preview. */
export function withoutConfirmation<T>(edit: T): T {
  if (typeof edit !== "object" || edit === null) return edit;
  const annotations = (edit as { changeAnnotations?: Record<string, object> }).changeAnnotations;
  if (!annotations) return edit;
  const changeAnnotations = Object.fromEntries(Object.entries(annotations).map(([id, annotation]) => [id, { ...annotation, needsConfirmation: false }]));
  return { ...edit, changeAnnotations };
}

// What a draft changes

/** A description as it is compared and written: line ends as `\n`, no control character but the tab, no white space at either end. */
export function cleanDescription(text: string): string {
  return text.replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f]/g, "").trim();
}

/** What a model's draft holds: the text of the model's description, and of each column, as the user left it. */
export interface Draft {
  description: string | undefined;
  columns: ReadonlyMap<string, string>;
}

/**
 * The save of a draft: only the descriptions that differ from what the model has now. Columns that are not in the
 * model any more, and descriptions written with Jinja, are not in it; nor is anything when the model cannot be edited.
 */
export function changesOf(docs: ModelDocs, draft: Draft): SaveRequest | null {
  if (docs.notEditable !== null) return null;
  const columns: ColumnDescription[] = [];
  const seen = new Set<string>();
  for (const column of docs.columns) {
    if (column.readOnly || seen.has(column.name)) continue;
    seen.add(column.name);
    const text = draft.columns.get(column.name);
    if (text === undefined) continue;
    const next = cleanDescription(text);
    if (next !== cleanDescription(column.description)) columns.push({ name: column.name, description: next });
  }
  const typed = !docs.descriptionReadOnly && draft.description !== undefined ? cleanDescription(draft.description) : undefined;
  const description = typed !== undefined && typed !== cleanDescription(docs.description) ? typed : undefined;
  if (columns.length === 0 && description === undefined) return null;
  return description === undefined ? { node: docs.node, columns } : { node: docs.node, description, columns };
}

/** How many descriptions a save writes. */
export const changeCount = (request: SaveRequest): number => request.columns.length + (request.description === undefined ? 0 : 1);

export const descriptionOverLimit = (text: string): boolean => byteLength(cleanDescription(text)) > MAX_DESCRIPTION_BYTES;

/** Why a save cannot go yet, or null: the host would drop it. */
export function saveProblem(request: SaveRequest): string | null {
  if (request.columns.length > MAX_COLUMNS_PER_SAVE) return TOO_MANY;
  if ((request.description !== undefined && descriptionOverLimit(request.description)) || request.columns.some((column) => descriptionOverLimit(column.description))) return OVER_LIMIT;
  return null;
}

/** The model as the tab shows it once the descriptions of a save are written: until the server's own answer arrives. */
export function withSaved(docs: ModelDocs, request: SaveRequest): ModelDocs {
  const written = new Map(request.columns.map((column) => [column.name, column.description]));
  return {
    ...docs,
    description: request.description ?? docs.description,
    columns: docs.columns.map((column): DocColumn => {
      const text = written.get(column.name);
      if (text === undefined || column.readOnly) return column;
      const state = text !== "" ? (column.state === "notReturned" ? column.state : "described") : column.state === "described" ? "listed" : column.state;
      return { ...column, description: text, state };
    }),
  };
}

/** The columns the model returns, and how many of them have a description once the draft is saved. */
export function describedCount(docs: ModelDocs, draft: ReadonlyMap<string, string>): { described: number; total: number } {
  let described = 0;
  let total = 0;
  for (const column of docs.columns) {
    if (column.state === "notReturned") continue;
    total++;
    if ((draft.get(column.name) ?? column.description).trim() !== "") described++;
  }
  return { described, total };
}

// The table

export interface ColumnFilter {
  text: string;
  notDescribedOnly: boolean;
}

/** The columns a filter lets through, by what the model has saved: a row that is being typed in does not leave the list. */
export function visibleColumns(columns: readonly DocColumn[], filter: ColumnFilter): readonly DocColumn[] {
  const needle = filter.text.trim().toLowerCase();
  if (needle === "" && !filter.notDescribedOnly) return columns;
  return columns.filter(
    (column) =>
      (!filter.notDescribedOnly || column.description.trim() === "") &&
      (needle === "" || column.name.toLowerCase().includes(needle) || (column.dataType ?? "").toLowerCase().includes(needle) || column.description.toLowerCase().includes(needle)),
  );
}

/** How many lines a description takes before it is edited: its own, and about one more for each line that wraps. */
export function rowsFor(text: string, charsPerLine = 72, most = 8): number {
  const lines = text.split("\n").reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / charsPerLine)), 0);
  return Math.min(most, Math.max(1, lines));
}

/** The last part of a `file:` URI, as a name to read. */
export function uriBase(uri: string): string {
  const last = uri.split(/[/\\]/).pop() ?? uri;
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

const sameJson = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);

/**
 * The view that arrived, sharing what did not change with the one on screen: a column whose row is the same keeps its
 * object, so that a row that did not change is not drawn again, and a view that says the same is the old one.
 */
export function shareView(previous: DocsView | null, next: DocsView): DocsView {
  if (previous === null) return next;
  if (previous.kind === "notice" || next.kind === "notice") return sameJson(previous, next) ? previous : next;
  const before = previous.docs;
  const after = next.docs;
  if (before.node !== after.node) return next;
  const known = new Map(before.columns.map((column) => [column.name, column]));
  const columns = after.columns.map((column) => {
    const was = known.get(column.name);
    return was !== undefined && sameJson(was, column) ? was : column;
  });
  const sameColumns = columns.length === before.columns.length && columns.every((column, at) => column === before.columns[at]);
  if (sameColumns && sameJson({ ...before, columns: [] }, { ...after, columns: [] })) return previous;
  return { kind: "docs", docs: { ...after, columns } };
}

// What the webview keeps across a reload: the drafts, per model.

export interface SavedModelDraft {
  node: string;
  description?: string;
  columns: [string, string][];
}

export interface SavedDrafts {
  drafts: SavedModelDraft[];
}

/** The drafts a webview saved, as far as they can be read; nothing else. */
export function readSavedDrafts(raw: unknown): SavedDrafts | undefined {
  if (!isRecord(raw) || !Array.isArray(raw.drafts)) return undefined;
  const drafts: SavedModelDraft[] = [];
  for (const entry of raw.drafts as unknown[]) {
    if (!isRecord(entry) || typeof entry.node !== "string" || entry.node === "" || !Array.isArray(entry.columns)) continue;
    const columns = (entry.columns as unknown[]).filter((pair): pair is [string, string] => Array.isArray(pair) && pair.length === 2 && typeof pair[0] === "string" && typeof pair[1] === "string");
    const description = typeof entry.description === "string" ? entry.description : undefined;
    if (description !== undefined || columns.length > 0) drafts.push(description === undefined ? { node: entry.node, columns } : { node: entry.node, description, columns });
  }
  return { drafts };
}
