// The preview of a rename that leaves the file, as VS Code shows it. VS Code opens its preview
// when an edit needs confirmation, but leaves every such edit unchecked; so the edits the
// server asks to confirm are checked here, and the places the rename leaves to the user stand
// in the preview as empty, unchecked edits that need confirmation.

import type { ChangeAnnotation, TextDocumentEdit, WorkspaceEdit } from "vscode-languageserver-protocol";
import type { ChangePlacesParams } from "./generated/ChangePlacesParams";

const isTextDocumentEdit = (change: unknown): change is TextDocumentEdit =>
  typeof change === "object" && change !== null && "textDocument" in change;

const isCreation = (change: unknown, uri: string): boolean =>
  typeof change === "object" && change !== null && "kind" in change && change.kind === "create" && "uri" in change && change.uri === uri;

const RENAME_NOTE = "This line changes nothing: the checked edits are the rename.";

/** `edit` as VS Code should preview it; unchanged when nothing needs confirmation. */
export function prepareVsCodePreview(edit: WorkspaceEdit, places: ChangePlacesParams | undefined, note: string = RENAME_NOTE): WorkspaceEdit {
  const annotations = edit.changeAnnotations ?? {};
  const confirmed = Object.entries(annotations).filter(([, annotation]) => annotation.needsConfirmation);
  if (confirmed.length === 0) return edit;
  const changeAnnotations: Record<string, ChangeAnnotation> = {};
  for (const [id, annotation] of Object.entries(annotations)) changeAnnotations[id] = { ...annotation, needsConfirmation: false };
  const title = confirmed[0][1].label;
  const left = places?.title === title ? [...places.byHand.map((p) => ["Change by hand", p] as const), ...places.lookAt.map((p) => ["Look at", p] as const)] : [];
  const documentChanges = [...(edit.documentChanges ?? [])];
  const empty = (uri: string, line: number, character: number, annotationId: string): TextDocumentEdit => ({
    textDocument: { uri, version: null },
    edits: [{ range: { start: { line, character }, end: { line, character } }, newText: "", annotationId }],
  });
  left.forEach(([what, place], i) => {
    const id = `dbt-s2-left-${i}`;
    changeAnnotations[id] = { label: `${what}: ${place.place}`, description: place.reason, needsConfirmation: true };
    documentChanges.unshift(empty(place.uri, place.range.start.line, place.range.start.character, id));
  });
  if (left.length === 0) {
    const first = documentChanges.find(isTextDocumentEdit);
    const start = first?.edits[0]?.range.start;
    if (first && start) {
      changeAnnotations["dbt-s2-review"] = { label: title, description: note, needsConfirmation: true };
      // A file the edit creates is edited only after it exists: the review line goes right behind its creation.
      const creation = documentChanges.findIndex((change) => isCreation(change, first.textDocument.uri));
      documentChanges.splice(creation + 1, 0, empty(first.textDocument.uri, start.line, start.character, "dbt-s2-review"));
    }
  }
  return { ...edit, documentChanges, changeAnnotations };
}
