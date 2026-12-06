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
