// The Sources tab: what the host and the webview tell each other, the choices a declaration is made of, the lines of
// YAML it writes, and the words on the tab. No `vscode` import: shared by both bundles, and unit-tested.
// A table, a source or a file comes from the repository or from what the person typed: it is shown as plain text, and
// the host checks what the webview sends before it goes to the server.

import type { MissingSource } from "./generated/MissingSource";
import type { SourceFile } from "./generated/SourceFile";
import {
  CALLS_HEADING,
  HAND_WRITTEN_HEADING,
  MOST_NAME_CHARS,
  NEW_FILE_FORMAT,
  SOURCE_NAME_FORMAT,
  count,
  fileGroups,
  findItem,
  isPlainName,
  knownFile,
  plainText,
  readNewFile,
  readSourceName,
  readTypedTable,
  readersText,
  tableName,
  tableProblem,
  typedItem,
  type FileGroup,
  type TableName,
} from "./sourcesText";
import { plural } from "./words";

// ---- Limits --------------------------------------------------------------------------

/** The tables one declaration carries; the host refuses more, and the tab never sends more. */
export const MOST_TABLES = 2000;
/** The tables a person can type in the tab. */
export const MOST_TYPED = 200;
/** From this many tables on the list has a filter. */
export const WIDE_LIST = 12;
/** The lines a file's preview shows; the rest is counted. */
export const MOST_PREVIEW_LINES = 400;
/** The lines around a change that a preview shows. */
export const CONTEXT_LINES = 2;
const MOST_PATH_CHARS = 260;
const MOST_URI_CHARS = 4096;

// ---- What a table is -----------------------------------------------------------------

/** One table of the list, the same across lists: what it is, where its name comes from, and the table. */
export function itemKey(item: Pick<MissingSource, "kind" | "source" | "database" | "table">): string {
  return [item.kind, item.database ?? "", item.source, item.table].join("\u0000");
}

const isHandWritten = (item: Pick<MissingSource, "kind">): boolean => item.kind !== "undeclaredCall";

/** The tables a group shows: the calls of one source, or the tables written by hand that one name is suggested for. */
export interface ListGroup {
  /** `call:<source>` or `hand:<suggested name>`. */
  id: string;
  handWritten: boolean;
  /** The name a call writes, or the name dbt S2 suggests. */
  suggested: string;
  items: MissingSource[];
}

/** The calls first, by source, then the tables written by hand, by the name suggested for them; each in the order listed. */
export function listGroups(items: readonly MissingSource[]): ListGroup[] {
  const groups = new Map<string, ListGroup>();
  const ordered = [...items.filter((item) => !isHandWritten(item)), ...items.filter(isHandWritten)];
  for (const item of ordered) {
    const handWritten = isHandWritten(item);
    const id = `${handWritten ? "hand" : "call"}:${item.source}`;
    const group = groups.get(id) ?? { id, handWritten, suggested: item.source, items: [] };
    group.items.push(item);
    groups.set(id, group);
  }
  return [...groups.values()];
}

export const groupHeading = (group: Pick<ListGroup, "handWritten">): string => (group.handWritten ? HAND_WRITTEN_HEADING : CALLS_HEADING);

// ---- What the person chose -----------------------------------------------------------

/** Where a source is declared: a file the project has, or a new one typed. */
export type FileChoice = { kind: "file"; file: string } | { kind: "new"; file: string };

/** The tab's own state, kept while the list changes under it. */
export interface Draft {
  ticked: ReadonlySet<string>;
  /** Tables typed in the tab, which no model may read yet. */
  typed: readonly MissingSource[];
  /** The name typed for the tables written by hand that a name is suggested for; the suggestion when none is. */
  names: ReadonlyMap<string, string>;
  /** The file chosen for a source, by the source's name; the default when none is. */
  files: ReadonlyMap<string, FileChoice>;
  /** The tables the tab has shown: their ticks are the person's. */
  seen: ReadonlySet<string>;
}

export const emptyDraft = (): Draft => ({ ticked: new Set(), typed: [], names: new Map(), files: new Map(), seen: new Set() });

/** Which tables start ticked when a list comes. */
export type TickRule = { kind: "all" } | { kind: "none" } | { kind: "named"; keys: string[] };

/**
 * The ticks of a list: a table the tab showed before keeps its tick, a table it shows for the first time follows the
 * rule (so a table that the project read again brings in is ticked by Add Missing Sources), and what is gone is dropped.
 */
export function tickedFor(items: readonly MissingSource[], rule: TickRule, before?: { ticked: ReadonlySet<string>; seen: ReadonlySet<string> }): Set<string> {
  const named = new Set(rule.kind === "named" ? rule.keys : []);
  const byRule = (key: string) => rule.kind === "all" || named.has(key);
  return new Set(items.map(itemKey).filter((key) => (before?.seen.has(key) ? before.ticked.has(key) : byRule(key))));
}

/** Every table the tab shows: the list, then what was typed. */
export const allItems = (items: readonly MissingSource[], draft: Pick<Draft, "typed">): MissingSource[] => [...items, ...draft.typed];

/** The name each group of tables written by hand goes under, as typed; a field that holds no plain name counts as the suggestion. */
export function namesOf(draft: Pick<Draft, "names">): Map<string, string> {
  const names = new Map<string, string>();
  for (const [suggested, typed] of draft.names) {
    const name = readSourceName(typed);
    if (name !== undefined) names.set(suggested, name);
  }
  return names;
}

/** The tables ticked, in the order the tab shows them. */
export function tickedItems(items: readonly MissingSource[], draft: Pick<Draft, "ticked" | "typed">): MissingSource[] {
  return listGroups(allItems(items, draft)).flatMap((group) => group.items.filter((item) => draft.ticked.has(itemKey(item))));
}

/**
 * The file a source goes to when the person chose none: the one its tables point to, else the project's one sources
 * file, else a new file. A source no file points to does not go into the file of other sources unasked.
 */
export function defaultFile(group: FileGroup, sourceFiles: readonly SourceFile[], newFile: string): FileChoice {
  const known = knownFile(group, sourceFiles);
  if (known !== undefined) return { kind: "file", file: known };
  const suggested = group.items.map((item) => item.suggestedFile).find((file): file is string => typeof file === "string");
  if (suggested !== undefined) return { kind: "file", file: suggested };
  if (sourceFiles.length === 1) return { kind: "file", file: sourceFiles[0].file };
  const named = sourceFiles.find((file) => file.file === newFile);
  return named !== undefined ? { kind: "file", file: named.file } : { kind: "new", file: newFile };
}

/** The files the tab offers for a source: the ones its tables point to first, then the project's other sources files. */
export function fileOptions(group: FileGroup, sourceFiles: readonly SourceFile[]): string[] {
  const suggested = group.items.map((item) => item.suggestedFile).filter((file): file is string => typeof file === "string");
  return [...new Set([...suggested, ...sourceFiles.filter((file) => file.sources.includes(group.source)).map((file) => file.file), ...sourceFiles.map((file) => file.file)])];
}

/** The file of each source of the ticked tables, as chosen or by default. */
export function filesOf(ticked: readonly MissingSource[], draft: Pick<Draft, "names" | "files">, sourceFiles: readonly SourceFile[], newFile: string): Map<string, FileChoice> {
  const names = namesOf(draft);
  const files = new Map<string, FileChoice>();
  for (const group of fileGroups(ticked, names)) files.set(group.source, draft.files.get(group.source) ?? defaultFile(group, sourceFiles, newFile));
  return files;
}

/** What is wrong with the draft, field by field: a name that is no plain name, a new file that is no YAML path in the project. */
export interface DraftProblems {
  names: Map<string, string>;
  files: Map<string, string>;
}

export function draftProblems(draft: Pick<Draft, "names" | "files">): DraftProblems {
  const names = new Map<string, string>();
  for (const [suggested, typed] of draft.names) if (readSourceName(typed) === undefined) names.set(suggested, SOURCE_NAME_FORMAT);
  const files = new Map<string, string>();
  for (const [source, choice] of draft.files) if (choice.kind === "new" && readNewFile(choice.file) === undefined) files.set(source, NEW_FILE_FORMAT);
  return { names, files };
}

export const hasProblems = (problems: DraftProblems): boolean => problems.names.size > 0 || problems.files.size > 0;

/** What the webview sends: the keys of what it ticked, what was typed, and the answers; the host builds the items from its own list. */
export interface Choices {
  session: number;
  ticked: string[];
  typed: TableName[];
  /** The source name of each group of tables written by hand, by the name suggested for it. */
  names: Record<string, string>;
  /** The file of each source, from the project's folder. */
  files: Record<string, string>;
}

/** The choices to send, or undefined when there is nothing ticked or a field holds something that cannot be sent. */
export function choicesOf(session: number, items: readonly MissingSource[], draft: Draft, sourceFiles: readonly SourceFile[], newFile: string): Choices | undefined {
  if (hasProblems(draftProblems(draft))) return undefined;
  const ticked = tickedItems(items, draft);
  if (ticked.length === 0 || ticked.length > MOST_TABLES) return undefined;
  const listed = new Set(items.map(itemKey));
  const files = filesOf(ticked, draft, sourceFiles, newFile);
  return {
    session,
    ticked: ticked.map(itemKey).filter((key) => listed.has(key)),
    typed: draft.typed.filter((item) => draft.ticked.has(itemKey(item))).map((item) => ({ database: item.database ?? item.source, table: item.table })),
    names: Object.fromEntries(namesOf(draft)),
    files: Object.fromEntries([...files].map(([source, choice]) => [source, choice.file])),
  };
}

/** A table typed in the tab: ticks the listed one when it is listed, else adds it; says why when it is no table. */
export function addTyped(items: readonly MissingSource[], draft: Draft, text: string): { draft: Draft; problem?: string } {
  const problem = tableProblem(text);
  const table = readTypedTable(text);
  if (problem !== undefined || table === undefined) return { draft, problem: problem ?? TYPED_FORMAT };
  const found = findItem(allItems(items, draft), table);
  if (found !== undefined) return { draft: { ...draft, ticked: new Set([...draft.ticked, itemKey(found)]) } };
  if (draft.typed.length >= MOST_TYPED) return { draft, problem: TOO_MANY_TYPED };
  const item = typedItem(table);
  return { draft: { ...draft, typed: [...draft.typed, item], ticked: new Set([...draft.ticked, itemKey(item)]) } };
}

const TYPED_FORMAT = "Write the table as database.table.";
export const TOO_MANY_TYPED = `The tab holds ${count(MOST_TYPED)} typed tables at most.`;

// ---- What the host checks ------------------------------------------------------------

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const isSession = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const UNSEEN = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u;
const isKey = (value: unknown): value is string => typeof value === "string" && value.length > 0 && value.length <= 4 * MOST_NAME_CHARS + 32;
const isName = (value: unknown): value is string => typeof value === "string" && isPlainName(value);
const isPath = (value: unknown): value is string => typeof value === "string" && value !== "" && value.length <= MOST_PATH_CHARS && !UNSEEN.test(value);

function parseChoices(raw: unknown): Choices | undefined {
  if (!isRecord(raw) || !isSession(raw.session)) return undefined;
  const { ticked, typed, names, files } = raw;
  if (!Array.isArray(ticked) || ticked.length > MOST_TABLES || !ticked.every(isKey)) return undefined;
  if (!Array.isArray(typed) || typed.length > MOST_TYPED) return undefined;
  const tables: TableName[] = [];
  for (const table of typed as unknown[]) {
    if (!isRecord(table) || !isName(table.database) || !isName(table.table)) return undefined;
    tables.push({ database: table.database, table: table.table });
  }
  if (!isRecord(names) || !isRecord(files)) return undefined;
  const nameEntries = Object.entries(names);
  const fileEntries = Object.entries(files);
  if (nameEntries.length > MOST_TABLES || fileEntries.length > MOST_TABLES) return undefined;
  if (!nameEntries.every(([suggested, name]) => isName(suggested) && isName(name))) return undefined;
  if (!fileEntries.every(([source, file]) => isName(source) && isPath(file))) return undefined;
  if (ticked.length + tables.length === 0) return undefined;
  return { session: raw.session, ticked: ticked as string[], typed: tables, names: names as Record<string, string>, files: files as Record<string, string> };
}

export type SourcesGo = "folder" | "restart";
const GO_TARGETS: readonly SourcesGo[] = ["folder", "restart"];

export type SourcesWebviewMessage =
  | { type: "ready" }
  | { type: "refresh" }
  | { type: "plan"; seq: number; choices: Choices }
  | { type: "declare"; choices: Choices }
  | { type: "cancel"; session: number }
  | { type: "useSource"; session: number }
  | { type: "open"; uri: string }
  | { type: "go"; to: SourcesGo };

/** Validates what the webview posts; anything else is dropped. */
export function parseSourcesMessage(raw: unknown): SourcesWebviewMessage | undefined {
  if (!isRecord(raw) || typeof raw.type !== "string") return undefined;
  switch (raw.type) {
    case "ready":
    case "refresh":
      return { type: raw.type };
    case "plan": {
      const choices = parseChoices(raw.choices);
      return choices && isSession(raw.seq) ? { type: "plan", seq: raw.seq, choices } : undefined;
    }
    case "declare": {
      const choices = parseChoices(raw.choices);
      return choices ? { type: "declare", choices } : undefined;
    }
    case "cancel":
    case "useSource":
      return isSession(raw.session) ? { type: raw.type, session: raw.session } : undefined;
    case "open":
      return typeof raw.uri === "string" && raw.uri !== "" && raw.uri.length <= MOST_URI_CHARS ? { type: "open", uri: raw.uri } : undefined;
    case "go":
      return GO_TARGETS.includes(raw.to as SourcesGo) ? { type: "go", to: raw.to as SourcesGo } : undefined;
    default:
      return undefined;
  }
}

/** The tables of the choices, as the host lists them and as typed; undefined when a key is not on the host's list. */
export function chosenItems(items: readonly MissingSource[], choices: Choices): MissingSource[] | undefined {
  const byKey = new Map(items.map((item) => [itemKey(item), item]));
  const chosen: MissingSource[] = [];
  for (const key of choices.ticked) {
    const item = byKey.get(key);
    if (item === undefined) return undefined;
    chosen.push(item);
  }
  for (const table of choices.typed) chosen.push(findItem(items, table) ?? typedItem(table));
  const seen = new Set<string>();
  return chosen.filter((item) => {
    const key = itemKey(item);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

/** Whether a file the webview names is one the host may write: a sources file of the project, one a table points to, or a new YAML file in the project. */
export function isWritableFile(file: string, items: readonly MissingSource[], sourceFiles: readonly SourceFile[]): boolean {
  if (sourceFiles.some((known) => known.file === file) || items.some((item) => item.suggestedFile === file)) return true;
  return readNewFile(file) === file;
}

// ---- What the host posts -------------------------------------------------------------

export type SourcesNoticeWhy = "noProject" | "indexing" | "serverDown" | "failed";

export interface SourcesAction {
  label: string;
  to: SourcesGo | "refresh";
}

export interface SourcesList {
  /** A number per opening of the tab by a command: an answer to an older one is dropped. */
  session: number;
  project: string;
  items: MissingSource[];
  sourceFiles: SourceFile[];
  newFile: string;
  ticks: TickRule;
  /** The command that waits for the declaration, when one does: the tab offers Cancel. */
  waiting: string | null;
  /** The field to type a table has the focus: Add Source… without a table. */
  typeFirst: boolean;
}

export type SourcesView =
  | { kind: "list"; list: SourcesList }
  | { kind: "notice"; why: SourcesNoticeWhy; text: string; detail?: string; action: SourcesAction | null };

export interface PreviewLine {
  kind: "context" | "added" | "removed" | "gap";
  /** The line in the file as it will be; null for a removed line and a gap. */
  line: number | null;
  text: string;
}

export interface FilePreview {
  /** From the project's folder. */
  file: string;
  uri: string;
  created: boolean;
  added: number;
  removed: number;
  lines: PreviewLine[];
  /** Lines of the change past `MOST_PREVIEW_LINES`, not shown. */
  more: number;
}

export type PlanAnswer = { outcome: "changes"; title: string; files: FilePreview[] } | { outcome: "refused" | "nothing"; message: string };

export type SourcesHostMessage =
  | { type: "view"; view: SourcesView }
  | { type: "planned"; session: number; seq: number; answer: PlanAnswer }
  /** How a declaration went; `useSource` is the button that converts the models that read the tables, when there are such. */
  | { type: "declared"; session: number; ok: boolean; message: string; useSource: string | null };

// ---- The lines a declaration writes --------------------------------------------------

interface Position {
  line: number;
  character: number;
}

interface TextEdit {
  range: { start: Position; end: Position };
  newText: string;
}

const isPosition = (value: unknown): value is Position =>
  isRecord(value) && Number.isSafeInteger(value.line) && Number.isSafeInteger(value.character) && (value.line as number) >= 0 && (value.character as number) >= 0;

function readTextEdit(raw: unknown): TextEdit | undefined {
  if (!isRecord(raw) || typeof raw.newText !== "string" || !isRecord(raw.range)) return undefined;
  const { start, end } = raw.range;
  return isPosition(start) && isPosition(end) ? { range: { start, end }, newText: raw.newText } : undefined;
}

/** The text edits of each file of a workspace edit, and the files it creates, in the order they come. */
export function editsByFile(edit: unknown): { uri: string; created: boolean; edits: TextEdit[] }[] {
  const files: { uri: string; created: boolean; edits: TextEdit[] }[] = [];
  const fileOf = (uri: string) => {
    let found = files.find((file) => file.uri === uri);
    if (!found) {
      found = { uri, created: false, edits: [] };
      files.push(found);
    }
    return found;
  };
  const changes = isRecord(edit) && Array.isArray(edit.documentChanges) ? edit.documentChanges : [];
  for (const change of changes as unknown[]) {
    if (!isRecord(change)) continue;
    if (change.kind === "create" && typeof change.uri === "string") fileOf(change.uri).created = true;
    if (isRecord(change.textDocument) && typeof change.textDocument.uri === "string" && Array.isArray(change.edits)) {
      const file = fileOf(change.textDocument.uri);
      for (const raw of change.edits as unknown[]) {
        const text = readTextEdit(raw);
        if (text) file.edits.push(text);
      }
    }
  }
  return files;
}

/**
 * The plan's title, as the edit names its change (`Declare 3 tables in models/sources.yml`); the server's sentence of
 * a plan is said as done, for once the edit is made.
 */
export function planTitle(edit: unknown, fallback: string): string {
  const annotations = isRecord(edit) && isRecord(edit.changeAnnotations) ? edit.changeAnnotations : {};
  const change = annotations[PLAN_ANNOTATION] ?? Object.values(annotations)[0];
  return isRecord(change) && typeof change.label === "string" && change.label.trim() !== "" ? plainText(change.label, 200) : fallback;
}

/** The id the server gives the change of a plan (s2-lsp `refactor/edits.rs`). */
const PLAN_ANNOTATION = "dbt-s2-change";

const splitLines = (text: string): string[] => text.split(/\r\n|\r|\n/);

/** One change of a file: the lines it takes out and the lines it writes, from `first` on (0-based, in the file as it is). */
interface Hunk {
  first: number;
  removed: string[];
  added: string[];
}

/** Each edit as whole lines, with the lines it leaves as they are taken off both ends. */
function hunksOf(lines: readonly string[], edits: readonly TextEdit[]): Hunk[] {
  const sorted = [...edits].sort((a, b) => a.range.start.line - b.range.start.line || a.range.start.character - b.range.start.character);
  const hunks: Hunk[] = [];
  for (const { range, newText } of sorted) {
    const first = Math.min(range.start.line, lines.length);
    const last = Math.min(Math.max(range.end.line, first), Math.max(lines.length - 1, first));
    const old = lines.slice(first, last + 1);
    const startLine = lines[first] ?? "";
    const endLine = lines[last] ?? "";
    const written = splitLines(`${startLine.slice(0, range.start.character)}${newText}${endLine.slice(range.end.character)}`);
    let removed = old.length === 0 ? [] : old;
    let added = written;
    // A text that ends in a line end, put at the start of a line, leaves an empty last line: the line that was there.
    let head = 0;
    while (head < removed.length && head < added.length && removed[head] === added[head]) head++;
    let tail = 0;
    while (tail < removed.length - head && tail < added.length - head && removed[removed.length - 1 - tail] === added[added.length - 1 - tail]) tail++;
    removed = removed.slice(head, removed.length - tail);
    added = added.slice(head, added.length - tail);
    // Past the end of the file, or in a new one, the line end of the last line written opens no line of its own.
    if (old.length === 0 && added.length > 0 && added[added.length - 1] === "") added = added.slice(0, -1);
    if (removed.length > 0 || added.length > 0) hunks.push({ first: first + head, removed, added });
  }
  return hunks;
}

/** The lines of a file's change as a preview shows them: a few lines around each change, the rest left out as a gap. */
export function previewFile(file: string, uri: string, created: boolean, text: string, edits: readonly TextEdit[]): FilePreview {
  const lines = created || text === "" ? [] : splitLines(text);
  const hunks = hunksOf(lines, edits);
  const out: PreviewLine[] = [];
  let shift = 0;
  let next = 0;
  let added = 0;
  let removed = 0;
  hunks.forEach((hunk, index) => {
    const from = Math.max(next, hunk.first - CONTEXT_LINES);
    if (from > next) out.push({ kind: "gap", line: null, text: "" });
    for (let at = from; at < hunk.first; at++) out.push({ kind: "context", line: at + shift + 1, text: lines[at] });
    for (const line of hunk.removed) out.push({ kind: "removed", line: null, text: line });
    hunk.added.forEach((line, at) => out.push({ kind: "added", line: hunk.first + shift + at + 1, text: line }));
    added += hunk.added.length;
    removed += hunk.removed.length;
    shift += hunk.added.length - hunk.removed.length;
    const after = hunk.first + hunk.removed.length;
    const nextFirst = hunks[index + 1]?.first ?? Infinity;
    const until = Math.min(lines.length, after + CONTEXT_LINES, nextFirst);
    for (let at = after; at < until; at++) out.push({ kind: "context", line: at + shift + 1, text: lines[at] });
    next = until;
  });
  if (hunks.length > 0 && next < lines.length) out.push({ kind: "gap", line: null, text: "" });
  const shown = out.slice(0, MOST_PREVIEW_LINES);
  const more = out.slice(MOST_PREVIEW_LINES).filter((line) => line.kind === "added" || line.kind === "removed").length;
  return { file, uri, created, added, removed, lines: shown, more };
}

// ---- The words of the tab ------------------------------------------------------------

export const NO_PROJECT = "Open a dbt project to see the tables it reads and does not declare.";
export const INDEXING = "dbt S2 is still reading the project. The missing sources follow.";
export const SERVER_DOWN = "The dbt S2 server is not running.";
export const FAILED = "The missing sources could not be read.";
export const NONE_MISSING = "Every table the project reads is declared.";
export const NOTHING_TICKED = "Tick a table to see what is written.";
export const FIX_FIELDS = "Correct the field marked in red to see what is written.";
export const DECLARE_RUNNING = "A declaration is already running.";
export const DECLARE_STALE = "The list changed since these were ticked. Look at it again, then declare.";
export const DECLARE_NOT_APPLIED = "VS Code did not apply the edit. Nothing was written.";
export const CANCELLED = "Nothing was declared.";

export const EMPTY_ACTIONS = { folder: "Open Folder", restart: "Restart Server", refresh: "Retry" } as const;

export const LABELS = {
  region: "Sources",
  title: "Missing sources",
  project: "Project",
  tables: "Tables",
  written: "Will be written",
  source: "Source",
  sourceName: (suggested: string) => `Source name for the tables of ${plainText(suggested)}`,
  file: "File",
  fileOf: (source: string) => `The file that declares ${plainText(source)}`,
  newFile: "New file…",
  newFilePath: (source: string) => `The new file for ${plainText(source)}`,
  tickGroup: (group: string) => `Tick every table of ${plainText(group)}`,
  tick: (table: string) => `Declare ${plainText(table)}`,
  filter: "Filter tables",
  tickedOnly: "Ticked only",
  noMatch: "No table matches.",
  clearFilter: "Clear filter",
  addTable: "Add a table",
  addPlaceholder: "database.table",
  add: "Add",
  typed: "typed",
  cancel: "Cancel",
  declare: "Declare",
  declaring: "Declaring…",
  refresh: "Look again",
  loading: "Loading",
  newFilePill: "new file",
  kinds: { call: "source() not declared", hand: "written by hand" },
  headers: { table: "Table", readBy: "Read by", columns: "Columns" },
} as const;

export function counterText(ticked: number, total: number): string {
  return `${count(ticked)} of ${plural(total, "table")} ticked`;
}

export const declareLabel = (tables: number): string => `Declare ${plural(tables, "table")}`;

export const shortcutText = (mac: boolean): string => (mac ? "Cmd+Enter" : "Ctrl+Enter");
export const declareTitle = (mac: boolean): string => `Declare (${shortcutText(mac)})`;

export function isDeclareKey(event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }, mac: boolean): boolean {
  return event.key === "Enter" && !event.altKey && !event.shiftKey && (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey);
}

export const filterCountText = (shown: number, total: number): string => `${count(shown)} of ${plural(total, "table")} shown`;

/** `+3 lines`, `+12 −1`. */
export function changeCountText(preview: Pick<FilePreview, "added" | "removed">): string {
  return [preview.added > 0 ? `+${count(preview.added)}` : "", preview.removed > 0 ? `−${count(preview.removed)}` : ""].filter(Boolean).join(" ");
}

export const moreLinesText = (more: number): string => `${plural(more, "more line")} that this preview does not show`;

/** The readers of a table, as its row says them under the heading *Read by*: `stg_orders.sql:12 and 3 more`. */
export function readersOf(item: Pick<MissingSource, "readBy" | "readers">): string {
  return readersText(item).replace(/^read by /, "");
}

/** A table's name in its row: the source is said by the head of its group. */
export const rowName = (item: Pick<MissingSource, "table">): string => plainText(item.table, 120);

/** The databases of a group of tables written by hand, said beside the name typed for them. */
export function databasesText(items: readonly Pick<MissingSource, "database">[]): string {
  const databases = [...new Set(items.map((item) => item.database).filter((database): database is string => database !== null))];
  return databases.length === 0 ? "" : `from ${databases.map((database) => plainText(database)).join(", ")}`;
}

/** A table's name as the row shows it. */
export const tableText = (item: Pick<MissingSource, "database" | "source" | "table">): string => plainText(tableName(item), 120);

export const columnsText = (known: number): string => (known > 0 ? plural(known, "column") : "");

export const waitingText = (command: string): string => `${command} goes on once these tables are declared.`;

export function noticeView(why: SourcesNoticeWhy, detail?: string): SourcesView {
  switch (why) {
    case "noProject":
      return { kind: "notice", why, text: NO_PROJECT, action: { label: EMPTY_ACTIONS.folder, to: "folder" } };
    case "indexing":
      return { kind: "notice", why, text: INDEXING, action: null };
    case "serverDown":
      return { kind: "notice", why, text: SERVER_DOWN, action: { label: EMPTY_ACTIONS.restart, to: "restart" } };
    case "failed":
      return { kind: "notice", why, text: FAILED, ...(detail === undefined ? {} : { detail }), action: { label: EMPTY_ACTIONS.refresh, to: "refresh" } };
  }
}
