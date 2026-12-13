// Runs as out/test/sourcesText.test.mjs.
import assert from "node:assert/strict";
import test from "node:test";
import type { MissingSource } from "../src/generated/MissingSource";
import type { SourceFile } from "../src/generated/SourceFile";
import {
  CALLS_HEADING,
  HAND_WRITTEN_HEADING,
  MOST_MODELS_AT_ONCE,
  MOST_NAME_CHARS,
  NEW_FILE,
  NEW_FILE_FORMAT,
  NO_READER,
  SOURCE_NAME_FORMAT,
  TABLE_FORMAT,
  TABLE_TOO_LONG,
  closingText,
  escapeIcons,
  fileChoices,
  fileGroups,
  filePlaceholder,
  fileTitle,
  finalSource,
  findItem,
  isPlainName,
  knownFile,
  listText,
  modelsToConvert,
  nameGroups,
  newFileProblem,
  noMissingSources,
  notSavedText,
  parseTable,
  pickRows,
  pickText,
  placeText,
  plainText,
  readNewFile,
  readSince,
  readSourceName,
  readTypedTable,
  readersText,
  sourceNameProblem,
  sourceNamePrompt,
  sourcesToAdd,
  tableName,
  tableProblem,
  tablesText,
  typedItem,
  useSourceButton,
} from "../src/sourcesText";

const place = (file: string, line = 11) => ({
  uri: `file:///work/shop/models/${file}`,
  range: { start: { line, character: 0 }, end: { line, character: 5 } },
});

const call = (table: string, over: Partial<MissingSource> = {}): MissingSource => ({
  kind: "undeclaredCall",
  source: "raw",
  table,
  database: null,
  readBy: [place("stg_orders.sql")],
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
  readBy: [place("stg_orders.sql")],
  readers: 1,
  suggestedFile: null,
  knownColumns: 0,
  ...over,
});

const files: SourceFile[] = [
  { file: "models/staging/_sources.yml", sources: ["raw", "shop"] },
  { file: "models/marts/_sources.yml", sources: ["finance"] },
];

// ---- The pick lines ------------------------------------------------------------------

test("a table with one reader says who reads it and where", () => {
  assert.equal(readersText(call("orders")), "read by stg_orders.sql:12");
  assert.equal(tableName(call("orders")), "raw.orders", "a call: its source and table");
  assert.equal(tableName(written("shop_db", "orders")), "shop_db.orders", "a table written by hand: its database and table");
});

test("a table with many readers says the first and how many more there are, counting the ones the server did not list", () => {
  const two = call("orders", { readBy: [place("stg_orders.sql"), place("stg_returns.sql", 3)], readers: 2 });
  assert.equal(readersText(two), "read by stg_orders.sql:12 and 1 more");
  const three = call("orders", { readBy: [place("stg_orders.sql"), place("a.sql"), place("b.sql")], readers: 3 });
  assert.equal(readersText(three), "read by stg_orders.sql:12 and 2 more");
  const listedTwenty = Array.from({ length: 20 }, (_, i) => place(`m${i}.sql`));
  assert.equal(readersText(call("orders", { readBy: listedTwenty, readers: 45 })), "read by m0.sql:12 and 44 more");
  assert.equal(readersText(call("orders", { readBy: [place("a.sql"), place("b.sql")], readers: 1 })), "read by a.sql:12 and 1 more", "the listed places are never fewer than the readers");
});

test("a table with no reader says so, and readers the server did not list are counted", () => {
  assert.equal(readersText(call("orders", { readBy: [], readers: 0 })), NO_READER);
  assert.equal(NO_READER, "not read by a model yet");
  assert.equal(readersText(call("orders", { readBy: [], readers: 1 })), "read by 1 place");
  assert.equal(readersText(call("orders", { readBy: [], readers: 4 })), "read by 4 places");
  assert.equal(readersText(call("orders", { readBy: [], readers: Number.NaN })), NO_READER);
});

test("a place is the file's name and its line from 1; the name is decoded and shown as plain text", () => {
  assert.equal(placeText(place("stg orders.sql", 0)), "stg orders.sql:1");
  assert.equal(placeText({ ...place("stg%20orders.sql", 4), uri: "file:///w/models/stg%20orders.sql?x=1#frag" }), "stg orders.sql:5");
  assert.equal(placeText({ ...place("x.sql"), uri: "file:///w/%E0%A4%A.sql" }), "%E0%A4%A.sql:12", "a bad escape is shown as it is");
  assert.equal(placeText({ ...place("x.sql"), range: { start: { line: -1, character: 0 }, end: { line: 0, character: 0 } } }), "x.sql", "no line to show");
  assert.equal(placeText(place("$(trash).sql")), "\\$(trash).sql:12", "an icon in a file name is not drawn");
  assert.equal(placeText(place("a\u202ee\nb`.sql")), "a e b'.sql:12", "no control character, no right-to-left mark, no backtick");
  assert.equal(placeText(place(`${"x".repeat(200)}.sql`)).length, 60 + ":12".length);
});

test("the lines come in two groups, the calls first whatever the order the server sent", () => {
  const rows = pickRows([written("shop", "customers"), call("orders"), written("shop", "items", { knownColumns: 1 }), call("returns", { readBy: [], readers: 0 })]);
  assert.deepEqual(
    rows.map((row) => (row.kind === "heading" ? `# ${row.label}` : `${row.label} | ${row.description} | ${row.detail ?? ""}`)),
    [
      `# ${CALLS_HEADING}`,
      "raw.orders | read by stg_orders.sql:12 | ",
      `raw.returns | ${NO_READER} | `,
      `# ${HAND_WRITTEN_HEADING}`,
      "shop.customers | read by stg_orders.sql:12 | ",
      "shop.items | read by stg_orders.sql:12 | with 1 column from the warehouse",
    ],
  );
  assert.deepEqual(pickRows([]), []);
  assert.deepEqual(pickRows([call("a")]).map((row) => row.kind), ["heading", "table"], "a group with no table has no heading");
  const [, row] = pickRows([written("shop", "orders", { knownColumns: 12 })]);
  assert.equal(row.kind === "table" ? row.detail : "", "with 12 columns from the warehouse");
});

test("a table's name is plain text in the line: no icon, no backtick, no control character", () => {
  const [, row] = pickRows([call("$(sync~spin)\n`x`", { source: "ra\u0000w" })]);
  assert.equal(row.kind === "table" ? row.label : "", "ra w.\\$(sync~spin) 'x'");
});

// ---- Plain text ----------------------------------------------------------------------

test("plain text is one line without backticks or characters that change how text reads, cut at the length", () => {
  assert.equal(plainText("a\tb\r\nc  d"), "a b c d");
  assert.equal(plainText("a`b`"), "a'b'");
  assert.equal(plainText("a\u200bb\u202ec\u2028d\u2029e"), "a b c d e");
  assert.equal(plainText("  padded  "), "padded");
  assert.equal(plainText("x".repeat(100), 10), `${"x".repeat(9)}…`);
  assert.equal(plainText("x".repeat(10), 10), "x".repeat(10));
  assert.equal(plainText("😀".repeat(100), 4), "😀😀😀…", "cut between characters, never inside one");
  assert.equal(plainText(""), "");
});

test("a pick escapes an icon the text names, and nothing else", () => {
  assert.equal(escapeIcons("$(check) done"), "\\$(check) done");
  assert.equal(escapeIcons("$(sync~spin)"), "\\$(sync~spin)");
  assert.equal(escapeIcons("cost $(5) and $( open"), "cost \\$(5) and $( open", "text that names no icon stays as it is");
  assert.equal(pickText("$(x)\n"), "\\$(x)");
});

test("a list of names gives the first few and counts the rest", () => {
  assert.equal(listText(["a"], 3), "a");
  assert.equal(listText(["a", "b", "c"], 3), "a, b, c");
  assert.equal(listText(["a", "b", "c", "d"], 3), "a, b, c and 1 more");
  assert.equal(listText(["a", "b", "c", "d", "e", "f"], 1), "a and 5 more");
  assert.equal(listText([], 3), "");
  assert.equal(listText(["a\nb", "`c`"], 3), "a b, 'c'");
  assert.equal(tablesText([call("orders"), written("shop", "items"), written("shop", "x")]), "raw.orders and 2 more");
  assert.equal(tablesText([call("orders")]), "raw.orders");
});

test("nothing missing is said in one line, with the project's name as plain text", () => {
  assert.equal(noMissingSources("shop"), "No source is missing in shop.");
  assert.equal(noMissingSources("sh\nop`"), "No source is missing in sh op'.");
});

// ---- Names: a typed table ------------------------------------------------------------

test("a table is two plain names with one dot between", () => {
  assert.deepEqual(parseTable("raw.orders"), { database: "raw", table: "orders" });
  assert.deepEqual(parseTable("Shop_DB.order-items$2"), { database: "Shop_DB", table: "order-items$2" });
  assert.deepEqual(parseTable("café.ordres"), { database: "café", table: "ordres" });
  assert.deepEqual(parseTable("_raw.9orders"), { database: "_raw", table: "9orders" });
  assert.deepEqual(parseTable(`${"d".repeat(MOST_NAME_CHARS)}.${"t".repeat(MOST_NAME_CHARS)}`), { database: "d".repeat(MOST_NAME_CHARS), table: "t".repeat(MOST_NAME_CHARS) });
});

test("a text that is not a table is none, whatever it holds", () => {
  const hostile = [
    "",
    ".",
    "raw",
    "raw.",
    ".orders",
    "a.b.c",
    "raw..orders",
    "`raw`.orders",
    "raw.`orders`",
    "raw.'orders'",
    'raw."orders"',
    "raw.or`ders",
    "raw.orders\n",
    "raw.orders\r",
    "\nraw.orders",
    " raw.orders",
    "raw.orders ",
    "raw. orders",
    "ra w.orders",
    "raw.or\u0000ders",
    "raw\u001b[31m.orders",
    "raw.orders\u202e",
    "raw.or\u200bders",
    "raw.orders;drop table x",
    "raw.orders/*",
    "raw/x.orders",
    "raw\\x.orders",
    "raw.(orders)",
    "$(x).orders",
    "raw.ord$(x)",
    "[a](https://example.com).b",
    "raw.orders\u2028x",
    "-raw.orders",
    "raw.-orders",
    "x".repeat(300),
    `${"d".repeat(MOST_NAME_CHARS + 1)}.t`,
    `d.${"t".repeat(MOST_NAME_CHARS + 1)}`,
    `${"x.".repeat(5000)}x`,
  ];
  for (const text of hostile) assert.equal(parseTable(text), undefined, JSON.stringify(text.slice(0, 40)));
  for (const notText of [undefined, null, 0, 1.5, true, {}, [], ["raw.orders"], { database: "raw", table: "orders" }, Symbol.iterator]) {
    assert.equal(parseTable(notText), undefined, String(notText as never));
  }
});

test("a typed table loses the spaces around it and nothing else; the input box says what is wrong", () => {
  assert.deepEqual(readTypedTable("  raw.orders \n"), { database: "raw", table: "orders" });
  assert.equal(readTypedTable("raw . orders"), undefined);
  assert.equal(tableProblem("raw.orders"), undefined);
  assert.equal(tableProblem(" raw.orders "), undefined);
  assert.equal(tableProblem(""), TABLE_FORMAT);
  assert.equal(tableProblem("raw"), TABLE_FORMAT);
  assert.equal(tableProblem("a.b.c"), TABLE_FORMAT);
  assert.equal(tableProblem("raw.or`ders"), TABLE_FORMAT);
  assert.equal(tableProblem(`${"x".repeat(MOST_NAME_CHARS + 1)}.t`), TABLE_FORMAT, "one name too long among two");
  assert.equal(tableProblem("x".repeat(400)), TABLE_TOO_LONG);
  assert.equal(TABLE_TOO_LONG, "A name is at most 128 characters.");
  assert.equal(TABLE_FORMAT, "Write the table as database.table: two names of letters, digits, _, $ and -, with one dot between them.");
});

test("the plain name allows letters, digits and _ $ - and at most 128 characters", () => {
  for (const name of ["raw", "Raw_2", "a-b", "a$b", "é", "9", "_"]) assert.equal(isPlainName(name), true, name);
  for (const name of ["", "-a", "a b", "a.b", "a'b", "a`b", "a\nb", "a(b)", "a[b]", "a;b", "a\u0000b", "a/b", "a\\b"]) assert.equal(isPlainName(name), false, JSON.stringify(name));
  assert.equal(isPlainName("x".repeat(MOST_NAME_CHARS)), true);
  assert.equal(isPlainName("x".repeat(MOST_NAME_CHARS + 1)), false);
});

test("the name of a source is one plain name; the spaces around it go", () => {
  assert.equal(readSourceName("  shop "), "shop");
  assert.equal(sourceNameProblem("shop"), undefined);
  for (const text of ["", "   ", "my source", "a.b", "a'b", "a`b", "a\nb", "-a", "$(x)", "a;b", "x".repeat(MOST_NAME_CHARS + 1)]) {
    assert.equal(readSourceName(text), undefined, JSON.stringify(text));
    assert.equal(sourceNameProblem(text), SOURCE_NAME_FORMAT, JSON.stringify(text));
  }
  assert.equal(readSourceName("x".repeat(MOST_NAME_CHARS)), "x".repeat(MOST_NAME_CHARS));
  assert.equal(SOURCE_NAME_FORMAT, "A source name is one word of letters, digits, _, $ and -, at most 128 characters.");
});

test("a new sources file is a path inside the project that ends in .yml or .yaml", () => {
  for (const file of ["models/sources.yml", "models/staging/_sources.yaml", "my models/Sources.YML", "sources.yml", "a-b/c_d/e.f.yml"]) {
    assert.equal(readNewFile(file), file, file);
    assert.equal(newFileProblem(file), undefined, file);
  }
  assert.equal(readNewFile("  models/sources.yml \n"), "models/sources.yml", "the spaces around it go, as for a typed table");
  const refused = [
    "",
    " ",
    "sources.sql",
    "models/sources",
    "models/sources.yml.bak",
    "/etc/sources.yml",
    "~/sources.yml",
    "../sources.yml",
    "models/../../sources.yml",
    "models/./sources.yml",
    "models//sources.yml",
    "models/",
    "models\\sources.yml",
    "C:/sources.yml",
    "C:sources.yml",
    "models/so\nurces.yml",
    "models/so\u0000urces.yml",
    "models/so\u202eurces.yml",
    "models/so`urces.yml",
    "models/so'urces.yml",
    'models/so"urces.yml',
    "models/so*urces.yml",
    "models/so?urces.yml",
    "models/a|b.yml",
    `${"a/".repeat(200)}sources.yml`,
  ];
  for (const file of refused) {
    assert.equal(readNewFile(file), undefined, JSON.stringify(file));
    assert.equal(newFileProblem(file), NEW_FILE_FORMAT, JSON.stringify(file));
  }
});

// ---- Looking a table up --------------------------------------------------------------

test("a table the person names is found in the list without regard to case, and is a table written by hand when it is not listed", () => {
  const items = [call("orders"), written("shop", "orders"), written("raw", "orders")];
  assert.equal(findItem(items, { database: "SHOP", table: "Orders" }), items[1]);
  assert.equal(findItem(items, { database: "raw", table: "orders" }), items[2], "the table written by hand wins over the call of the same name");
  assert.equal(findItem([items[0]], { database: "raw", table: "orders" }), items[0], "a call is named by its source");
  assert.equal(findItem(items, { database: "raw", table: "nothing" }), undefined);
  assert.deepEqual(typedItem({ database: "raw", table: "orders" }), {
    kind: "handWrittenTable",
    source: "raw",
    table: "orders",
    database: "raw",
    readBy: [],
    readers: 0,
    suggestedFile: null,
    knownColumns: 0,
  });
});

// ---- The questions: names, then files ------------------------------------------------

test("the source of a table written by hand is asked once for the tables that share a name", () => {
  const chosen = [call("orders"), written("raw", "a"), written("raw", "b"), written("shop", "c"), written("raw", "d")];
  const groups = nameGroups(chosen);
  assert.deepEqual(
    groups.map((group) => [group.suggested, group.items.map((item) => item.table)]),
    [
      ["raw", ["a", "b", "d"]],
      ["shop", ["c"]],
    ],
    "no question for a call: it names its source itself",
  );
  assert.equal(sourceNamePrompt(groups[0]), "The source for raw.a and 2 more");
  assert.equal(sourceNamePrompt(groups[1]), "The source for shop.c");
  assert.deepEqual(nameGroups([call("orders")]), []);
});

test("a table goes under the name the person gave its group, and a call under the name it is written with", () => {
  const names = new Map([["raw", "warehouse"]]);
  assert.equal(finalSource(written("raw", "a"), names), "warehouse");
  assert.equal(finalSource(written("shop", "a"), names), "shop", "a group that was not renamed keeps its name");
  assert.equal(finalSource(call("orders", { source: "raw" }), names), "raw", "a call is never renamed: the models write it");
});

test("the file is asked once for the tables that share a source, however they came to share it", () => {
  const chosen = [call("orders"), written("raw", "a"), written("shop", "b"), written("raw", "c")];
  const same = fileGroups(chosen, new Map());
  assert.deepEqual(
    same.map((group) => [group.source, group.items.map((item) => item.table)]),
    [
      ["raw", ["orders", "a", "c"]],
      ["shop", ["b"]],
    ],
  );
  const renamed = fileGroups(chosen, new Map([["raw", "shop"]]));
  assert.deepEqual(renamed.map((group) => [group.source, group.items.map((item) => item.table)]), [
    ["raw", ["orders"]],
    ["shop", ["a", "b", "c"]],
  ]);
});

test("a source has no question about its file when the tables agree on one, or one file already declares it", () => {
  const group = (items: MissingSource[], source = "raw") => ({ source, items });
  const suggest = (file: string | null) => written("raw", "t", { suggestedFile: file });
  assert.equal(knownFile(group([suggest("models/a.yml"), suggest("models/a.yml")]), files), "models/a.yml");
  assert.equal(knownFile(group([suggest("models/a.yml"), suggest("models/b.yml")]), files), "models/staging/_sources.yml", "the tables disagree: the file that declares the source");
  assert.equal(knownFile(group([suggest("models/a.yml"), suggest(null)]), []), undefined, "one table has none: asked, so a source is never in two files");
  assert.equal(knownFile(group([suggest(null)]), files), "models/staging/_sources.yml", "the source's name is in one file");
  assert.equal(knownFile(group([suggest(null)], "finance"), files), "models/marts/_sources.yml");
  assert.equal(knownFile(group([suggest(null)], "nowhere"), files), undefined);
  assert.equal(knownFile(group([suggest(null)]), [...files, { file: "models/other.yml", sources: ["raw"] }]), undefined, "two files declare it: asked");
  assert.equal(knownFile(group([suggest(null)]), []), undefined);
});

test("the files to pick from put the suggested one first and *New file…* last", () => {
  const group = { source: "finance", items: [written("finance", "t", { suggestedFile: "models/marts/_sources.yml" })] };
  const choices = fileChoices(group, files);
  assert.deepEqual(
    choices.map((choice) => [choice.kind, choice.label, choice.description]),
    [
      ["file", "models/marts/_sources.yml", "declares finance"],
      ["file", "models/staging/_sources.yml", "declares raw, shop"],
      ["new", NEW_FILE, "a new YAML file in the project"],
    ],
  );
  assert.equal(NEW_FILE, "New file…");
  assert.deepEqual(fileChoices(group, []).map((choice) => choice.kind), ["new"]);
  const long = fileChoices(group, [{ file: "a\n$(x).yml", sources: ["a", "b", "c", "d", "e"] }])[0];
  assert.equal(long.label, "a \\$(x).yml", "a file's name is plain text");
  assert.equal(long.description, "declares a, b, c and 2 more");
  assert.equal(fileChoices(group, [{ file: "x.yml", sources: [] }])[0].description, "");
});

test("the file question names the source and the tables, as plain text", () => {
  const group = { source: "sh\nop", items: [written("raw", "a"), written("raw", "b")] };
  assert.equal(fileTitle(group), "dbt S2: which file declares the source sh op?");
  assert.equal(filePlaceholder(group), "For raw.a and 1 more");
});

test("the items to plan are made from the answers: a call has no database, and a source has one file", () => {
  const chosen = [call("orders"), written("raw", "a"), written("shop", "b")];
  const items = sourcesToAdd(chosen, new Map([["raw", "warehouse"]]), new Map([["raw", "models/call.yml"], ["warehouse", "models/w.yml"], ["shop", "models/s.yml"]]));
  assert.deepEqual(items, [
    { source: "raw", table: "orders", file: "models/call.yml" },
    { source: "warehouse", table: "a", database: "raw", file: "models/w.yml" },
    { source: "shop", table: "b", database: "shop", file: "models/s.yml" },
  ]);
  assert.equal("database" in items![0], false, "left out, not null");
  assert.equal(sourcesToAdd(chosen, new Map(), new Map([["raw", "x.yml"]])), undefined, "a source without a file plans nothing");
  assert.deepEqual(sourcesToAdd([], new Map(), new Map()), []);
});

// ---- Afterwards ----------------------------------------------------------------------

test("the models to convert are the ones that read the tables written by hand, each once, and only models", () => {
  const added = [
    written("raw", "a", { readBy: [place("one.sql"), place("two.sql")], readers: 2 }),
    written("raw", "b", { readBy: [place("two.sql", 3), place("three.sql")], readers: 2 }),
    call("orders", { readBy: [place("four.sql")], readers: 1 }),
    written("raw", "c", { readBy: [{ ...place("x"), uri: "file:///w/models/notes.md" }], readers: 1 }),
  ];
  const models = modelsToConvert(added);
  assert.deepEqual(models.uris.map((uri) => uri.split("/").pop()), ["one.sql", "two.sql", "three.sql"]);
  assert.equal(models.atLeast, false);
  assert.deepEqual(modelsToConvert([call("orders")]), { uris: [], atLeast: false });
  assert.deepEqual(modelsToConvert([]), { uris: [], atLeast: false });
});

test("the models to convert are at least what the server listed when it listed fewer than there are, and at most 50", () => {
  assert.equal(modelsToConvert([written("raw", "a", { readBy: [place("one.sql")], readers: 30 })]).atLeast, true);
  const many = written("raw", "a", { readBy: Array.from({ length: 20 }, (_, i) => place(`m${i}.sql`)), readers: 20 });
  const more = written("raw", "b", { readBy: Array.from({ length: 20 }, (_, i) => place(`n${i}.sql`)), readers: 20 });
  const most = written("raw", "c", { readBy: Array.from({ length: 20 }, (_, i) => place(`o${i}.sql`)), readers: 20 });
  const capped = modelsToConvert([many, more, most]);
  assert.equal(capped.uris.length, MOST_MODELS_AT_ONCE);
  assert.equal(capped.atLeast, true);
  assert.equal(MOST_MODELS_AT_ONCE, 50);
});

test("the button counts the models and says when there may be more", () => {
  assert.equal(useSourceButton({ uris: ["a"], atLeast: false }), "Use source() in 1 model");
  assert.equal(useSourceButton({ uris: ["a", "b", "c"], atLeast: false }), "Use source() in 3 models");
  assert.equal(useSourceButton({ uris: Array(50).fill("a"), atLeast: true }), "Use source() in at least 50 models");
});

test("the files left unsaved are named, with a verb that agrees", () => {
  assert.equal(notSavedText(["file:///w/models/sources.yml"]), "sources.yml is not saved. Save it so that dbt S2 reads the new sources.");
  assert.equal(notSavedText(["file:///w/a.yml", "file:///w/b.yml"]), "a.yml, b.yml are not saved. Save them so that dbt S2 reads the new sources.");
  assert.equal(notSavedText(["file:///w/a.yml", "file:///w/b.yml", "file:///w/c.yml"]), "a.yml, b.yml and 1 more are not saved. Save them so that dbt S2 reads the new sources.");
  assert.equal(notSavedText(["file:///w/my%20models/so%0Aurces.yml"]), "so urces.yml is not saved. Save it so that dbt S2 reads the new sources.", "plain text");
});

test("the message after a declaration is the server's sentence, then what is left to do", () => {
  assert.equal(closingText("Declared 2 sources.", []), "Declared 2 sources.");
  assert.equal(closingText("Declared 2 sources.", ["file:///w/sources.yml"]), "Declared 2 sources. sources.yml is not saved. Save it so that dbt S2 reads the new sources.");
  assert.equal(closingText("", []), "");
  assert.equal(closingText("  Declared.  ", []), "Declared.");
});

// ---- Waiting for the project to be read ----------------------------------------------

test("the project is read again when a status other than the one before the save says ready", () => {
  const before = { phase: "ready" as const };
  assert.equal(readSince(before, before), "waiting", "the same status: nothing happened since");
  assert.equal(readSince(before, undefined), "waiting");
  assert.equal(readSince(undefined, undefined), "waiting");
  assert.equal(readSince(before, { phase: "indexing" }), "waiting", "being read");
  assert.equal(readSince(before, { phase: "ready" }), "read");
  assert.equal(readSince(undefined, { phase: "ready" }), "read", "the server had said nothing yet");
  assert.equal(readSince(before, { phase: "stale" }), "failed", "read, and the old project is what is served");
  assert.equal(readSince(before, { phase: "error" }), "failed");
  assert.equal(readSince(before, { phase: "packagesMissing" }), "failed");
});
