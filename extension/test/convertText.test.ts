// Runs as out/test/convertText.test.mjs.
import assert from "node:assert/strict";
import * as path from "node:path";
import test from "node:test";
import type { WorkspaceEdit } from "vscode-languageserver-protocol";
import {
  CONVERTING,
  CREATE_ANYWAY,
  DEFAULT_MODEL_NAME,
  MERGED_ANNOTATION,
  MOST_TABLES_NAMED,
  REPLACE,
  SAVE_LABEL,
  SAVE_TITLE,
  SQL_FILES,
  convertStep,
  convertText,
  convertedModels,
  convertingModels,
  couldNotCreate,
  createdText,
  defaultModelName,
  isInModelFolder,
  isSqlDocument,
  mergeEdits,
  nothingConverted,
  outsideModelFolders,
  previewTitle,
  readEdit,
  readTables,
  replaceQuestion,
  startFile,
  unknownTablesText,
  withSqlExtension,
} from "../src/convertText";
import { modelFolders } from "../src/jinjaSql";
import { prepareVsCodePreview } from "../src/renamePreview";

// ---- Tables the project does not have ------------------------------------------------

test("the tables a file reads that the project does not have are told with their names", () => {
  assert.equal(unknownTablesText([]), undefined);
  assert.equal(unknownTablesText(["raw.a"]), "1 table is not in the project: raw.a.");
  assert.equal(unknownTablesText(["raw.a", "raw.b"]), "2 tables are not in the project: raw.a, raw.b.");
  assert.equal(unknownTablesText(["raw.a", "raw.b", "raw.c"]), "3 tables are not in the project: raw.a, raw.b, raw.c.");
  assert.equal(MOST_TABLES_NAMED, 3);
});

test("a long list names the first three and counts the rest", () => {
  assert.equal(unknownTablesText(["raw.a", "raw.b", "raw.c", "raw.d"]), "4 tables are not in the project: raw.a, raw.b, raw.c and 1 more.");
  const many = Array.from({ length: 1200 }, (_, i) => `raw.t${i}`);
  assert.equal(unknownTablesText(many), "1,200 tables are not in the project: raw.t0, raw.t1, raw.t2 and 1,197 more.");
});

test("a name that is not two plain names is counted and never shown", () => {
  const hostile = ["raw.`x`", "[a](https://example.com).b", "a.b.c", "raw.or\nders", "raw.‮orders", "$(x).y", `${"x".repeat(300)}.t`, "x"];
  assert.equal(unknownTablesText(hostile), `${hostile.length} tables are not in the project.`);
  assert.equal(unknownTablesText(["raw.a", "raw.`x`", "raw.b"]), "3 tables are not in the project: raw.a, raw.b and 1 more.");
  assert.equal(unknownTablesText(["raw.`x`", "raw.a"]), "2 tables are not in the project: raw.a and 1 more.");
  assert.equal(unknownTablesText(["raw.`x`"]), "1 table is not in the project.");
  for (const text of hostile) assert.doesNotMatch(unknownTablesText([text]) ?? "", /[`\[\]$\n‮]/);
});

test("only the tables that are two plain names go to the questions", () => {
  assert.deepEqual(readTables(["raw.a", "raw.`x`", "shop.b", "x", " raw.c"]), [
    { database: "raw", table: "a" },
    { database: "shop", table: "b" },
  ]);
  assert.deepEqual(readTables([]), []);
});

test("the sentence after a conversion is the server's, then the tables", () => {
  assert.equal(convertText("Wrote 2 places as ref() and source().", ["raw.a"]), "Wrote 2 places as ref() and source(). 1 table is not in the project: raw.a.");
  assert.equal(convertText("Wrote 2 places.", []), "Wrote 2 places.");
  assert.equal(convertText("", ["raw.a", "raw.b"]), "2 tables are not in the project: raw.a, raw.b.");
  assert.equal(convertText("  Nothing to convert.  ", []), "Nothing to convert.");
});

// ---- Which document ------------------------------------------------------------------

test("SQL is a file that ends in .sql, or an untitled editor in a SQL language", () => {
  assert.equal(isSqlDocument({ scheme: "file", path: "/w/shop/models/orders.sql", languageId: "jinja-sql" }), true);
  assert.equal(isSqlDocument({ scheme: "file", path: "/w/shop/models/ORDERS.SQL", languageId: "sql" }), true);
  assert.equal(isSqlDocument({ scheme: "untitled", path: "Untitled-1", languageId: "sql" }), true);
  assert.equal(isSqlDocument({ scheme: "untitled", path: "Untitled-1", languageId: "jinja-sql" }), true);
  assert.equal(isSqlDocument({ scheme: "untitled", path: "Untitled-1", languageId: undefined }), true);
  assert.equal(isSqlDocument({ scheme: "untitled", path: "Untitled-1", languageId: "plaintext" }), false);
  assert.equal(isSqlDocument({ scheme: "file", path: "/w/shop/models/schema.yml", languageId: "yaml" }), false);
  assert.equal(isSqlDocument({ scheme: "file", path: "/w/shop/models/orders.sql.bak", languageId: "sql" }), false);
});

// ---- Where scratch SQL becomes a model -----------------------------------------------

test("the dialog starts with the file's own name, or new_model.sql", () => {
  assert.equal(defaultModelName({ scheme: "untitled", path: "Untitled-1" }), DEFAULT_MODEL_NAME);
  assert.equal(DEFAULT_MODEL_NAME, "new_model.sql");
  assert.equal(defaultModelName({ scheme: "file", path: "/w/shop/analyses/late_orders.sql" }), "late_orders.sql");
  assert.equal(defaultModelName({ scheme: "file", path: "/w/shop/analyses/.sql" }), DEFAULT_MODEL_NAME);
  assert.equal(defaultModelName({ scheme: "file", path: "/w/shop/notes.txt" }), DEFAULT_MODEL_NAME);
});

test("the dialog starts in the project's first folder of models", () => {
  assert.equal(startFile("/w/shop", ["models", "more"], "x.sql"), path.join("/w/shop", "models", "x.sql"));
  assert.equal(startFile("/w/shop", ["src/sql", "models"], "x.sql"), path.join("/w/shop", "src/sql", "x.sql"));
  assert.equal(startFile("/w/shop", [], "x.sql"), path.join("/w/shop", "models", "x.sql"));
});

test("the folders of models are what dbt_project.yml says, and models when it says nothing", () => {
  assert.deepEqual(modelFolders(undefined), ["models"]);
  assert.deepEqual(modelFolders("name: shop\n"), ["models"]);
  assert.deepEqual(modelFolders("name: shop\nmodel-paths: [\"sql\", 'more/sql']\nmacro-paths: [\"m\"]\n"), ["sql", "more/sql"]);
  assert.deepEqual(modelFolders("model-paths:\n  - one\n  - two # the second\nseed-paths: [s]\n"), ["one", "two"]);
  assert.deepEqual(modelFolders("source-paths: [old]\n"), ["old"], "the name before dbt 1.0");
  assert.deepEqual(modelFolders("model-paths: []\n"), ["models"]);
});

test("a file is in a model folder when it lies below one", () => {
  const inside = (file: string, folders = ["models"]) => isInModelFolder(file, "/w/shop", folders);
  assert.equal(inside("/w/shop/models/x.sql"), true);
  assert.equal(inside("/w/shop/models/marts/x.sql"), true);
  assert.equal(inside("/w/shop/models"), false, "the folder itself is no file");
  assert.equal(inside("/w/shop/analyses/x.sql"), false);
  assert.equal(inside("/w/shop/models_old/x.sql"), false, "a name that only starts like it");
  assert.equal(inside("/w/shop/models/../analyses/x.sql"), false);
  assert.equal(inside("/w/other/models/x.sql"), false);
  assert.equal(inside("/w/shop/sql/x.sql", ["models", "sql"]), true);
  assert.equal(inside("/elsewhere/models/x.sql", ["/elsewhere/models"]), true);
  assert.equal(inside("/w/shop/models/x.sql", []), false);
});

test("a model is a .sql file: the extension is added when the name has none", () => {
  assert.equal(withSqlExtension("/w/shop/models/x"), "/w/shop/models/x.sql");
  assert.equal(withSqlExtension("/w/shop/models/x.sql"), "/w/shop/models/x.sql");
  assert.equal(withSqlExtension("/w/shop/models/x.SQL"), "/w/shop/models/x.SQL");
  assert.equal(withSqlExtension("/w/shop/models/x.v2"), "/w/shop/models/x.v2.sql");
});

test("the words of saving a model", () => {
  assert.equal(SAVE_TITLE, "dbt S2: save the model as");
  assert.equal(SAVE_LABEL, "Create Model");
  assert.equal(SQL_FILES, "SQL");
  assert.equal(CREATE_ANYWAY, "Create Anyway");
  assert.equal(REPLACE, "Replace");
  assert.equal(outsideModelFolders("x.sql"), "x.sql is not in a model folder of the project, so dbt will not read it as a model. Create it anyway?");
  assert.equal(replaceQuestion("x.sql"), "x.sql already exists. Replace it?");
  assert.equal(couldNotCreate("x.sql"), "dbt S2 could not create x.sql.");
  assert.equal(createdText("x.sql", "Wrote 2 places as ref() and source()."), "Created x.sql. Wrote 2 places as ref() and source().");
  assert.equal(createdText("x.sql", " "), "Created x.sql.");
});

test("a file's name in a message is plain text", () => {
  const hostile = "a‮\n`b`.sql";
  assert.equal(outsideModelFolders(hostile), "a 'b'.sql is not in a model folder of the project, so dbt will not read it as a model. Create it anyway?");
  assert.equal(replaceQuestion(hostile), "a 'b'.sql already exists. Replace it?");
  assert.equal(createdText(hostile, "Done."), "Created a 'b'.sql. Done.");
  assert.equal(couldNotCreate(hostile), "dbt S2 could not create a 'b'.sql.");
});

// ---- Many models in one preview ------------------------------------------------------

test("the words of converting several models, with their plural forms", () => {
  assert.equal(convertingModels(1), "dbt S2: converting 1 model");
  assert.equal(convertingModels(12), "dbt S2: converting 12 models");
  assert.equal(convertStep(3, 12), "3 of 12");
  assert.equal(CONVERTING, "dbt S2: converting to ref() and source()");
  assert.equal(previewTitle(1), "Write ref() and source() in 1 model");
  assert.equal(previewTitle(3), "Write ref() and source() in 3 models");
  assert.equal(nothingConverted(1), "Nothing was converted in 1 model. Run Convert to dbt Model on it to see why.");
  assert.equal(nothingConverted(4), "Nothing was converted in 4 models. Run Convert to dbt Model on one of them to see why.");
  assert.equal(convertedModels(1, 1, 0), "Wrote 1 place as ref() or source() in 1 model.");
  assert.equal(convertedModels(7, 3, 0), "Wrote 7 places as ref() or source() in 3 models.");
  assert.equal(convertedModels(7, 3, 1), "Wrote 7 places as ref() or source() in 3 models. 1 model had nothing to convert or could not be converted.");
  assert.equal(convertedModels(7, 3, 2), "Wrote 7 places as ref() or source() in 3 models. 2 models had nothing to convert or could not be converted.");
});

const modelEdit = (file: string, label = `Wrote 1 place in ${file}`): WorkspaceEdit => ({
  documentChanges: [
    {
      textDocument: { uri: `file:///w/shop/models/${file}`, version: 3 },
      edits: [
        {
          range: { start: { line: 4, character: 5 }, end: { line: 4, character: 15 } },
          newText: "{{ source('raw', 'orders') }}",
          annotationId: "dbt-s2-change",
        },
      ],
    },
  ],
  changeAnnotations: { "dbt-s2-change": { label, needsConfirmation: true, description: "1 change" } },
});

test("an edit is read only when it has changes by document", () => {
  const edit = modelEdit("a.sql");
  assert.equal(readEdit(edit), edit);
  for (const bad of [null, undefined, 0, "edit", [], {}, { documentChanges: [] }, { documentChanges: "x" }, { documentChanges: [{}], changeAnnotations: 5 }, { changes: { "file:///x": [] } }]) {
    assert.equal(readEdit(bad), undefined, JSON.stringify(bad));
  }
});

test("the edits of several models are one edit, and each model keeps its own group in the preview", () => {
  const first = modelEdit("a.sql", "Wrote 1 place in a.sql");
  const second = modelEdit("b.sql", "Wrote 1 place in b.sql");
  const before = JSON.stringify([first, second]);
  const merged = mergeEdits([first, second], "Write ref() and source() in 2 models");
  assert.equal(JSON.stringify([first, second]), before, "the edits handed in are not changed");
  assert.equal(merged.documentChanges?.length, 2);
  const annotationsOf = (change: unknown) => ((change as { edits: { annotationId: string }[] }).edits).map((edit) => edit.annotationId);
  assert.deepEqual(annotationsOf(merged.documentChanges?.[0]), ["dbt-s2-change-1"]);
  assert.deepEqual(annotationsOf(merged.documentChanges?.[1]), ["dbt-s2-change-2"]);
  assert.deepEqual(Object.keys(merged.changeAnnotations ?? {}), [MERGED_ANNOTATION, "dbt-s2-change-1", "dbt-s2-change-2"]);
  assert.equal(merged.changeAnnotations?.["dbt-s2-change-1"]?.label, "Wrote 1 place in a.sql");
  assert.equal(merged.changeAnnotations?.["dbt-s2-change-2"]?.label, "Wrote 1 place in b.sql");
  assert.equal(merged.changeAnnotations?.[MERGED_ANNOTATION]?.label, "Write ref() and source() in 2 models");
  const first0 = merged.documentChanges?.[0] as { textDocument: { uri: string; version: number }; edits: { newText: string }[] };
  assert.equal(first0.textDocument.uri, "file:///w/shop/models/a.sql");
  assert.equal(first0.textDocument.version, 3, "the version the server saw is kept: a changed file is not edited");
  assert.equal(first0.edits[0].newText, "{{ source('raw', 'orders') }}");
});

test("the annotation of a resource operation is numbered too, and an edit without annotations is merged as it is", () => {
  const create: WorkspaceEdit = {
    documentChanges: [{ kind: "create", uri: "file:///w/shop/models/new.sql", annotationId: "dbt-s2-change" }, { textDocument: { uri: "file:///w/shop/models/x.sql", version: null }, edits: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: "x" }] }],
    changeAnnotations: { "dbt-s2-change": { label: "L", needsConfirmation: true } },
  };
  const merged = mergeEdits([create, { documentChanges: [{ kind: "create", uri: "file:///w/shop/models/other.sql" }] }], "T");
  assert.deepEqual((merged.documentChanges?.[0] as { annotationId: string }).annotationId, "dbt-s2-change-1");
  assert.equal("annotationId" in (merged.documentChanges?.[2] as object), false);
  assert.deepEqual(Object.keys(merged.changeAnnotations ?? {}), [MERGED_ANNOTATION, "dbt-s2-change-1"]);
  assert.deepEqual(mergeEdits([], "T"), { documentChanges: [], changeAnnotations: { [MERGED_ANNOTATION]: { label: "T", needsConfirmation: true } } });
});

test("the preview of the merged edit has one review line that carries the merged title, and every model's edits are checked", () => {
  const merged = mergeEdits([modelEdit("a.sql"), modelEdit("b.sql")], "Write ref() and source() in 2 models");
  const shown = prepareVsCodePreview(merged, undefined, "This line changes nothing: the checked edits are the refactoring.");
  const confirmed = Object.entries(shown.changeAnnotations ?? {}).filter(([, annotation]) => annotation.needsConfirmation);
  assert.deepEqual(confirmed.map(([id]) => id), ["dbt-s2-review"], "only the review line asks, so the edits are checked");
  assert.equal(shown.changeAnnotations?.["dbt-s2-review"]?.label, "Write ref() and source() in 2 models");
  assert.equal(shown.documentChanges?.length, 3, "the review line, then the two models");
  assert.equal(shown.changeAnnotations?.["dbt-s2-change-1"]?.needsConfirmation, false);
  assert.equal(shown.changeAnnotations?.["dbt-s2-change-2"]?.needsConfirmation, false);
});
