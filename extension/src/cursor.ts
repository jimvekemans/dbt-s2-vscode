// The column under the cursor, asked of the server.

import * as vscode from "vscode";
import { noLineageOf } from "./bridge";
import type { ColumnAt } from "./generated/ColumnAt";
import type { ColumnRef } from "./generated/ColumnRef";
import type { DocumentPosition } from "./generated/DocumentPosition";
import { COLUMN_AT } from "./generated/methods";
import type { NoLineage } from "./generated/NoLineage";
import type { ProjectServer, Projects } from "./projects";

export interface CursorColumn {
  server: ProjectServer;
  at: ColumnAt;
  noLineage?: undefined;
}

/** The cursor's file has no lineage. */
export interface CursorWithoutLineage {
  server: ProjectServer;
  at?: undefined;
  noLineage: NoLineage;
}

/** Undefined off a column, or when the server cannot answer. */
export async function columnAtCursor(
  projects: Projects,
  editor: vscode.TextEditor | undefined,
): Promise<CursorColumn | CursorWithoutLineage | undefined> {
  if (!editor) return undefined;
  const server = projects.forUri(editor.document.uri);
  if (!server || !server.running) return undefined;
  const position = editor.selection.active;
  const params: DocumentPosition = {
    textDocument: { uri: editor.document.uri.toString() },
    position: { line: position.line, character: position.character },
  };
  let at: ColumnAt | null;
  try {
    at = await server.request<ColumnAt | null>(COLUMN_AT, params);
  } catch (error) {
    const noLineage = noLineageOf(error);
    return noLineage ? { server, noLineage } : undefined;
  }
  return at && at.columns.length > 0 ? { server, at } : undefined;
}

/** One column to act on; asks when the cursor is on a step fed by several. */
export async function pickOneColumn(at: ColumnAt, purpose: string): Promise<ColumnRef | undefined> {
  if (at.columns.length === 1) return at.columns[0];
  const picked = await vscode.window.showQuickPick(
    at.columns.map((column) => ({ label: `${column.display}.${column.column}`, column })),
    { title: `${at.name} comes from ${at.columns.length} columns: ${purpose}` },
  );
  return picked?.column;
}

export async function openLocation(uri: string, line?: number, character = 0, beside = false): Promise<void> {
  const target = vscode.Uri.parse(uri);
  const options: vscode.TextDocumentShowOptions = { preview: true, viewColumn: beside ? vscode.ViewColumn.Beside : undefined };
  if (line !== undefined) {
    const at = new vscode.Position(line, character);
    options.selection = new vscode.Range(at, at);
  }
  await vscode.window.showTextDocument(target, options);
}
