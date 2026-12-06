// Protocol of L2 and L3 written by hand until the server's export holds it; then this file goes.

import type { TextEdit } from "vscode-languageclient/node";

export const EDITOR_OPTIONS = "dbtS2/editorOptions";
export const FORMAT_DOCUMENT = "dbtS2/formatDocument";

/** `initializationOptions.editor`, and the params of `dbtS2/editorOptions`. */
export interface EditorOptions {
  completion: { modelsAsRef: boolean };
  format: { sqlfmtPath: string; sqlfmtArgs: string[] };
  inlayHints: { starColumns: boolean };
}

export interface FormatDocumentParams {
  uri: string;
  /** Format on save: the server gives sqlfmt less time. */
  onSave: boolean;
}

export type FormatDocumentResult =
  | { outcome: "formatted"; edits: TextEdit[] }
  | { outcome: "unchanged" }
  | { outcome: "notFormatted"; message: string };
