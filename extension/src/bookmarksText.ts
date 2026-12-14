// Query bookmarks: a statement dbt S2 sent, kept under a name. The list, its limits, its words.
// No `vscode` import: unit-tested.

import type { PreviewResult } from "./generated/PreviewResult";
import type { RenderVariantName } from "./generated/RenderVariantName";

export interface Bookmark {
  id: string;
  name: string;
  /** The statement as it was sent, as *Open SQL* shows it. */
  sql: string;
  model: string;
  cte: string | null;
  target: string;
  variant: RenderVariantName;
  /** ISO 8601. */
  savedAt: string;
}

/** The bookmarks of each project, by its folder. Workspace state only: a bookmark is one person's, and a repository carries none. */
export type BookmarkStore = Record<string, Bookmark[]>;

export const MOST_BOOKMARKS = 200;
export const MOST_SQL_BYTES = 256 * 1024;
const MOST_NAME_CHARS = 120;

export const OPEN = "Open";
export const COPY_SQL = "Copy SQL";
export const RENAME = "Rename";
export const DELETE = "Delete";
export const BOOKMARK_ACTIONS = [OPEN, COPY_SQL, RENAME, DELETE] as const;

export const NOTHING_TO_BOOKMARK = "dbt S2: the Results panel shows no statement to bookmark. Preview a model or run a statement first.";
export const NAME_PROMPT = "A name for this query";
export const NAME_NEEDED = "A bookmark needs a name.";

export function noBookmarks(project: string): string {
  return `No query of ${project} is bookmarked yet. Bookmark opens from the Results panel, beside Open SQL.`;
}

export function bookmarked(name: string): string {
  return `$(bookmark) Bookmarked ${name}`;
}

export function listFull(project: string): string {
  return `dbt S2 keeps ${MOST_BOOKMARKS} bookmarks for ${project}, and that many are there. Delete one in Show Bookmarks first.`;
}

export const SQL_TOO_LONG = `dbt S2 keeps a bookmark of at most ${MOST_SQL_BYTES / 1024} KB of SQL, and this statement is longer. Save it as a file instead.`;

export function deleteQuestion(name: string): string {
  return `Delete the bookmark ${name}?`;
}

/** One line, at most 120 characters; `undefined` for a name of white space only. */
export function standardizeName(raw: string): string | undefined {
  const name = raw.replace(/\s+/g, " ").trim().slice(0, MOST_NAME_CHARS).trimEnd();
  return name === "" ? undefined : name;
}

/** `stg_orders · dev`, with the CTE when one was previewed. */
export function defaultName(result: Pick<PreviewResult, "model" | "cte" | "target">): string {
  const scope = result.cte ? `${result.model}.${result.cte}` : result.model;
  return `${scope} · ${result.target}`;
}

export function prepareBookmark(result: PreviewResult & { sql: string }, name: string, id: string, savedAt: Date): Bookmark {
  return { id, name, sql: result.sql, model: result.model, cte: result.cte, target: result.target, variant: result.variant, savedAt: savedAt.toISOString() };
}

export type Added = { kind: "added"; bookmarks: Bookmark[] } | { kind: "refused"; reason: string };

/** The list with the bookmark first; refused when the list is full or the statement too long. */
export function addBookmark(bookmarks: readonly Bookmark[], bookmark: Bookmark, project: string): Added {
  if (new TextEncoder().encode(bookmark.sql).length > MOST_SQL_BYTES) return { kind: "refused", reason: SQL_TOO_LONG };
  if (bookmarks.length >= MOST_BOOKMARKS) return { kind: "refused", reason: listFull(project) };
  return { kind: "added", bookmarks: [bookmark, ...bookmarks] };
}

export function renameBookmark(bookmarks: readonly Bookmark[], id: string, name: string): Bookmark[] {
  return bookmarks.map((bookmark) => (bookmark.id === id ? { ...bookmark, name } : bookmark));
}

export function removeBookmark(bookmarks: readonly Bookmark[], id: string): Bookmark[] {
  return bookmarks.filter((bookmark) => bookmark.id !== id);
}

const isText = (value: unknown): value is string => typeof value === "string";

function parseBookmark(raw: unknown): Bookmark | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const { id, name, sql, model, cte, target, variant, savedAt } = raw as Record<string, unknown>;
  if (!isText(id) || !isText(name) || !isText(sql) || !isText(model) || !isText(target) || !isText(savedAt)) return undefined;
  if (cte !== null && !isText(cte)) return undefined;
  if (variant !== "normal" && variant !== "fullRefresh") return undefined;
  return { id, name, sql, model, cte, target, variant, savedAt };
}

/** What the workspace state holds, read as bookmarks: an entry that is none is left out, never trusted. */
export function parseStored(raw: unknown): BookmarkStore {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return {};
  const store: BookmarkStore = {};
  for (const [folder, list] of Object.entries(raw)) {
    if (!Array.isArray(list)) continue;
    const bookmarks = list.map(parseBookmark).filter((bookmark): bookmark is Bookmark => bookmark !== undefined);
    if (bookmarks.length > 0) store[folder] = bookmarks.slice(0, MOST_BOOKMARKS);
  }
  return store;
}

/** The store with the list of one project replaced; a project without bookmarks has no entry. */
export function withBookmarks(store: BookmarkStore, folder: string, bookmarks: Bookmark[]): BookmarkStore {
  const { [folder]: _old, ...others } = store;
  return bookmarks.length === 0 ? others : { ...others, [folder]: bookmarks };
}

/** `12 Dec 2026, 14:02` in the time of this machine. */
function savedText(savedAt: string): string {
  const saved = new Date(savedAt);
  if (Number.isNaN(saved.getTime())) return "";
  return saved.toLocaleString("en-GB", { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit" });
}

export interface BookmarkPickItem {
  label: string;
  description: string;
  detail: string;
  bookmark: Bookmark;
}

/** The first line of the statement that says something, shortened. */
function firstLine(sql: string): string {
  const line = sql.split("\n").find((candidate) => candidate.trim() !== "") ?? "";
  const trimmed = line.trim();
  return trimmed.length > 100 ? `${trimmed.slice(0, 99)}…` : trimmed;
}

export function bookmarkPickItems(bookmarks: readonly Bookmark[]): BookmarkPickItem[] {
  return bookmarks.map((bookmark) => ({
    label: bookmark.name,
    description: [defaultName(bookmark), savedText(bookmark.savedAt)].filter((part) => part !== "").join(" · "),
    detail: firstLine(bookmark.sql),
    bookmark,
  }));
}

/** The text *Open* puts in a SQL document: where it came from, then the statement. A name is one line, so it cannot end the comment. */
export function bookmarkDocument(bookmark: Bookmark): string {
  const scope = bookmark.cte ? `${bookmark.cte} in ${bookmark.model}` : bookmark.model;
  const saved = savedText(bookmark.savedAt);
  const when = saved === "" ? "" : `, bookmarked ${saved}`;
  return `-- ${bookmark.name}\n-- What was sent for ${scope}, target ${bookmark.target}${when}.\n${bookmark.sql}\n`;
}
