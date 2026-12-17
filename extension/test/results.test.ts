import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PreviewResult } from "../src/generated/PreviewResult";
import type { ResultPage } from "../src/generated/ResultPage";
import { goLiveParams } from "../src/liveText";
import {
  binaryAsText,
  byteCount,
  bytesOfHex,
  cellView,
  columnWidths,
  elapsedText,
  incrementalEmptyText,
  isEmptyIncremental,
  Latest,
  LIVE_HINT,
  panelHeader,
  parseResultsMessage,
  prettyJson,
  readBinaryFormat,
  runningText,
  previewHint,
  showCell,
  showPage,
  sqlPreamble,
  toCsv,
  toMarkdown,
  toTsv,
  VARIANT_LABELS,
} from "../src/results";

// Runs as out/test/results.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const probe = JSON.parse(fs.readFileSync(fileURLToPath(new URL("result_page_type_probe.json", GOLDENS)), "utf8")) as ResultPage;

function golden(name: string): string {
  const text = fs.readFileSync(fileURLToPath(new URL("messages.md", GOLDENS)), "utf8");
  const section = text.split(/^## /m).find((s) => s.startsWith(`${name}\n`));
  const match = section && /```\n([\s\S]*?)\n```/.exec(section);
  assert.ok(match, `no golden ${name}`);
  return match[1];
}

const column = (name: string) => probe.columns.findIndex((c) => c.name === name);
const probeCell = (row: number, name: string) => cellView(probe.rows[row][column(name)], probe.columns[column(name)].kind);

test("grid_formats_cells_by_kind", () => {
  assert.deepEqual(probeCell(0, "c_int"), { text: "-2147483648", look: "value", align: "right", shortened: false });
  assert.equal(probeCell(0, "c_datetime6").text, "2026-12-04 10:14:03.123456");
  assert.equal(probeCell(0, "c_datetime6").align, "left");
  assert.equal(probeCell(0, "c_json").text, '{"a":1,"b":[true,null,"x"],"c":{"d":2.5}}');
  assert.equal(probeCell(0, "c_blob").text, "0x626c6f622d6279746573", "binary as given");
  const long = probeCell(0, "c_text");
  assert.equal(long.shortened, true);
  assert.equal(long.length, 10000);
  assert.ok(long.text.endsWith("…") && long.text.length < 300);
  const lines = cellView("a\nb\tc", "text");
  assert.deepEqual([lines.text, lines.shortened], ["a⏎b⇥c", true]);
  assert.equal(prettyJson('{"a":1,"b":[true,null,"x"],"c":{"d":2.5},"e":[],"f":{}}'), '{\n  "a": 1,\n  "b": [\n    true,\n    null,\n    "x"\n  ],\n  "c": {\n    "d": 2.5\n  },\n  "e": [],\n  "f": {}\n}');
  assert.equal(prettyJson('{"s":"a, b: {c}","n":12345678901234567890123}'), '{\n  "s": "a, b: {c}",\n  "n": 12345678901234567890123\n}');
  assert.equal(prettyJson("not json {"), "not json {");
});

test("null_and_empty_string_render_differently", () => {
  const nul = probeCell(1, "c_varchar");
  const empty = probeCell(2, "c_varchar");
  const text = cellView("NULL", "text");
  assert.equal(nul.look, "null");
  assert.equal(empty.look, "empty");
  assert.equal(text.look, "value");
  assert.notEqual(nul.text, empty.text);
  assert.equal(toTsv({ columns: [probe.columns[column("c_varchar")]], rows: [[null], [""], ["NULL"]] }), "c_varchar\n\n\nNULL\n");
  assert.match(toMarkdown({ columns: [probe.columns[column("c_varchar")]], rows: [[null], [""]] }), /\| \*NULL\* \|\n\|  \|\n$/);
});

test("big_numbers_keep_every_digit", () => {
  for (const name of ["c_bigint", "c_bigint_unsigned", "c_decimal_38_8", "c_decimal_65_30", "c_double"]) {
    const raw = probe.rows[0][column(name)] as string;
    assert.equal(probeCell(0, name).text, raw, name);
  }
  assert.equal(probeCell(0, "c_bigint_unsigned").text, "18446744073709551615");
  assert.equal(probeCell(0, "c_decimal_65_30").text, "12345678901234567890123456789012345.123456789012345678901234567890");
  assert.ok(toTsv(probe).includes("\t18446744073709551615\t"));
  assert.ok(toMarkdown(probe).includes("| 123456789012345678901234567890.12345678 |"));
});

test("tsv_and_markdown_copy_escape_tabs_and_pipes", () => {
  const page: ResultPage = {
    columns: [
      { name: "a|b", type: "text", kind: "text" },
      { name: "n", type: "int", kind: "number" },
    ],
    rows: [
      ["x\ty", "1"],
      ["line\nbreak|pipe", null],
      [{ text: "start", length: 9000 }, "2"],
    ],
  };
  assert.equal(toTsv(page), "a|b\tn\nx\\ty\t1\nline\\nbreak|pipe\t\nstart…\t2\n");
  assert.equal(
    toMarkdown(page),
    "| a\\|b | n |\n| --- | ---: |\n| x\ty | 1 |\n| line<br>break\\|pipe | *NULL* |\n| start… | 2 |\n",
  );
  assert.equal(toTsv(page, { top: 1, bottom: 2, left: 1, right: 1 }), "n\n\n2\n");
});

test("csv_quotes_as_rfc_4180_and_keeps_null_apart_from_empty", () => {
  const page: ResultPage = {
    columns: [
      { name: "name, full", type: "text", kind: "text" },
      { name: "n", type: "int", kind: "number" },
      { name: "note", type: "text", kind: "text" },
    ],
    rows: [
      ['say "hi"', "1", "plain"],
      ["line\nbreak", null, ""],
      ["cr\r", "2", "a\tb"],
      [{ text: "start", length: 9000 }, "123456789012345678901234567890", "x,y"],
    ],
  };
  assert.equal(
    toCsv(page),
    '"name, full",n,note\r\n"say ""hi""",1,plain\r\n"line\nbreak",,""\r\n"cr\r",2,a\tb\r\nstart…,123456789012345678901234567890,"x,y"\r\n',
  );
  assert.equal(toCsv({ columns: page.columns, rows: [] }), '"name, full",n,note\r\n');
  assert.equal(toCsv(probe).split("\r\n").length - 2, probe.rows.length);
  assert.deepEqual(parseResultsMessage({ type: "saveCsv" }), { type: "saveCsv", textColumns: [] });
  assert.deepEqual(parseResultsMessage({ type: "saveCsv", textColumns: [2, -1, "3", 4.5, 0] }), { type: "saveCsv", textColumns: [2, 0] }, "indexes only");
});

test("duplicate_and_odd_column_names_work", () => {
  const page: ResultPage = {
    columns: [
      { name: "id", type: "int", kind: "number" },
      { name: "id", type: "int", kind: "number" },
      { name: "__proto__", type: "text", kind: "text" },
      { name: "constructor", type: "text", kind: "text" },
      { name: "", type: "text", kind: "text" },
    ],
    rows: [["1", "2", "p", "c", "e"]],
  };
  assert.equal(toTsv(page), "id\tid\t__proto__\tconstructor\t\n1\t2\tp\tc\te\n");
  assert.equal(toMarkdown(page).split("\n")[2], "| 1 | 2 | p | c | e |");
  assert.equal(columnWidths(page).length, 5);
  assert.deepEqual(
    page.columns.map((c, i) => cellView(page.rows[0][i], c.kind).text),
    ["1", "2", "p", "c", "e"],
  );
});

function result(overrides: Partial<PreviewResult>): PreviewResult {
  return {
    resultId: 3,
    outcome: "rows",
    header: "",
    model: "order_payments",
    node: "model.live_shop.order_payments",
    cte: null,
    target: "default",
    variant: "normal",
    variants: ["normal"],
    rowLimit: 200,
    page: null,
    moreRows: false,
    problem: null,
    sql: "select 1",
    ...overrides,
  };
}

test("header_is_shown_verbatim", () => {
  const names = [
    "result-header-model",
    "result-header-cte-capped",
    "result-header-substituted",
    "result-header-incremental",
    "result-header-empty",
    "result-header-cancelled",
    "result-header-time-limit",
    "result-header-size-limit",
    "result-header-rejected",
    "result-header-not-sent",
    "result-header-connection-lost",
  ];
  for (const name of names) {
    const header = golden(name);
    assert.equal(panelHeader({ kind: "result", result: result({ header }) }), header, name);
  }
});

test("a_replaced_preview_is_ignored", () => {
  const latest = new Latest();
  const first = latest.begin();
  const second = latest.begin();
  assert.equal(latest.isCurrent(first), false);
  assert.equal(latest.isCurrent(second), true);
  latest.begin();
  assert.equal(latest.isCurrent(second), false);
});

test("go_live_sends_the_accepted_target", () => {
  const target = { host: "127.0.0.1", port: "3306", user: "dbt_s2_dev" };
  assert.deepEqual(goLiveParams({ ...target }), { accepted: target });
  assert.deepEqual(goLiveParams(target, "/opt/driver.so"), { accepted: target, driverPath: "/opt/driver.so" });
  assert.deepEqual(goLiveParams(target, ""), { accepted: target });
});

test("the webview may only post known messages", () => {
  assert.deepEqual(parseResultsMessage({ type: "rowLimit", rowLimit: 1000 }), { type: "rowLimit", rowLimit: 1000 });
  assert.equal(parseResultsMessage({ type: "rowLimit", rowLimit: 999 }), undefined);
  assert.equal(parseResultsMessage({ type: "variant", variant: "weird" }), undefined);
  assert.equal(parseResultsMessage({ type: "cellText", resultId: 1, row: -1, column: 0 }), undefined);
  assert.equal(parseResultsMessage({ type: "exec", text: "x" }), undefined);
});

test("the webview may select, close and keep alive, and nothing it cannot name", () => {
  assert.deepEqual(parseResultsMessage({ type: "selectQuery", id: "q2" }), { type: "selectQuery", id: "q2" });
  assert.deepEqual(parseResultsMessage({ type: "closeQuery", id: "q12" }), { type: "closeQuery", id: "q12" });
  assert.deepEqual(parseResultsMessage({ type: "keepAlive", on: true }), { type: "keepAlive", on: true });
  assert.deepEqual(parseResultsMessage({ type: "keepAlive", on: false }), { type: "keepAlive", on: false });
  assert.deepEqual(parseResultsMessage({ type: "rerunKeptAlive" }), { type: "rerunKeptAlive" });
  // Malformed: dropped, not repaired.
  for (const bad of [
    { type: "selectQuery" },
    { type: "selectQuery", id: 2 },
    { type: "selectQuery", id: "" },
    { type: "selectQuery", id: "x".repeat(65) },
    { type: "selectQuery", id: null },
    { type: "selectQuery", id: { toString: () => "q1" } },
    { type: "closeQuery" },
    { type: "closeQuery", id: ["q1"] },
    { type: "closeQuery", id: 0 },
    { type: "keepAlive" },
    { type: "keepAlive", on: "true" },
    { type: "keepAlive", on: 1 },
    { type: "keepAlive", on: null },
  ]) {
    assert.equal(parseResultsMessage(bad), undefined, JSON.stringify(bad));
  }
  // Only what the message names comes through: an extra field is not carried along.
  assert.deepEqual(parseResultsMessage({ type: "rerunKeptAlive", keepAlive: false, id: "q1" }), { type: "rerunKeptAlive" });
  assert.deepEqual(parseResultsMessage({ type: "closeQuery", id: "q1", token: "abc" }), { type: "closeQuery", id: "q1" });
});

test("times read as the goldens write them, and Open SQL says what was sent", () => {
  assert.deepEqual([elapsedText(420), elapsedText(12_300), elapsedText(65_000)], ["0.4 s", "12 s", "1 min 05 s"]);
  assert.equal(sqlPreamble(result({ cte: "paid" })), "-- This is what was sent to the warehouse for paid in order_payments, target default.\n");
  assert.equal(sqlPreamble(result({ outcome: "notSent" })), "-- This is what would have been sent to the warehouse for order_payments, target default.\n");
});

test("nothing in the Results panel says ADBC, Arrow, sidecar or snapshot", () => {
  const read = (file: string) => fs.readFileSync(fileURLToPath(new URL(file, import.meta.url)), "utf8");
  const texts = [
    previewHint(false),
    previewHint(true),
    LIVE_HINT,
    ...Object.values(VARIANT_LABELS),
    sqlPreamble(result({})),
    read("../../src/resultsPanel.ts"),
    read("../../src/webview/results/ResultsApp.tsx"),
    read("../../src/webview/results/Grid.tsx"),
    read("../../package.json"),
  ];
  for (const text of texts) assert.doesNotMatch(text, /\b(adbc|arrow|sidecar|snapshot)\b/i);
});

test("cancel_shows_cancelling_at_once", () => {
  assert.equal(runningText(false, 3400), "Running · 3.4 s");
  assert.equal(runningText(true, 3400), "Cancelling… · 3.4 s");
  assert.equal(runningText(true, 3400, { keptAlive: true }), "Cancelling… · 3.4 s", "a query that is cancelled says nothing of its limit");
});

test("the running line says when the time limit stops the query, or that it has none", () => {
  assert.equal(runningText(false, 12_000, { keptAlive: false, stopsAtMs: 60_000 }), "Running · 12 s · stops at 60 s");
  assert.equal(runningText(false, 65_000, { keptAlive: true }), "Running · 1 min 05 s · kept alive");
  assert.equal(runningText(false, 41_000, { keptAlive: false, stopsAtMs: 101_000 }), "Running · 41 s · stops at 101 s");
  assert.equal(runningText(false, 1_000, { keptAlive: false, stopsAtMs: 400 }), "Running · 1.0 s · stops at 1 s", "never at 0 s");
});

test("an_empty_incremental_run_offers_the_full_refresh", () => {
  assert.equal(incrementalEmptyText("orders_incremental"), golden("preview-incremental-empty"));
  const empty = { columns: [], rows: [] };
  assert.equal(isEmptyIncremental({ variant: "normal", variants: ["normal", "fullRefresh"], page: empty }), true);
  assert.equal(isEmptyIncremental({ variant: "fullRefresh", variants: ["normal", "fullRefresh"], page: empty }), false);
  assert.equal(isEmptyIncremental({ variant: "normal", variants: ["normal"], page: empty }), false, "not an incremental model");
  assert.equal(isEmptyIncremental({ variant: "normal", variants: ["normal", "fullRefresh"], page: { columns: [], rows: [[]] } }), false);
  assert.equal(isEmptyIncremental({ variant: "normal", variants: ["normal", "fullRefresh"], page: null }), false);
});

test("the_trace_icon_posts_the_column_index", () => {
  assert.deepEqual(parseResultsMessage({ type: "trace", column: 3 }), { type: "trace", column: 3 });
  assert.equal(parseResultsMessage({ type: "trace", column: "order_id" }), undefined, "an index, never a name");
  assert.equal(parseResultsMessage({ type: "trace", column: -1 }), undefined);
});

const hexOf = (text: string) => `0x${Buffer.from(text, "utf8").toString("hex")}`;

test("a binary value reads as its bytes, and as UTF-8 text", () => {
  assert.deepEqual([...(bytesOfHex("0x00ff7A") ?? [])], [0, 255, 122]);
  assert.deepEqual([...(bytesOfHex("0x") ?? [1])], []);
  assert.deepEqual([...(bytesOfHex("0x4142f") ?? [])], [0x41, 0x42], "a half byte of a cut value is left out");
  for (const notHex of ["4142", "0x41 42", "0xzz", "", "NULL"]) assert.equal(bytesOfHex(notHex), undefined, notHex);
  assert.equal(byteCount("0x414243".length), 3);
  assert.equal(byteCount(2), 0);
  assert.equal(binaryAsText(hexOf("Hello, SingleStore"), true), "Hello, SingleStore");
  assert.equal(binaryAsText(hexOf("héllo wörld ✓ 😀"), true), "héllo wörld ✓ 😀");
  assert.equal(binaryAsText("0xff48", true), "\ufffdH", "a byte that is not UTF-8");
  assert.equal(binaryAsText(hexOf("line\nnext\ttab\r"), true), "line\nnext\ttab\r", "tab and line breaks stay, for the grid to mark");
  assert.equal(binaryAsText("0x001b7f", true), "\u2400\u241b\u2421", "control characters as their pictures");
  assert.equal(binaryAsText(hexOf("\ufeffBOM"), true), "\ufeffBOM", "a byte order mark stays");
  // The start of a longer value may end inside a character: its bytes are left out, not shown as a broken one.
  const cut = hexOf("ab✓").slice(0, -2);
  assert.equal(binaryAsText(cut, false), "ab");
  assert.equal(binaryAsText(cut, true), "ab\ufffd");
  assert.equal(binaryAsText("text", true), undefined);
});

test("a binary column is shown as hex or as text; the others never change", () => {
  const page: ResultPage = {
    columns: [
      { name: "payload", type: "blob", kind: "binary" },
      { name: "token", type: "varbinary(8)", kind: "binary" },
      { name: "note", type: "text", kind: "text" },
    ],
    rows: [
      [hexOf("Hi"), hexOf("tab\there"), "0x4869"],
      [null, "0x", { text: "0x41", length: 4 }],
      [{ text: hexOf("ab✓").slice(0, -2), length: 12 }, "not hex", ""],
    ],
  };
  assert.equal(showPage(page, () => "hex"), page, "all hex: the same page");
  const shown = showPage(page, (column) => (column.name === "payload" ? "text" : "hex"));
  assert.deepEqual(
    shown.rows.map((row) => row[0]),
    ["Hi", null, { text: "ab", length: 12 }],
  );
  assert.deepEqual(
    shown.rows.map((row) => row.slice(1)),
    page.rows.map((row) => row.slice(1)),
    "a hex column and a text column stay",
  );
  const all = showPage(page, () => "text");
  assert.equal(all.rows[2][2], "", "a text column is never read as hex");
  assert.equal(all.rows[0][2], "0x4869", "even when it holds 0x…");
  assert.equal(all.rows[1][1], "");
  assert.equal(showCell("not hex", "text"), "not hex");
  assert.deepEqual(cellView(all.rows[1][1], "binary"), { text: "empty", look: "empty", align: "left", shortened: false });
  assert.equal(cellView(all.rows[0][1], "binary").text, "tab⇥here");
  // Copy and Save as CSV take the page as it is shown.
  assert.equal(toTsv(all).split("\n")[1], "Hi\ttab\\there\t0x4869");
  assert.equal(toCsv(all).split("\r\n")[1], "Hi,tab\there,0x4869");
});

test("the binary format setting is hex unless it says text", () => {
  const manifest = JSON.parse(fs.readFileSync(fileURLToPath(new URL("../../package.json", import.meta.url)), "utf8"));
  const setting = manifest.contributes.configuration.properties["dbtS2.live.binaryFormat"];
  assert.deepEqual(setting.enum, ["hex", "text"]);
  assert.equal(setting.default, "hex");
  assert.equal(readBinaryFormat("text"), "text");
  for (const other of ["hex", "Text", "base64", undefined, 1]) assert.equal(readBinaryFormat(other), "hex");
});
