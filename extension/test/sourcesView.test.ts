// Runs as out/test/sourcesView.test.mjs. The Sources tab: what the webview may send, the choices, and the lines a declaration writes.
import assert from "node:assert/strict";
import test from "node:test";
import type { MissingSource } from "../src/generated/MissingSource";
import type { SourceFile } from "../src/generated/SourceFile";
import { NEW_FILE_FORMAT, SOURCE_NAME_FORMAT, TABLE_FORMAT } from "../src/sourcesText";
import {
  MOST_PREVIEW_LINES,
  MOST_TABLES,
  MOST_TYPED,
  TOO_MANY_TYPED,
  addTyped,
  changeCountText,
  chosenItems,
  choicesOf,
  counterText,
  databasesText,
  declareLabel,
  defaultFile,
  draftProblems,
  editsByFile,
  emptyDraft,
  fileOptions,
  isDeclareKey,
  isWritableFile,
  itemKey,
  listGroups,
  noticeView,
  parseSourcesMessage,
  planTitle,
  previewFile,
  readersOf,
  rowName,
  tickedFor,
  type Choices,
  type Draft,
} from "../src/sourcesView";

const place = (file: string, line = 11) => ({ uri: `file:///work/shop/models/${file}`, range: { start: { line, character: 0 }, end: { line, character: 5 } } });

const call = (source: string, table: string, over: Partial<MissingSource> = {}): MissingSource => ({
  kind: "undeclaredCall",
  source,
  table,
  database: null,
  readBy: [place(`${table}.sql`)],
  readers: 1,
  suggestedFile: null,
  knownColumns: 0,
  ...over,
});

const written = (database: string, table: string, over: Partial<MissingSource> = {}): MissingSource => ({
  kind: "handWrittenTable",
  source: database,
  table,
  database,
  readBy: [place(`${table}.sql`)],
  readers: 1,
  suggestedFile: null,
  knownColumns: 0,
  ...over,
});

const FILES: SourceFile[] = [
  { file: "models/staging/_sources.yml", sources: ["raw", "shop"] },
  { file: "models/marts/_sources.yml", sources: ["finance"] },
];

const draftWith = (ticked: MissingSource[], more: Partial<Draft> = {}): Draft => ({ ...emptyDraft(), ticked: new Set(ticked.map(itemKey)), ...more });

// ---- The list ------------------------------------------------------------------------

test("a key tells a call from a table written by hand of the same name, and stays the same across lists", () => {
  assert.notEqual(itemKey(call("raw", "orders")), itemKey(written("raw", "orders")));
  assert.equal(itemKey(call("raw", "orders")), itemKey(call("raw", "orders", { readers: 9, knownColumns: 3 })));
  assert.notEqual(itemKey(written("a", "b_c")), itemKey(written("a_b", "c")), "the parts cannot run into each other");
});

test("the calls come first, a group a source, then the tables written by hand, a group a suggested name, each in the order listed", () => {
  const groups = listGroups([written("shop_db", "refunds"), call("raw", "orders"), call("edw", "hub"), written("shop_db", "payments"), call("raw", "items"), written("ledger_db", "entries")]);
  assert.deepEqual(
    groups.map((group) => [group.id, group.handWritten, group.items.map((item) => item.table)]),
    [
      ["call:raw", false, ["orders", "items"]],
      ["call:edw", false, ["hub"]],
      ["hand:shop_db", true, ["refunds", "payments"]],
      ["hand:ledger_db", true, ["entries"]],
    ],
  );
  assert.deepEqual(listGroups([]), []);
});

test("a new list ticks what its rule says; a table seen before keeps the person's tick, a table seen first follows the rule", () => {
  const items = [call("raw", "a"), call("raw", "b"), written("w", "c")];
  assert.equal(tickedFor(items, { kind: "all" }).size, 3);
  assert.equal(tickedFor(items, { kind: "none" }).size, 0);
  assert.deepEqual([...tickedFor(items, { kind: "named", keys: [itemKey(items[2]), "gone"] })], [itemKey(items[2])]);
  const seen = new Set([itemKey(items[0]), itemKey(items[1]), itemKey(call("raw", "declared"))]);
  const ticked = new Set([itemKey(items[0]), itemKey(call("raw", "declared"))]);
  assert.deepEqual([...tickedFor(items, { kind: "all" }, { ticked, seen })], [itemKey(items[0]), itemKey(items[2])], "b was unticked by the person; c is new to the tab, and ticked");
  assert.deepEqual([...tickedFor(items, { kind: "none" }, { ticked, seen })], [itemKey(items[0])], "Add Source…: what is new stays unticked");
});

// ---- Files -----------------------------------------------------------------------------

test("a source goes to the file its tables or the project point to, else the one sources file, else a new file", () => {
  const group = (items: MissingSource[], source = "raw") => ({ source, items });
  assert.deepEqual(defaultFile(group([call("raw", "a")]), FILES, "models/sources.yml"), { kind: "file", file: "models/staging/_sources.yml" }, "the file that declares raw");
  assert.deepEqual(defaultFile(group([written("x", "a", { suggestedFile: "models/x.yml" })], "x"), FILES, "models/sources.yml"), { kind: "file", file: "models/x.yml" });
  assert.deepEqual(
    defaultFile(group([written("x", "a", { suggestedFile: "models/x.yml" }), written("x", "b")], "x"), FILES, "models/sources.yml"),
    { kind: "file", file: "models/x.yml" },
    "the tables do not agree, and no file declares x: the first one suggested",
  );
  assert.deepEqual(defaultFile(group([written("x", "a")], "x"), [FILES[0]], "models/sources.yml"), { kind: "file", file: "models/staging/_sources.yml" }, "the project's one sources file");
  assert.deepEqual(defaultFile(group([written("x", "a")], "x"), FILES, "models/sources.yml"), { kind: "new", file: "models/sources.yml" }, "never another source's file unasked");
  assert.deepEqual(defaultFile(group([written("x", "a")], "x"), [...FILES, { file: "models/sources.yml", sources: [] }], "models/sources.yml"), { kind: "file", file: "models/sources.yml" });
  assert.deepEqual(defaultFile(group([call("raw", "a")]), [], "models/sources.yml"), { kind: "new", file: "models/sources.yml" });
});

test("the files offered are the suggested ones, then those that declare the source, then the others, each once", () => {
  const group = { source: "finance", items: [written("finance", "t", { suggestedFile: "models/f.yml" }), written("finance", "u", { suggestedFile: "models/f.yml" })] };
  assert.deepEqual(fileOptions(group, FILES), ["models/f.yml", "models/marts/_sources.yml", "models/staging/_sources.yml"]);
  assert.deepEqual(fileOptions({ source: "x", items: [] }, []), []);
});

// ---- Choices -------------------------------------------------------------------------

test("the choices hold the keys ticked, the names typed and a file a source; nothing is sent without a tick or with a bad field", () => {
  const items = [call("raw", "orders"), written("shop_db", "refunds"), written("shop_db", "payments")];
  const draft = draftWith([items[0], items[1]], { names: new Map([["shop_db", " shop "]]) });
  const choices = choicesOf(4, items, draft, FILES, "models/sources.yml");
  assert.deepEqual(choices, {
    session: 4,
    ticked: [itemKey(items[0]), itemKey(items[1])],
    typed: [],
    names: { shop_db: "shop" },
    files: { raw: "models/staging/_sources.yml", shop: "models/staging/_sources.yml" },
  });
  assert.equal(choicesOf(4, items, emptyDraft(), FILES, "models/sources.yml"), undefined, "nothing ticked");
  const badName = { ...draft, names: new Map([["shop_db", "my shop"]]) };
  assert.equal(choicesOf(4, items, badName, FILES, "models/sources.yml"), undefined);
  assert.deepEqual([...draftProblems(badName).names], [["shop_db", SOURCE_NAME_FORMAT]]);
  const badFile = { ...draft, files: new Map([["raw", { kind: "new", file: "../x.yml" } as const]]) };
  assert.equal(choicesOf(4, items, badFile, FILES, "models/sources.yml"), undefined);
  assert.deepEqual([...draftProblems(badFile).files], [["raw", NEW_FILE_FORMAT]]);
  const chosenFile = { ...draft, files: new Map([["shop", { kind: "new", file: "models/shop.yml" } as const]]) };
  assert.equal(choicesOf(4, items, chosenFile, FILES, "models/sources.yml")?.files.shop, "models/shop.yml");
});

test("a typed table ticks the one listed, else joins the list ticked; a text that is no table says why", () => {
  const items = [written("raw_shop", "refunds"), call("raw", "orders")];
  const listed = addTyped(items, emptyDraft(), " RAW_SHOP.Refunds ");
  assert.equal(listed.problem, undefined);
  assert.deepEqual([...listed.draft.ticked], [itemKey(items[0])]);
  assert.equal(listed.draft.typed.length, 0);
  const added = addTyped(items, emptyDraft(), "ledger_db.entries");
  assert.equal(added.draft.typed.length, 1);
  assert.equal(added.draft.ticked.has(itemKey(added.draft.typed[0])), true);
  const choices = choicesOf(1, items, added.draft, FILES, "models/sources.yml");
  assert.deepEqual(choices?.typed, [{ database: "ledger_db", table: "entries" }]);
  assert.deepEqual(choices?.ticked, [], "a typed table is sent as typed, not as a key of the host's list");
  assert.equal(addTyped(items, added.draft, "ledger_db.entries").draft.typed.length, 1, "typed twice is one table");
  assert.equal(addTyped(items, emptyDraft(), "refunds").problem, TABLE_FORMAT);
  const full = { ...emptyDraft(), typed: Array.from({ length: MOST_TYPED }, (_, i) => written("d", `t${i}`)) };
  assert.equal(addTyped(items, full, "d.more").problem, TOO_MANY_TYPED);
});

// ---- What the host takes from the webview --------------------------------------------

const valid: Choices = { session: 2, ticked: ["k"], typed: [{ database: "raw", table: "x" }], names: { raw: "shop" }, files: { shop: "models/s.yml" } };

test("the webview's messages are taken as they are meant, and nothing else is", () => {
  assert.deepEqual(parseSourcesMessage({ type: "ready" }), { type: "ready" });
  assert.deepEqual(parseSourcesMessage({ type: "plan", seq: 3, choices: valid }), { type: "plan", seq: 3, choices: valid });
  assert.deepEqual(parseSourcesMessage({ type: "declare", choices: valid }), { type: "declare", choices: valid });
  assert.deepEqual(parseSourcesMessage({ type: "cancel", session: 2 }), { type: "cancel", session: 2 });
  assert.deepEqual(parseSourcesMessage({ type: "useSource", session: 2 }), { type: "useSource", session: 2 });
  assert.deepEqual(parseSourcesMessage({ type: "open", uri: "file:///w/a.sql" }), { type: "open", uri: "file:///w/a.sql" });
  assert.deepEqual(parseSourcesMessage({ type: "go", to: "restart" }), { type: "go", to: "restart" });
  const refused: unknown[] = [
    null,
    "ready",
    [],
    { type: "write" },
    { type: "go", to: "workbench.action.terminal.new" },
    { type: "open", uri: "" },
    { type: "open", uri: "x".repeat(5000) },
    { type: "cancel", session: -1 },
    { type: "cancel", session: 1.5 },
    { type: "plan", seq: 1, choices: { ...valid, session: "2" } },
    { type: "plan", choices: valid },
    { type: "declare", choices: { ...valid, ticked: [], typed: [] } },
    { type: "declare", choices: { ...valid, ticked: "k" } },
    { type: "declare", choices: { ...valid, ticked: Array.from({ length: MOST_TABLES + 1 }, () => "k") } },
    { type: "declare", choices: { ...valid, typed: [{ database: "raw; drop", table: "x" }] } },
    { type: "declare", choices: { ...valid, typed: [{ database: "raw", table: "x\n" }] } },
    { type: "declare", choices: { ...valid, typed: Array.from({ length: MOST_TYPED + 1 }, () => ({ database: "a", table: "b" })) } },
    { type: "declare", choices: { ...valid, names: { raw: "my shop" } } },
    { type: "declare", choices: { ...valid, names: { "r w": "shop" } } },
    { type: "declare", choices: { ...valid, names: [] } },
    { type: "declare", choices: { ...valid, files: { shop: "models/s‮.yml" } } },
    { type: "declare", choices: { ...valid, files: { shop: "" } } },
    { type: "declare", choices: { ...valid, files: { shop: 3 } } },
  ];
  for (const message of refused) assert.equal(parseSourcesMessage(message), undefined, JSON.stringify(message)?.slice(0, 120));
});

test("the host builds the tables from its own list: a key it did not list is refused, a typed table it lists is the listed one", () => {
  const items = [call("raw", "orders"), written("shop_db", "refunds")];
  const choices = (ticked: string[], typed: Choices["typed"] = []): Choices => ({ session: 1, ticked, typed, names: {}, files: {} });
  assert.deepEqual(chosenItems(items, choices([itemKey(items[0])])), [items[0]]);
  assert.equal(chosenItems(items, choices(["undeclaredCall\u0000\u0000raw\u0000secrets"])), undefined);
  assert.deepEqual(chosenItems(items, choices([itemKey(items[1])], [{ database: "SHOP_DB", table: "refunds" }])), [items[1]], "the same table once");
  const typed = chosenItems(items, choices([], [{ database: "x", table: "y" }]));
  assert.equal(typed?.[0].kind, "handWrittenTable");
  assert.equal(typed?.[0].readers, 0);
});

test("a file the webview names is written only when it is a sources file, a file a table points to, or a new YAML file in the project", () => {
  const items = [written("x", "a", { suggestedFile: "models/x.yml" })];
  assert.equal(isWritableFile("models/staging/_sources.yml", items, FILES), true);
  assert.equal(isWritableFile("models/x.yml", items, FILES), true);
  assert.equal(isWritableFile("models/new.yaml", items, FILES), true);
  for (const file of ["../outside.yml", "/etc/passwd", "models/x.sql", " models/new.yml", "models//new.yml"]) assert.equal(isWritableFile(file, items, FILES), false, file);
});

// ---- The lines a declaration writes --------------------------------------------------

const SOURCES = ["version: 2", "", "sources:", "  - name: raw", "    tables:", "      - name: orders", "      - name: items", "  - name: shop", "    tables:", "      - name: customers", ""].join("\n");
const insert = (line: number, newText: string) => ({ range: { start: { line, character: 0 }, end: { line, character: 0 } }, newText });

test("lines put before a line are added there, with two lines around them and the rest left out", () => {
  const preview = previewFile("models/sources.yml", "file:///w/models/sources.yml", false, SOURCES, [insert(7, "      - name: refunds\n      - name: payments\n")]);
  assert.deepEqual(
    preview.lines.map((line) => `${line.kind[0]} ${line.line ?? "-"} ${line.text}`),
    ["g - ", "c 6       - name: orders", "c 7       - name: items", "a 8       - name: refunds", "a 9       - name: payments", "c 10   - name: shop", "c 11     tables:", "g - "],
  );
  assert.equal(preview.added, 2);
  assert.equal(preview.removed, 0);
  assert.equal(changeCountText(preview), "+2");
});

test("lines added at the end of a file need no line of their own after them", () => {
  const end = SOURCES.split("\n").length - 1;
  const preview = previewFile("models/sources.yml", "u", false, SOURCES, [insert(end, "      - name: orders\n")]);
  assert.deepEqual(
    preview.lines.map((line) => `${line.kind[0]} ${line.line ?? "-"} ${line.text}`),
    ["g - ", "c 9     tables:", "c 10       - name: customers", "a 11       - name: orders", "c 12 "],
  );
});

test("a new file is all added lines, numbered from 1", () => {
  const preview = previewFile("models/new.yml", "u", true, "", [insert(0, "version: 2\n\nsources:\n  - name: raw\n")]);
  assert.deepEqual(preview.lines.map((line) => [line.kind, line.line, line.text]), [
    ["added", 1, "version: 2"],
    ["added", 2, ""],
    ["added", 3, "sources:"],
    ["added", 4, "  - name: raw"],
  ]);
  assert.equal(preview.created, true);
});

test("a line replaced shows what goes and what comes; two changes far apart are two blocks, numbered as the file will be", () => {
  const lines = Array.from({ length: 40 }, (_, i) => `line ${i + 1}`).join("\n");
  const edits = [
    { range: { start: { line: 2, character: 0 }, end: { line: 3, character: 0 } }, newText: "LINE 3\nLINE 3b\n" },
    insert(30, "new 31\n"),
  ];
  const preview = previewFile("f.yml", "u", false, lines, edits);
  assert.deepEqual(
    preview.lines.map((line) => `${line.kind[0]} ${line.line ?? "-"} ${line.text}`),
    [
      "c 1 line 1",
      "c 2 line 2",
      "r - line 3",
      "a 3 LINE 3",
      "a 4 LINE 3b",
      "c 5 line 4",
      "c 6 line 5",
      "g - ",
      "c 30 line 29",
      "c 31 line 30",
      "a 32 new 31",
      "c 33 line 31",
      "c 34 line 32",
      "g - ",
    ],
  );
  assert.equal(changeCountText(preview), "+3 −1");
});

test("a file with Windows line ends reads as lines, and a long change is cut with what is left counted", () => {
  const crlf = previewFile("f.yml", "u", false, "a\r\nb\r\n", [insert(1, "x\r\n")]);
  assert.deepEqual(crlf.lines.map((line) => line.text), ["a", "x", "b", ""]);
  const many = Array.from({ length: MOST_PREVIEW_LINES + 50 }, (_, i) => `      - name: t${i}`).join("\n") + "\n";
  const long = previewFile("f.yml", "u", true, "", [insert(0, many)]);
  assert.equal(long.lines.length, MOST_PREVIEW_LINES);
  assert.equal(long.more, 50);
});

test("the edits of a workspace edit are read file by file; a creation marks the file, and what is no edit is passed over", () => {
  const edit = {
    documentChanges: [
      { kind: "create", uri: "file:///w/new.yml", options: {} },
      { textDocument: { uri: "file:///w/new.yml", version: null }, edits: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: "x" }] },
      { textDocument: { uri: "file:///w/old.yml", version: 3 }, edits: [{ range: { start: { line: -1, character: 0 }, end: { line: 0, character: 0 } }, newText: "bad" }, { range: { start: { line: 1, character: 0 }, end: { line: 1, character: 0 } }, newText: "ok", annotationId: "a" }] },
      "junk",
      { kind: "rename", oldUri: "a", newUri: "b" },
    ],
  };
  assert.deepEqual(
    editsByFile(edit).map((file) => [file.uri, file.created, file.edits.map((e) => e.newText)]),
    [
      ["file:///w/new.yml", true, ["x"]],
      ["file:///w/old.yml", false, ["ok"]],
    ],
  );
  assert.deepEqual(editsByFile(null), []);
  assert.deepEqual(editsByFile({ documentChanges: "x" }), []);
});

test("the plan is named by its change, not by the sentence said once it is made", () => {
  const edit = { changeAnnotations: { "dbt-s2-review": { label: "other" }, "dbt-s2-change": { label: "Declare shop.payments in models/sources.yml", needsConfirmation: true } } };
  assert.equal(planTitle(edit, "Declared shop.payments in models/sources.yml."), "Declare shop.payments in models/sources.yml");
  assert.equal(planTitle({ changeAnnotations: { x: { label: "Declare 2 tables in 2 files" } } }, "f"), "Declare 2 tables in 2 files");
  assert.equal(planTitle({ changeAnnotations: { "dbt-s2-change": { label: "a\n`b`" } } }, "f"), "a 'b'");
  for (const edit of [null, {}, { changeAnnotations: [] }, { changeAnnotations: { "dbt-s2-change": { label: 3 } } }]) assert.equal(planTitle(edit, "the sentence"), "the sentence");
});

// ---- Words -----------------------------------------------------------------------------

test("the tab's words", () => {
  assert.equal(counterText(12, 14), "12 of 14 tables ticked");
  assert.equal(counterText(1, 1), "1 of 1 table ticked");
  assert.equal(declareLabel(1), "Declare 1 table");
  assert.equal(declareLabel(1200), "Declare 1,200 tables");
  assert.equal(readersOf(call("raw", "orders")), "orders.sql:12");
  assert.equal(readersOf(call("raw", "orders", { readBy: [], readers: 0 })), "not read by a model yet");
  assert.equal(rowName(call("raw", "or\nders`")), "or ders'");
  assert.equal(databasesText([written("a", "x"), written("b", "y"), written("a", "z")]), "from a, b");
  assert.equal(databasesText([call("raw", "x")]), "");
  assert.equal(noticeView("failed", "it broke").kind, "notice");
  assert.equal(isDeclareKey({ key: "Enter", ctrlKey: true, metaKey: false, altKey: false, shiftKey: false }, false), true);
  assert.equal(isDeclareKey({ key: "Enter", ctrlKey: false, metaKey: true, altKey: false, shiftKey: false }, true), true);
  assert.equal(isDeclareKey({ key: "Enter", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false }, false), false, "Enter alone adds a typed table, it does not declare");
});
