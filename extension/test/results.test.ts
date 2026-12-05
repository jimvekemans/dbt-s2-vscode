import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PreviewResult } from "../src/generated/PreviewResult";
import type { ResultPage } from "../src/generated/ResultPage";
import { goLiveParams } from "../src/liveText";
import {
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
  runningText,
  previewHint,
  sqlPreamble,
  STALE_NOTE,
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
  assert.deepEqual(parseResultsMessage({ type: "saveCsv" }), { type: "saveCsv" });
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
    stale: false,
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
    STALE_NOTE,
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
