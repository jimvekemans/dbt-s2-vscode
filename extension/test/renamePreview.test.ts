import assert from "node:assert/strict";
import { test } from "node:test";
import type { WorkspaceEdit } from "vscode-languageserver-protocol";
import type { ChangePlacesParams } from "../src/generated/ChangePlacesParams";
import { prepareVsCodePreview } from "../src/renamePreview";

const title = "Rename hub_customer.hub_customer_hkey to customer_hkey";
const at = (line: number, character: number) => ({ start: { line, character }, end: { line, character: character + 17 } });

const fromServer = (): WorkspaceEdit => ({
  documentChanges: [
    { textDocument: { uri: "file:///p/hub.sql", version: 3 }, edits: [{ range: at(0, 7), newText: "customer_hkey", annotationId: "dbt-s2-change" }] },
  ],
  changeAnnotations: { "dbt-s2-change": { label: title, needsConfirmation: true, description: "25 edits in 11 files" } },
});

const places: ChangePlacesParams = {
  title,
  edits: [],
  renamedFiles: [],
  byHand: [{ uri: "file:///p/orders.sql", range: at(2, 4), place: "models/orders.sql:3:5", reason: "The macro writes it." }],
  lookAt: [],
  notes: [],
};

test("the edits of a rename are checked in the preview, the places left are not", () => {
  const edit = prepareVsCodePreview(fromServer(), places);
  assert.equal(edit.changeAnnotations?.["dbt-s2-change"].needsConfirmation, false);
  assert.equal(edit.changeAnnotations?.["dbt-s2-change"].label, title);
  const left = edit.changeAnnotations?.["dbt-s2-left-0"];
  assert.deepEqual(left, { label: "Change by hand: models/orders.sql:3:5", description: "The macro writes it.", needsConfirmation: true });
  assert.equal(edit.documentChanges?.length, 2);
  assert.deepEqual(edit.documentChanges?.[0], {
    textDocument: { uri: "file:///p/orders.sql", version: null },
    edits: [{ range: { start: { line: 2, character: 4 }, end: { line: 2, character: 4 } }, newText: "", annotationId: "dbt-s2-left-0" }],
  });
});

test("without places, one empty edit opens the preview", () => {
  const edit = prepareVsCodePreview(fromServer(), undefined);
  const review = edit.changeAnnotations?.["dbt-s2-review"];
  assert.equal(review?.needsConfirmation, true);
  assert.equal(review?.label, title);
  assert.equal(edit.documentChanges?.length, 2);
});

test("an edit applied at once is left as it is", () => {
  const atOnce: WorkspaceEdit = { documentChanges: fromServer().documentChanges };
  assert.equal(prepareVsCodePreview(atOnce, places), atOnce);
});

test("the review line of an edit that only makes a new file stands behind the file's creation", () => {
  const made: WorkspaceEdit = {
    documentChanges: [
      { kind: "create", uri: "file:///p/models/sources.yml", options: { overwrite: false, ignoreIfExists: false }, annotationId: "dbt-s2-change" },
      { textDocument: { uri: "file:///p/models/sources.yml", version: null }, edits: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: "version: 2\n", annotationId: "dbt-s2-change" }] },
    ],
    changeAnnotations: { "dbt-s2-change": { label: "Declare raw.orders", needsConfirmation: true } },
  };
  const edit = prepareVsCodePreview(made, undefined, "Nothing changes here.");
  assert.equal(edit.documentChanges?.length, 3);
  assert.equal((edit.documentChanges?.[0] as { kind: string }).kind, "create", "the file is made before anything is edited in it");
  const review = edit.documentChanges?.[1] as { textDocument: { uri: string }; edits: { annotationId: string }[] };
  assert.equal(review.textDocument.uri, "file:///p/models/sources.yml");
  assert.equal(review.edits[0].annotationId, "dbt-s2-review");
  assert.equal(edit.changeAnnotations?.["dbt-s2-review"].description, "Nothing changes here.");
  assert.equal(edit.changeAnnotations?.["dbt-s2-change"].needsConfirmation, false);
});

test("the review line of an edit of a file and a new one stays in front", () => {
  const mixed: WorkspaceEdit = {
    documentChanges: [
      { textDocument: { uri: "file:///p/models/a.yml", version: 2 }, edits: [{ range: at(3, 0), newText: "x", annotationId: "dbt-s2-change" }] },
      { kind: "create", uri: "file:///p/models/b.yml", annotationId: "dbt-s2-change" },
      { textDocument: { uri: "file:///p/models/b.yml", version: null }, edits: [{ range: at(0, 0), newText: "y", annotationId: "dbt-s2-change" }] },
    ],
    changeAnnotations: { "dbt-s2-change": { label: "L", needsConfirmation: true } },
  };
  const edit = prepareVsCodePreview(mixed, undefined);
  assert.equal(edit.documentChanges?.length, 4);
  assert.equal((edit.documentChanges?.[0] as { textDocument: { uri: string } }).textDocument.uri, "file:///p/models/a.yml");
  assert.equal((edit.documentChanges?.[0] as { edits: { annotationId: string }[] }).edits[0].annotationId, "dbt-s2-review");
});
