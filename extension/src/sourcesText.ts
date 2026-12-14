// Add Missing Sources and Add Source…: the lines they show, the questions they ask and the words they say.
// No `vscode` import: unit-tested. A table, a source or a file comes from the repository or from what the person
// typed: it is shown as plain text and checked before it goes back to the server.

import type { FileLocation } from "./generated/FileLocation";
import type { MissingSource } from "./generated/MissingSource";
import type { SourceFile } from "./generated/SourceFile";
import type { SourceToAdd } from "./generated/SourceToAdd";
import type { StatusPhase } from "./generated/StatusPhase";
import { plural } from "./words";

export const ADD_MISSING_SOURCES_COMMAND = "dbtS2.addMissingSources";

// ---- Plain text ----------------------------------------------------------------------

/** Control, format (zero width, right-to-left marks) and line-separator characters: anything that changes how text reads. */
const UNSEEN = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu;
const HAS_UNSEEN = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u;

/** One line, no backtick, no character that changes how text reads, at most `most` characters. */
export function plainText(text: string, most = 80): string {
  const line = text.replace(UNSEEN, " ").replace(/`/g, "'").replace(/\s+/g, " ").trim();
  const characters = [...line];
  return characters.length > most ? `${characters.slice(0, most - 1).join("")}…` : line;
}

/** `$(name)` in a pick's label draws an icon; a backslash in front shows the text as it is. */
export function escapeIcons(text: string): string {
  return text.replace(/\$\(([\w-]+(?:~[\w-]+)?)\)/g, "\\$&");
}

/** A repository's text as a pick shows it. */
export function pickText(text: string, most = 80): string {
  return escapeIcons(plainText(text, most));
}

/** A count as the words of dbt S2 write it: 1,200. */
export function count(n: number): string {
  return n.toLocaleString("en-US");
}

/** `a`, or `a, b and 2 more` when there are more than `shown`. */
export function listText(names: readonly string[], shown: number): string {
  const plain = names.map((name) => plainText(name));
  if (plain.length <= shown) return plain.join(", ");
  return `${plain.slice(0, shown).join(", ")} and ${count(plain.length - shown)} more`;
}

// ---- Names ---------------------------------------------------------------------------

export const MOST_NAME_CHARS = 128;
/** Letters, digits, `_`, `$` and `-` in one word: no quote, bracket, backtick, space or control character. */
const PLAIN_NAME = /^[\p{L}\p{N}_$][\p{L}\p{N}_$-]*$/u;

export function isPlainName(text: string): boolean {
  return text.length > 0 && text.length <= MOST_NAME_CHARS && PLAIN_NAME.test(text);
}

export interface TableName {
  database: string;
  table: string;
}

/** `raw.orders` as two plain names with one dot between; anything else is none. Nothing is trimmed: a command's argument is exact. */
export function parseTable(text: unknown): TableName | undefined {
  if (typeof text !== "string" || text.length > 2 * MOST_NAME_CHARS + 1) return undefined;
  const parts = text.split(".");
  if (parts.length !== 2 || !isPlainName(parts[0]) || !isPlainName(parts[1])) return undefined;
  return { database: parts[0], table: parts[1] };
}

export const TABLE_PROMPT = "The table, as database.table";
export const TABLE_PLACEHOLDER = "raw.orders";
export const TABLE_FORMAT = "Write the table as database.table: two names of letters, digits, _, $ and -, with one dot between them.";
export const TABLE_TOO_LONG = `A name is at most ${MOST_NAME_CHARS} characters.`;

/** What a typed table is, with the spaces around it left out. */
export function readTypedTable(text: string): TableName | undefined {
  return parseTable(text.trim());
}

/** Why the typed text is no table, for the input box; undefined when it is one. */
export function tableProblem(text: string): string | undefined {
  if (readTypedTable(text) !== undefined) return undefined;
  return text.trim().length > 2 * MOST_NAME_CHARS + 1 ? TABLE_TOO_LONG : TABLE_FORMAT;
}

export const SOURCE_NAME_FORMAT = `A source name is one word of letters, digits, _, $ and -, at most ${MOST_NAME_CHARS} characters.`;

/** The source name typed, with the spaces around it left out; undefined when it is not one plain name. */
export function readSourceName(text: string): string | undefined {
  const name = text.trim();
  return isPlainName(name) ? name : undefined;
}

export function sourceNameProblem(text: string): string | undefined {
  return readSourceName(text) === undefined ? SOURCE_NAME_FORMAT : undefined;
}

export const NEW_FILE_FORMAT = "Write a path from the project's folder that ends in .yml or .yaml, with no .. in it, like models/sources.yml.";
const MOST_PATH_CHARS = 260;

/** The new sources file typed, trimmed; undefined for a path that is not inside the project or not YAML. */
export function readNewFile(text: string): string | undefined {
  const file = text.trim();
  if (file === "" || file.length > MOST_PATH_CHARS || HAS_UNSEEN.test(file) || /[\\:`'"*?<>|]/.test(file)) return undefined;
  if (file.startsWith("/") || file.startsWith("~") || !/\.ya?ml$/i.test(file)) return undefined;
  return file.split("/").every((part) => part !== "" && part !== "." && part !== "..") ? file : undefined;
}

export function newFileProblem(text: string): string | undefined {
  return readNewFile(text) === undefined ? NEW_FILE_FORMAT : undefined;
}

// ---- What the server lists -----------------------------------------------------------

const isHandWritten = (item: Pick<MissingSource, "kind">): boolean => item.kind !== "undeclaredCall";

/** `raw.orders`: the database of a table written by hand, the source of a call. */
export function tableName(item: Pick<MissingSource, "database" | "source" | "table">): string {
  return `${item.database ?? item.source}.${item.table}`;
}

/** A table the person typed, which no model reads yet. */
export function typedItem(table: TableName): MissingSource {
  return { kind: "handWrittenTable", source: table.database, table: table.table, database: table.database, readBy: [], readers: 0, suggestedFile: null, knownColumns: 0 };
}

/** The listed table that is this one, when there is one; the database and the table are compared without regard to case. */
export function findItem(items: readonly MissingSource[], table: TableName): MissingSource | undefined {
  const same = (item: MissingSource) => (item.database ?? item.source).toLowerCase() === table.database.toLowerCase() && item.table.toLowerCase() === table.table.toLowerCase();
  return items.find((item) => isHandWritten(item) && same(item)) ?? items.find(same);
}

/** `stg_orders.sql:12`: the file's name and the line a reader stands on. */
export function placeText(location: FileLocation): string {
  const path = location.uri.replace(/[?#][\s\S]*$/, "");
  const last = path.split("/").pop() ?? "";
  let name: string;
  try {
    name = decodeURIComponent(last);
  } catch {
    name = last;
  }
  const line = location.range?.start?.line;
  const shown = pickText(name, 60);
  return typeof line === "number" && Number.isInteger(line) && line >= 0 ? `${shown}:${line + 1}` : shown;
}

export const NO_READER = "not read by a model yet";

/** Who reads the table: the first place, and how many more there are; `readers` is the total, `readBy` holds at most 20. */
export function readersText(item: Pick<MissingSource, "readBy" | "readers">): string {
  const total = Math.max(Number.isFinite(item.readers) ? item.readers : 0, item.readBy.length);
  if (total === 0) return NO_READER;
  const first = item.readBy[0];
  if (first === undefined) return `read by ${plural(total, "place")}`;
  return total === 1 ? `read by ${placeText(first)}` : `read by ${placeText(first)} and ${count(total - 1)} more`;
}

export const CALLS_HEADING = "source() calls that no file declares";
export const HAND_WRITTEN_HEADING = "Tables written by hand";

export type PickRow =
  | { kind: "heading"; label: string }
  | { kind: "table"; item: MissingSource; label: string; description: string; detail: string | undefined };

function tableRow(item: MissingSource): PickRow {
  const columns = item.knownColumns > 0 ? `with ${plural(item.knownColumns, "column")} from the warehouse` : undefined;
  return { kind: "table", item, label: pickText(tableName(item)), description: readersText(item), detail: columns };
}

/** The lines of the pick: the calls first, then the tables written by hand, each group under its heading. */
export function pickRows(items: readonly MissingSource[]): PickRow[] {
  const calls = items.filter((item) => !isHandWritten(item));
  const written = items.filter(isHandWritten);
  return [
    ...(calls.length > 0 ? [{ kind: "heading", label: CALLS_HEADING } as const, ...calls.map(tableRow)] : []),
    ...(written.length > 0 ? [{ kind: "heading", label: HAND_WRITTEN_HEADING } as const, ...written.map(tableRow)] : []),
  ];
}

export function noMissingSources(project: string): string {
  return `No source is missing in ${plainText(project)}.`;
}

// ---- The questions -------------------------------------------------------------------

export function addMissingTitle(project: string): string {
  return `dbt S2: add missing sources to ${pickText(project)}`;
}

export const ADD_MISSING_PLACEHOLDER = "Untick what should not become a source";
export const ADD_ONE_TITLE = "dbt S2: add a source";
export const ADD_ONE_PLACEHOLDER = "Pick a table, or type one";
export const TYPE_A_TABLE = "Type a table…";
export const NEW_FILE = "New file…";
export const NEW_FILE_PROMPT = "The new sources file, from the project's folder";
export const SOURCE_NAME_TITLE = "dbt S2: name of the source";

/** The tables of a question, as `raw.orders and 2 more`. */
export function tablesText(items: readonly Pick<MissingSource, "database" | "source" | "table">[]): string {
  return listText(items.map(tableName), 1);
}

export interface NameGroup {
  /** The name dbt S2 suggests, which the tables of the group share. */
  suggested: string;
  items: MissingSource[];
}

/** The tables written by hand, grouped by the source name suggested for them: one question for each group, not for each table. */
export function nameGroups(chosen: readonly MissingSource[]): NameGroup[] {
  const groups = new Map<string, MissingSource[]>();
  for (const item of chosen) if (isHandWritten(item)) groups.set(item.source, [...(groups.get(item.source) ?? []), item]);
  return [...groups].map(([suggested, items]) => ({ suggested, items }));
}

export function sourceNamePrompt(group: NameGroup): string {
  return `The source for ${tablesText(group.items)}`;
}

/** The source each table goes under: the name a call writes, or the one the person gave to its group. */
export function finalSource(item: MissingSource, names: ReadonlyMap<string, string>): string {
  return isHandWritten(item) ? (names.get(item.source) ?? item.source) : item.source;
}

export interface FileGroup {
  source: string;
  items: MissingSource[];
}

/** The tables that share a source, in the order they were first listed: a source is declared in one file. */
export function fileGroups(chosen: readonly MissingSource[], names: ReadonlyMap<string, string>): FileGroup[] {
  const groups = new Map<string, MissingSource[]>();
  for (const item of chosen) {
    const source = finalSource(item, names);
    groups.set(source, [...(groups.get(source) ?? []), item]);
  }
  return [...groups].map(([source, items]) => ({ source, items }));
}

/** The file a group needs no question for: every table suggests the same one, or exactly one file already declares the source. */
export function knownFile(group: FileGroup, sourceFiles: readonly SourceFile[]): string | undefined {
  const suggested = new Set(group.items.map((item) => item.suggestedFile));
  const [only] = [...suggested];
  if (suggested.size === 1 && typeof only === "string") return only;
  const declaring = sourceFiles.filter((file) => file.sources.includes(group.source));
  return declaring.length === 1 ? declaring[0].file : undefined;
}

export type FileChoice = { kind: "file"; file: string; label: string; description: string } | { kind: "new"; label: string; description: string };

/** The files to pick from: the ones a table suggests first, then the project's other sources files, then *New file…*. */
export function fileChoices(group: FileGroup, sourceFiles: readonly SourceFile[]): FileChoice[] {
  const suggested = new Set(group.items.map((item) => item.suggestedFile).filter((file): file is string => typeof file === "string"));
  const ordered = [...sourceFiles.filter((file) => suggested.has(file.file)), ...sourceFiles.filter((file) => !suggested.has(file.file))];
  return [
    ...ordered.map((file): FileChoice => ({
      kind: "file",
      file: file.file,
      label: pickText(file.file, 120),
      description: file.sources.length === 0 ? "" : `declares ${listText(file.sources, 3)}`,
    })),
    { kind: "new", label: NEW_FILE, description: "a new YAML file in the project" },
  ];
}

export function fileTitle(group: FileGroup): string {
  return `dbt S2: which file declares the source ${plainText(group.source)}?`;
}

export function filePlaceholder(group: FileGroup): string {
  return `For ${tablesText(group.items)}`;
}

/** The items to plan, from the tables the person ticked and what they answered; undefined when a source has no file. */
export function sourcesToAdd(chosen: readonly MissingSource[], names: ReadonlyMap<string, string>, files: ReadonlyMap<string, string>): SourceToAdd[] | undefined {
  const items: SourceToAdd[] = [];
  for (const item of chosen) {
    const source = finalSource(item, names);
    const file = files.get(source);
    if (file === undefined) return undefined;
    items.push({ source, table: item.table, ...(item.database === null ? {} : { database: item.database }), file });
  }
  return items;
}

// ---- Afterwards ----------------------------------------------------------------------

/** The most models *Use source() in …* converts in one preview. */
export const MOST_MODELS_AT_ONCE = 50;

export interface ModelsToConvert {
  uris: string[];
  /** There are readers the server did not list, or more than `MOST_MODELS_AT_ONCE`. */
  atLeast: boolean;
}

/** The models that read the tables written by hand that were declared: they can call `source()` now. */
export function modelsToConvert(added: readonly MissingSource[]): ModelsToConvert {
  const uris = new Set<string>();
  let atLeast = false;
  for (const item of added) {
    if (!isHandWritten(item)) continue;
    for (const place of item.readBy) if (/\.sql$/i.test(place.uri.replace(/[?#][\s\S]*$/, ""))) uris.add(place.uri);
    if (item.readers > item.readBy.length) atLeast = true;
  }
  const all = [...uris];
  return { uris: all.slice(0, MOST_MODELS_AT_ONCE), atLeast: atLeast || all.length > MOST_MODELS_AT_ONCE };
}

/** The button after tables written by hand were declared. */
export function useSourceButton(models: Pick<ModelsToConvert, "uris" | "atLeast">): string {
  return `Use source() in ${models.atLeast ? "at least " : ""}${plural(models.uris.length, "model")}`;
}

/** The files that were left unsaved, by their names: they had changes of the person's own, or could not be saved. */
export function notSavedText(files: readonly string[]): string {
  const names = files.map((file) => {
    const last = file.replace(/[?#][\s\S]*$/, "").split("/").pop() ?? file;
    try {
      return decodeURIComponent(last);
    } catch {
      return last;
    }
  });
  const one = names.length === 1;
  return `${listText(names, 2)} ${one ? "is" : "are"} not saved. Save ${one ? "it" : "them"} so that dbt S2 reads the new sources.`;
}

/** What the server says it did, with what the editor could not do after it. */
export function closingText(message: string, unsaved: readonly string[]): string {
  return [message.trim(), unsaved.length > 0 ? notSavedText(unsaved) : ""].filter((part) => part !== "").join(" ");
}

// ---- Waiting for the project to be read again ----------------------------------------

/** How long a conversion waits for the server to read the sources that were just saved. */
export const READ_TIMEOUT_MS = 30_000;
export const READING_SOURCES = "dbt S2: reading the new sources";
export const READ_TIMED_OUT = "dbt S2 has not finished reading the new sources, so nothing was converted. Run Convert to dbt Model again once the status bar says the project is read.";
export const READ_FAILED = "dbt S2 could not read the project with the new sources, so nothing was converted. Fix what Problems shows, then run Convert to dbt Model again.";

export type ReadOutcome = "read" | "failed" | "timeout";

/**
 * Whether the project was read again since `before`, the status the server had when the files were saved: a status that
 * is another one and says the project is ready. A project that is stale, or in error, was read without the new sources.
 */
export function readSince(before: object | undefined, now: { phase: StatusPhase } | undefined): "waiting" | "read" | "failed" {
  if (now === undefined || now === before) return "waiting";
  if (now.phase === "ready") return "read";
  if (now.phase === "stale" || now.phase === "error" || now.phase === "packagesMissing") return "failed";
  return "waiting";
}
