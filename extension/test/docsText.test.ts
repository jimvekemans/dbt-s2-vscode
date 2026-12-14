import assert from "node:assert/strict";
import { test } from "node:test";
import {
  EMPTY_ACTIONS,
  MAX_COLUMNS_PER_SAVE,
  MAX_DESCRIPTION_BYTES,
  OVER_LIMIT,
  SAVE_MODEL_READ_ONLY,
  SAVE_OTHER_MODEL,
  TOO_MANY,
  byteLength,
  changeCount,
  changesOf,
  cleanDescription,
  counterText,
  describedCount,
  descriptionOverLimit,
  filterCountText,
  isListedUri,
  isSaveKey,
  listedUris,
  noticeView,
  parseDocsMessage,
  readSavedDrafts,
  rowsFor,
  saveLabel,
  saveProblem,
  saveRefusal,
  saveReadOnly,
  saveUnknownColumn,
  saveTitle,
  shareView,
  shortcutText,
  stateTone,
  STATE_HINTS,
  SAVED,
  STATE_LABELS,
  closingOfSave,
  docsFileKind,
  uriBase,
  visibleColumns,
  willBeWritten,
  withSaved,
  withoutConfirmation,
  type DocsNoticeWhy,
  type DocsView,
  type Draft,
} from "../src/docsText";
import type { DocColumn } from "../src/generated/DocColumn";
import type { ModelDocs } from "../src/generated/ModelDocs";

const column = (name: string, description: string, more: Partial<DocColumn> = {}): DocColumn => ({
  name,
  dataType: "bigint",
  description,
  state: description === "" ? "listed" : "described",
  tests: [],
  readOnly: false,
  ...more,
});

const MODEL: ModelDocs = {
  node: "model.shop.orders",
  name: "orders",
  kind: "model",
  materialization: "table",
  tags: ["finance"],
  uri: "file:///work/shop/models/orders.sql",
  entry: { uri: "file:///work/shop/models/orders.yml", range: { start: { line: 3, character: 2 }, end: { line: 20, character: 0 } } },
  writesTo: "models/orders.yml",
  createsFile: false,
  description: "One row per order.",
  descriptionReadOnly: false,
  columns: [column("id", "The key."), column("amount", ""), column("status", "Where it is.")],
  tests: ["unique_combination"],
  parents: [
    { name: "stg_orders", kind: "model", uri: "file:///work/shop/models/stg_orders.sql" },
    { name: "raw.orders", kind: "source", uri: null },
  ],
  children: [{ name: "report", kind: "model", uri: "file:///work/shop/models/report.sql" }],
  notEditable: null,
  stale: false,
};

const draft = (description: string | undefined, columns: [string, string][] = []): Draft => ({ description, columns: new Map(columns) });

// What the webview posts

test("the webview's messages are checked, and what it sends is accepted", () => {
  assert.deepEqual(parseDocsMessage({ type: "ready" }), { type: "ready" });
  assert.deepEqual(parseDocsMessage({ type: "refresh" }), { type: "refresh" });
  assert.deepEqual(parseDocsMessage({ type: "open", uri: "file:///work/shop/models/orders.sql" }), { type: "open", uri: "file:///work/shop/models/orders.sql" });
  for (const to of ["folder", "file", "restart", "convert"]) assert.deepEqual(parseDocsMessage({ type: "go", to }), { type: "go", to });
  assert.deepEqual(parseDocsMessage({ type: "save", node: "model.shop.orders", columns: [{ name: "amount", description: "What was paid.\nTax included." }] }), {
    type: "save",
    node: "model.shop.orders",
    columns: [{ name: "amount", description: "What was paid.\nTax included." }],
  });
  assert.deepEqual(parseDocsMessage({ type: "save", node: "n", description: "A model.", columns: [] }), { type: "save", node: "n", description: "A model.", columns: [] });
  // Clearing a description is a save, too.
  assert.deepEqual(parseDocsMessage({ type: "save", node: "n", columns: [{ name: "a", description: "" }] }), { type: "save", node: "n", columns: [{ name: "a", description: "" }] });
});

test("anything else is dropped: unknown types, wrong types, other places to go", () => {
  for (const raw of [undefined, null, 7, "save", [], [{ type: "ready" }], {}, { type: 1 }, { type: "nothing" }, { type: "runAll" }, { type: "open" }, { type: "open", uri: "" }, { type: "open", uri: 5 }, { type: "go" }, { type: "go", to: "workbench.action.quit" }, { type: "go", to: "refresh" }]) {
    assert.equal(parseDocsMessage(raw), undefined, JSON.stringify(raw));
  }
  assert.equal(parseDocsMessage({ type: "open", uri: `file:///${"a".repeat(5000)}` }), undefined, "a file name of 5,000 characters");
});

test("a save is dropped unless every part of it is what the host can write", () => {
  const save = (more: object) => parseDocsMessage({ type: "save", node: "model.shop.orders", columns: [{ name: "id", description: "x" }], ...more });
  assert.notEqual(save({}), undefined);
  assert.equal(save({ node: 5 }), undefined);
  assert.equal(save({ node: "" }), undefined);
  assert.equal(save({ node: undefined }), undefined);
  assert.equal(save({ columns: "id" }), undefined);
  assert.equal(save({ columns: undefined }), undefined);
  assert.equal(save({ columns: [{ name: 7, description: "x" }] }), undefined, "a name that is not a string");
  assert.equal(save({ columns: [{ name: "", description: "x" }] }), undefined, "a column without a name");
  assert.equal(save({ columns: [{ name: "id", description: 7 }] }), undefined, "a description that is not a string");
  assert.equal(save({ columns: [{ name: "id" }] }), undefined);
  assert.equal(save({ columns: ["id"] }), undefined);
  assert.equal(save({ columns: [null] }), undefined);
  assert.equal(save({ description: 7 }), undefined, "the model's description that is not a string");
  assert.equal(save({ description: null }), undefined);
  assert.equal(
    save({ columns: [{ name: "id", description: "x" }, { name: "id", description: "y" }] }),
    undefined,
    "a column twice: the server would write one of the two",
  );
  assert.equal(save({ columns: [{ name: "a\nb", description: "x" }] }), undefined, "a line break in a name");
  assert.equal(save({ columns: [{ name: "a".repeat(1025), description: "x" }] }), undefined);
  assert.equal(parseDocsMessage({ type: "save", node: "n", columns: [] }), undefined, "nothing to save");
});

test("a description is at most 8 KB of UTF-8, and a save at most 2,000 columns", () => {
  const save = (description: string) => parseDocsMessage({ type: "save", node: "n", columns: [{ name: "id", description }] });
  assert.equal(MAX_DESCRIPTION_BYTES, 8192);
  assert.notEqual(save("a".repeat(8192)), undefined, "8,192 bytes");
  assert.equal(save("a".repeat(8193)), undefined, "8,193 bytes");
  // Two bytes each: 4,096 of them are 8 KB, 4,097 are over.
  assert.notEqual(save("é".repeat(4096)), undefined);
  assert.equal(save("é".repeat(4097)), undefined, "characters are fewer than bytes");
  assert.equal(parseDocsMessage({ type: "save", node: "n", description: "a".repeat(8193), columns: [] }), undefined, "the model's description, too");
  const many = (count: number) => Array.from({ length: count }, (_, at) => ({ name: `c${at}`, description: "x" }));
  assert.equal(MAX_COLUMNS_PER_SAVE, 2000);
  assert.notEqual(parseDocsMessage({ type: "save", node: "n", columns: many(2000) }), undefined);
  assert.equal(parseDocsMessage({ type: "save", node: "n", columns: many(2001) }), undefined);
});

test("a description holds no control character but the line feed and the tab", () => {
  const save = (description: string) => parseDocsMessage({ type: "save", node: "n", columns: [{ name: "id", description }] });
  assert.notEqual(save("a\nb\tc"), undefined);
  for (const bad of ["a\u0000b", "a\rb", "a\u001bb", "a\u007fb", "a\u000bb"]) assert.equal(save(bad), undefined, JSON.stringify(bad));
});

test("what a draft says is cleaned before it is compared and sent", () => {
  assert.equal(cleanDescription("  Where it is.\r\nIn two lines.  \n"), "Where it is.\nIn two lines.");
  assert.equal(cleanDescription("a\u0000b\u001bc\td"), "abc\td");
  assert.equal(cleanDescription("   "), "");
  assert.equal(byteLength("é"), 2);
});

// The words

test("the counter says how many columns have a description", () => {
  assert.equal(counterText(12, 40), "12 of 40 columns described");
  assert.equal(counterText(0, 1), "0 of 1 column described");
  assert.equal(counterText(1, 2), "1 of 2 columns described");
  assert.equal(counterText(1200, 2000), "1,200 of 2,000 columns described");
  assert.equal(counterText(0, 0), "No columns");
  assert.equal(filterCountText(3, 60), "3 of 60 columns shown");
});

test("the save button says how many descriptions it writes", () => {
  assert.equal(saveLabel(1), "Save 1 description");
  assert.equal(saveLabel(2), "Save 2 descriptions");
  assert.equal(saveLabel(3), "Save 3 descriptions");
  assert.equal(saveLabel(1200), "Save 1,200 descriptions");
  assert.equal(shortcutText(false), "Ctrl+Enter");
  assert.equal(shortcutText(true), "Cmd+Enter");
  assert.equal(saveTitle(false), "Save (Ctrl+Enter)");
  assert.equal(saveTitle(true), "Save (Cmd+Enter)");
});

test("Ctrl+Enter saves, Cmd+Enter on a Mac, and no other chord does", () => {
  const key = (more: object) => ({ key: "Enter", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...more });
  assert.equal(isSaveKey(key({ ctrlKey: true }), false), true);
  assert.equal(isSaveKey(key({ metaKey: true }), true), true);
  assert.equal(isSaveKey(key({ metaKey: true }), false), false, "Cmd is no save key off a Mac");
  assert.equal(isSaveKey(key({ ctrlKey: true }), true), false, "Ctrl+Enter is not Cmd+Enter");
  assert.equal(isSaveKey(key({}), false), false, "Enter is a new line");
  assert.equal(isSaveKey(key({ ctrlKey: true, shiftKey: true }), false), false);
  assert.equal(isSaveKey(key({ ctrlKey: true, altKey: true }), false), false);
  assert.equal(isSaveKey(key({ ctrlKey: true, key: "s" }), false), false);
});

test("a model without an entry says where a save writes", () => {
  assert.equal(willBeWritten("models/marts/customer_keys.yml", true), "Will be written to models/marts/customer_keys.yml, a new file");
  assert.equal(willBeWritten("models/marts/marts.yml", false), "Will be written to models/marts/marts.yml");
});

test("every state of a column has a word, a sentence and a tone", () => {
  assert.deepEqual(STATE_LABELS, { described: "described", listed: "listed", notInYaml: "not in YAML", notReturned: "no longer returned" });
  for (const state of Object.keys(STATE_LABELS) as (keyof typeof STATE_LABELS)[]) {
    assert.ok(STATE_HINTS[state].endsWith("."), state);
    assert.ok(["ok", "neutral", "warn"].includes(stateTone(state)), state);
  }
  assert.equal(stateTone("described"), "ok");
  assert.equal(stateTone("notInYaml"), "warn");
});

test("a state without rows has one sentence and at most one button", () => {
  const reasons: DocsNoticeWhy[] = ["noProject", "noEditor", "notAModel", "notAnEntry", "scratch", "indexing", "serverDown", "failed"];
  for (const why of reasons) {
    const view = noticeView(why);
    assert.equal(view.kind, "notice");
    if (view.kind !== "notice") continue;
    assert.equal(view.why, why);
    assert.ok(view.text.endsWith(".") && !view.text.includes("\n"), `${why}: one sentence: ${view.text}`);
    if (view.action) assert.ok(Object.values(EMPTY_ACTIONS).includes(view.action.label as never), `${why}: ${view.action.label}`);
  }
  const action = (why: DocsNoticeWhy, more?: { detail?: string; canConvert?: boolean }) => {
    const view = noticeView(why, more);
    return view.kind === "notice" ? view.action : undefined;
  };
  assert.deepEqual(action("noProject"), { label: "Open Folder", to: "folder" });
  assert.deepEqual(action("noEditor"), { label: "Go to File…", to: "file" });
  assert.deepEqual(action("serverDown"), { label: "Restart Server", to: "restart" });
  assert.deepEqual(action("failed", { detail: "boom" }), { label: "Retry", to: "refresh" });
  assert.equal(action("indexing"), null);
  assert.equal(action("notAnEntry"), null);
  assert.equal(action("scratch"), null, "no button for a command that is not there");
  assert.deepEqual(action("scratch", { canConvert: true }), { label: "Convert to dbt Model", to: "convert" });
  const failed = noticeView("failed", { detail: "the server said no" });
  assert.equal(failed.kind === "notice" && failed.detail, "the server said no");
  const plain = noticeView("failed");
  assert.equal(plain.kind === "notice" && "detail" in plain, false);
});

// What a save sends

test("a save sends only what changed", () => {
  const request = changesOf(MODEL, draft(undefined, [["amount", "What was paid."], ["id", "The key."], ["status", "Changed."]]));
  assert.deepEqual(request, { node: "model.shop.orders", columns: [{ name: "amount", description: "What was paid." }, { name: "status", description: "Changed." }] });
  assert.equal(request && "description" in request, false, "the model's description did not change");
  assert.equal(request && changeCount(request), 2);
});

test("the model's description goes with the save when it changed, and only then", () => {
  assert.deepEqual(changesOf(MODEL, draft("One row per order, per day.")), { node: "model.shop.orders", description: "One row per order, per day.", columns: [] });
  assert.equal(changesOf(MODEL, draft("One row per order.")), null, "typed again, as it was");
  assert.equal(changesOf(MODEL, draft("  One row per order.\n")), null, "white space at the ends is not a change");
  const both = changesOf(MODEL, draft("New.", [["amount", "Paid."]]));
  assert.equal(both && changeCount(both), 2);
  assert.deepEqual(both, { node: "model.shop.orders", description: "New.", columns: [{ name: "amount", description: "Paid." }] });
});

test("a description is sent as it will be written: cleaned, and empty when cleared", () => {
  assert.deepEqual(changesOf(MODEL, draft(undefined, [["amount", "  Paid.\r\nTax included.  "]])), { node: "model.shop.orders", columns: [{ name: "amount", description: "Paid.\nTax included." }] });
  assert.deepEqual(changesOf(MODEL, draft(undefined, [["id", ""]])), { node: "model.shop.orders", columns: [{ name: "id", description: "" }] }, "clearing a description is a change");
  assert.equal(changesOf(MODEL, draft(undefined, [["amount", "   "]])), null, "nothing typed in a field that had nothing");
});

test("a save leaves out what the tab cannot write", () => {
  const readOnly: ModelDocs = { ...MODEL, descriptionReadOnly: true, columns: [column("id", "The key.", { readOnly: true }), column("amount", "")] };
  assert.deepEqual(changesOf(readOnly, draft("New.", [["id", "Other."], ["amount", "Paid."]])), { node: "model.shop.orders", columns: [{ name: "amount", description: "Paid." }] });
  assert.equal(changesOf({ ...MODEL, notEditable: "Brackets." }, draft("New.", [["amount", "Paid."]])), null, "a model that cannot be edited");
  assert.equal(changesOf(MODEL, draft(undefined, [["gone", "A column that is not there."]])), null, "a column that left the model");
  assert.equal(changesOf(MODEL, draft(undefined)), null);
});

test("a draft that is too long or too big stops the save before the host drops it", () => {
  const big = "a".repeat(MAX_DESCRIPTION_BYTES + 1);
  assert.equal(descriptionOverLimit("a".repeat(MAX_DESCRIPTION_BYTES)), false);
  assert.equal(descriptionOverLimit(big), true);
  assert.equal(descriptionOverLimit("é".repeat(4097)), true, "bytes, not characters");
  assert.equal(saveProblem({ node: "n", columns: [{ name: "id", description: "short" }] }), null);
  assert.equal(saveProblem({ node: "n", columns: [{ name: "id", description: big }] }), OVER_LIMIT);
  assert.equal(saveProblem({ node: "n", description: big, columns: [] }), OVER_LIMIT);
  const many = Array.from({ length: 2001 }, (_, at) => ({ name: `c${at}`, description: "x" }));
  assert.equal(saveProblem({ node: "n", columns: many }), TOO_MANY);
  // What the tab would send is what the host accepts.
  assert.equal(parseDocsMessage({ type: "save", node: "n", columns: [{ name: "id", description: big }] }), undefined);
});

test("the counter counts the columns the model returns, with what is typed", () => {
  const withGone: ModelDocs = { ...MODEL, columns: [...MODEL.columns, column("old", "Dropped.", { state: "notReturned" })] };
  assert.deepEqual(describedCount(withGone, new Map()), { described: 2, total: 3 }, "a column the model no longer returns is no column of the model");
  assert.deepEqual(describedCount(withGone, new Map([["amount", "Paid."]])), { described: 3, total: 3 });
  assert.deepEqual(describedCount(withGone, new Map([["id", "  "]])), { described: 1, total: 3 }, "cleared");
  assert.deepEqual(describedCount({ ...MODEL, columns: [] }, new Map()), { described: 0, total: 0 });
});

test("once saved, the tab shows what was written until the host's own view arrives", () => {
  const saved = withSaved(MODEL, { node: MODEL.node, description: "New.", columns: [{ name: "amount", description: "Paid." }, { name: "id", description: "" }] });
  assert.equal(saved.description, "New.");
  assert.deepEqual(
    saved.columns.map((each) => [each.name, each.description, each.state]),
    [
      ["id", "", "listed"],
      ["amount", "Paid.", "described"],
      ["status", "Where it is.", "described"],
    ],
  );
  const added = withSaved({ ...MODEL, columns: [column("currency", "", { state: "notInYaml" })] }, { node: MODEL.node, columns: [{ name: "currency", description: "ISO code." }] });
  assert.equal(added.columns[0].state, "described", "a column the file did not list is added");
  assert.equal(withSaved(MODEL, { node: MODEL.node, columns: [] }).description, MODEL.description);
});

// What the host refuses before it asks the server

test("the host refuses a save the model on screen cannot take", () => {
  const ok = { node: MODEL.node, columns: [{ name: "amount", description: "Paid." }] };
  assert.equal(saveRefusal(MODEL, ok), null);
  assert.equal(saveRefusal(MODEL, { ...ok, node: "model.shop.other" }), SAVE_OTHER_MODEL);
  assert.equal(saveRefusal({ ...MODEL, notEditable: "In brackets." }, ok), "In brackets.");
  assert.equal(saveRefusal(MODEL, { node: MODEL.node, columns: [{ name: "ghost", description: "x" }] }), saveUnknownColumn("ghost"));
  assert.equal(saveRefusal({ ...MODEL, columns: [column("amount", "", { readOnly: true })] }, ok), saveReadOnly("amount"));
  assert.equal(saveRefusal({ ...MODEL, descriptionReadOnly: true }, { node: MODEL.node, description: "x", columns: [] }), SAVE_MODEL_READ_ONLY);
});

test("the webview opens only the files the view listed", () => {
  assert.deepEqual(listedUris(MODEL), [
    "file:///work/shop/models/orders.sql",
    "file:///work/shop/models/orders.yml",
    "file:///work/shop/models/stg_orders.sql",
    "file:///work/shop/models/report.sql",
  ]);
  for (const uri of listedUris(MODEL)) assert.equal(isListedUri(MODEL, uri), true, uri);
  for (const uri of ["file:///etc/passwd", "file:///work/shop/models/orders.sql/../../../etc/passwd", "file:///work/shop/models/orders.SQL", "https://example.com/x", ""]) {
    assert.equal(isListedUri(MODEL, uri), false, uri);
  }
  assert.equal(isListedUri(undefined, "file:///work/shop/models/orders.sql"), false, "nothing on screen");
  assert.deepEqual(listedUris({ ...MODEL, entry: null, parents: [], children: [] }), ["file:///work/shop/models/orders.sql"]);
});

test("an edit of the server is made at once: nothing is left to confirm", () => {
  const edit = { documentChanges: [{ kind: "create", uri: "file:///x.yml", annotationId: "a" }], changeAnnotations: { a: { label: "Describe", needsConfirmation: true }, b: { label: "Other" } } };
  const plain = withoutConfirmation(edit);
  assert.deepEqual(plain.changeAnnotations, { a: { label: "Describe", needsConfirmation: false }, b: { label: "Other", needsConfirmation: false } });
  assert.equal(edit.changeAnnotations.a.needsConfirmation, true, "the server's edit is not changed");
  assert.deepEqual(plain.documentChanges, edit.documentChanges);
  const without = { changes: { "file:///x.yml": [] } };
  assert.equal(withoutConfirmation(without), without);
  assert.equal(withoutConfirmation(null), null);
  assert.equal(withoutConfirmation(undefined), undefined);
});

// The table

test("the filter works on what the model has saved, so a row that is being typed in stays", () => {
  const columns = [column("order_id", "The key."), column("amount", ""), column("shipped_at", "", { dataType: "datetime" }), column("status", "Where the order is.")];
  const names = (text: string, notDescribedOnly = false) => visibleColumns(columns, { text, notDescribedOnly }).map((each) => each.name);
  assert.deepEqual(names(""), ["order_id", "amount", "shipped_at", "status"]);
  assert.equal(visibleColumns(columns, { text: " ", notDescribedOnly: false }), columns, "no filter: the same list");
  assert.deepEqual(names("ORDER"), ["order_id", "status"], "by name, and by what the description says");
  assert.deepEqual(names("datetime"), ["shipped_at"], "by type");
  assert.deepEqual(names("", true), ["amount", "shipped_at"], "not described only");
  assert.deepEqual(names("at", true), ["shipped_at"], "both");
  assert.deepEqual(names("zzz"), []);
});

test("a description takes about as many lines as it has", () => {
  assert.equal(rowsFor(""), 1);
  assert.equal(rowsFor("short"), 1);
  assert.equal(rowsFor("a\nb\nc"), 3);
  assert.equal(rowsFor("x".repeat(150)), 3, "a line that wraps");
  assert.equal(rowsFor("a\n".repeat(50)), 8, "at most 8");
});

test("a file's name is read from its URI", () => {
  assert.equal(uriBase("file:///work/shop/models/orders.sql"), "orders.sql");
  assert.equal(uriBase("file:///work/my%20shop/models/a%20b.yml"), "a b.yml");
  assert.equal(uriBase("file:///work/%E0%A4%A.yml"), "%E0%A4%A.yml", "a name that does not decode is shown as it is");
});

// One view after another

test("a view that says what the one on screen says is that one, and a column that did not change is the same object", () => {
  const first: DocsView = { kind: "docs", docs: MODEL };
  const again: DocsView = { kind: "docs", docs: JSON.parse(JSON.stringify(MODEL)) };
  assert.equal(shareView(first, again), first);
  const edited: DocsView = { kind: "docs", docs: { ...JSON.parse(JSON.stringify(MODEL)), columns: MODEL.columns.map((each) => (each.name === "amount" ? { ...each, description: "Paid." } : { ...each })) } };
  const shared = shareView(first, edited);
  assert.notEqual(shared, first);
  assert.ok(shared.kind === "docs");
  if (shared.kind !== "docs") return;
  assert.equal(shared.docs.columns[0], MODEL.columns[0], "id did not change");
  assert.equal(shared.docs.columns[2], MODEL.columns[2]);
  assert.notEqual(shared.docs.columns[1], MODEL.columns[1]);
  assert.equal(shared.docs.columns[1].description, "Paid.");
  assert.equal(shareView(null, first), first);
  const other: DocsView = { kind: "docs", docs: { ...MODEL, node: "model.shop.other" } };
  assert.equal(shareView(first, other), other, "another model shares nothing");
  const notice = noticeView("indexing");
  assert.equal(shareView(first, notice), notice);
  assert.equal(shareView(notice, noticeView("indexing")), notice);
});

test("the drafts a webview saved are read back as far as they can be read", () => {
  assert.deepEqual(readSavedDrafts({ drafts: [{ node: "a", description: "D", columns: [["x", "y"]] }, { node: "b", columns: [] }, { node: "c", columns: [["x", "y"], [1, 2], ["z"]] }] }), {
    drafts: [
      { node: "a", description: "D", columns: [["x", "y"]] },
      { node: "c", columns: [["x", "y"]] },
    ],
  });
  for (const raw of [undefined, null, "drafts", {}, { drafts: "x" }, []]) assert.equal(readSavedDrafts(raw), undefined, JSON.stringify(raw));
  assert.deepEqual(readSavedDrafts({ drafts: [{ node: "", columns: [["x", "y"]] }, 5, null, { node: "a", columns: "x" }] }), { drafts: [] });
});

test("after a save the tab names the files that hold the descriptions in the editor only", () => {
  const wrote = "Wrote 1 description to models/a.yml.";
  assert.equal(closingOfSave(wrote, { open: [], failed: [] }), wrote);
  assert.equal(
    closingOfSave(wrote, { open: ["a.yml"], failed: [] }),
    `${wrote} a.yml had changes of your own, so it is not saved: the descriptions are in the editor until you save it.`,
  );
  assert.equal(
    closingOfSave(wrote, { open: ["a.yml", "b.yml"], failed: ["c.yml"] }),
    `${wrote} a.yml, b.yml had changes of your own, so they are not saved: the descriptions are in the editor until you save them. c.yml changed but could not be saved: save it yourself.`,
  );
  assert.equal(closingOfSave(" ", { open: [], failed: [] }), SAVED);
});

test("the project's own YAML files are no properties files", () => {
  assert.equal(docsFileKind("/p/models/stg_orders.sql"), "sql");
  assert.equal(docsFileKind("/p/models/schema.yml"), "properties");
  assert.equal(docsFileKind("C:\\p\\models\\schema.YAML"), "properties");
  for (const name of ["dbt_project.yml", "profiles.yml", "packages.yml", "dependencies.yml", "package-lock.yml", "selectors.yml", "dbt_s2.yml", "DBT_PROJECT.YML"]) {
    assert.equal(docsFileKind(`/p/${name}`), undefined, name);
  }
  assert.equal(docsFileKind("/p/README.md"), undefined);
});
