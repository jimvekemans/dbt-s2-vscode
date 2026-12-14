// Convert to dbt Model's words, the place a model made from scratch SQL goes to, and the one edit of many models.
// No `vscode` import: unit-tested. The tables come from the server's reading of a file: only a name that is two plain
// names is shown or passed on.

import * as path from "node:path";
import type { ChangeAnnotation, WorkspaceEdit } from "vscode-languageserver-protocol";
import { count, parseTable, plainText, type TableName } from "./sourcesText";
import { plural } from "./words";

export const CONVERT_TO_MODEL_COMMAND = "dbtS2.convertToModel";
export const ADD_AS_SOURCES = "Add as Sources…";

export const NOT_A_SQL_FILE = "Convert to dbt Model works on SQL: open the query to convert first.";

// ---- Tables the project does not have ------------------------------------------------

/** The most names the sentence gives; the rest are counted. */
export const MOST_TABLES_NAMED = 3;

/** The tables of `database.table` that are two plain names; the server's other texts are not passed on. */
export function readTables(tables: readonly string[]): TableName[] {
  return tables.flatMap((text) => {
    const table = parseTable(text);
    return table === undefined ? [] : [table];
  });
}

/** `2 tables are not in the project: raw.a, raw.b.`; at most three names, then `and N more`; undefined for none. */
export function unknownTablesText(tables: readonly string[]): string | undefined {
  if (tables.length === 0) return undefined;
  const shown = readTables(tables)
    .slice(0, MOST_TABLES_NAMED)
    .map((table) => `${table.database}.${table.table}`);
  const more = tables.length - shown.length;
  const names = shown.length === 0 ? "" : `: ${shown.join(", ")}${more > 0 ? ` and ${count(more)} more` : ""}`;
  return `${plural(tables.length, "table")} ${tables.length === 1 ? "is" : "are"} not in the project${names}.`;
}

/** What the server says it did, and which tables the project does not have. */
export function convertText(message: string, tables: readonly string[]): string {
  return [message.trim(), unknownTablesText(tables) ?? ""].filter((part) => part !== "").join(" ");
}

// ---- Which file is SQL ---------------------------------------------------------------

/** An untitled editor that holds SQL, or a file that ends in `.sql`. */
export function isSqlDocument(document: { scheme: string; path: string; languageId: string | undefined }): boolean {
  if (document.scheme === "untitled") return document.languageId === undefined || document.languageId === "sql" || document.languageId === "jinja-sql";
  return /\.sql$/i.test(document.path);
}

// ---- Where scratch SQL becomes a model -----------------------------------------------

export const DEFAULT_MODEL_NAME = "new_model.sql";
export const SAVE_TITLE = "dbt S2: save the model as";
export const SAVE_LABEL = "Create Model";
export const SQL_FILES = "SQL";
export const CREATE_ANYWAY = "Create Anyway";
export const REPLACE = "Replace";

/** The name the dialog starts with: the file's own for a `.sql` file, else `new_model.sql`. */
export function defaultModelName(document: { scheme: string; path: string }): string {
  if (document.scheme === "untitled") return DEFAULT_MODEL_NAME;
  const name = path.posix.basename(document.path);
  return /\.sql$/i.test(name) && name.length > 4 ? name : DEFAULT_MODEL_NAME;
}

/** The file the dialog starts at: the project's first folder of models. */
export function startFile(projectDir: string, folders: readonly string[], name: string): string {
  return path.join(projectDir, folders[0] ?? "models", name);
}

export function isInModelFolder(file: string, projectDir: string, folders: readonly string[]): boolean {
  return folders.some((folder) => {
    const relative = path.relative(path.resolve(projectDir, folder), file);
    return relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
  });
}

/** A model is a `.sql` file: the name the person gave, with the extension when it was left out. */
export function withSqlExtension(file: string): string {
  return /\.sql$/i.test(file) ? file : `${file}.sql`;
}

export function outsideModelFolders(name: string): string {
  return `${plainText(name)} is not in a model folder of the project, so dbt will not read it as a model. Create it anyway?`;
}

export function replaceQuestion(name: string): string {
  return `${plainText(name)} already exists. Replace it?`;
}

export function couldNotCreate(name: string): string {
  return `dbt S2 could not create ${plainText(name)}.`;
}

/** After the model was written: its name, then what the server says it did. */
export function createdText(name: string, message: string): string {
  return [`Created ${plainText(name)}.`, message.trim()].filter((part) => part !== "").join(" ");
}

// ---- Many models in one preview ------------------------------------------------------

/** The status bar's line while the server reads a file for the conversion. */
export const CONVERTING = "dbt S2: converting to ref() and source()";

export function convertingModels(models: number): string {
  return `dbt S2: converting ${plural(models, "model")}`;
}

/** Which model of the many the progress is at. */
export function convertStep(done: number, total: number): string {
  return `${done} of ${total}`;
}

export function previewTitle(models: number): string {
  return `Write ref() and source() in ${plural(models, "model")}`;
}

export function nothingConverted(models: number): string {
  return `Nothing was converted in ${plural(models, "model")}. Run Convert to dbt Model on ${models === 1 ? "it" : "one of them"} to see why.`;
}

export function convertedModels(places: number, models: number, left: number): string {
  const done = `Wrote ${plural(places, "place")} as ref() or source() in ${plural(models, "model")}.`;
  return left === 0 ? done : `${done} ${plural(left, "model")} had nothing to convert or could not be converted.`;
}

/** The annotation of the merged edit that stands for the whole change; the preview takes its title from it. */
export const MERGED_ANNOTATION = "dbt-s2-convert";

type Change = NonNullable<WorkspaceEdit["documentChanges"]>[number];

/** The edit the server planned, when it has the shape the preview needs: its changes by document. */
export function readEdit(value: unknown): WorkspaceEdit | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
  const { documentChanges, changeAnnotations } = value as WorkspaceEdit;
  if (!Array.isArray(documentChanges) || documentChanges.length === 0) return undefined;
  if (changeAnnotations !== undefined && (typeof changeAnnotations !== "object" || changeAnnotations === null)) return undefined;
  return value as WorkspaceEdit;
}

function withAnnotation(change: Change, rename: (id: string) => string): Change {
  if ("textDocument" in change) {
    return { ...change, edits: change.edits.map((edit) => ("annotationId" in edit ? { ...edit, annotationId: rename(edit.annotationId) } : edit)) };
  }
  if ("annotationId" in change && typeof change.annotationId === "string") return { ...change, annotationId: rename(change.annotationId) };
  return change;
}

/**
 * One edit from several the server planned, one for each model, to be previewed once. Each keeps its own group in the
 * preview: the ids of the annotations are numbered, because the server gives every edit the same id.
 */
export function mergeEdits(edits: readonly WorkspaceEdit[], title: string): WorkspaceEdit {
  const documentChanges: Change[] = [];
  const changeAnnotations: Record<string, ChangeAnnotation> = { [MERGED_ANNOTATION]: { label: title, needsConfirmation: true } };
  edits.forEach((edit, index) => {
    const rename = (id: string) => `${id}-${index + 1}`;
    for (const change of edit.documentChanges ?? []) documentChanges.push(withAnnotation(change, rename));
    for (const [id, annotation] of Object.entries(edit.changeAnnotations ?? {})) changeAnnotations[rename(id)] = annotation;
  });
  return { documentChanges, changeAnnotations };
}
