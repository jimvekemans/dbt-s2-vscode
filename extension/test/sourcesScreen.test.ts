// Runs as out/test/sourcesScreen.test.mjs. What the Sources tab draws, as markup.
import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { MissingSource } from "../src/generated/MissingSource";
import { emptyDraft, itemKey, noticeView, previewFile, type Draft, type PlanAnswer, type SourcesView } from "../src/sourcesView";
import { SourcesScreen, type ScreenProps } from "../src/webview/sources/SourcesApp";

const place = (file: string) => ({ uri: `file:///w/models/${file}`, range: { start: { line: 3, character: 0 }, end: { line: 3, character: 4 } } });
const call = (table: string): MissingSource => ({ kind: "undeclaredCall", source: "edw", table, database: null, readBy: [place(`${table}.sql`)], readers: 1, suggestedFile: "models/edw.yml", knownColumns: 0 });
const written = (table: string, columns = 0): MissingSource => ({ kind: "handWrittenTable", source: "raw_shop", table, database: "raw_shop", readBy: [place(`${table}.sql`)], readers: 2, suggestedFile: null, knownColumns: columns });

const ITEMS = [call("lks_ami_cursins"), call("lnk_oplcontr"), written("refunds", 4)];

const listView = (items: MissingSource[], more: Partial<Extract<SourcesView, { kind: "list" }>["list"]> = {}): SourcesView => ({
  kind: "list",
  list: { session: 1, project: "edw", items, sourceFiles: [{ file: "models/edw.yml", sources: ["edw"] }], newFile: "models/sources.yml", ticks: { kind: "all" }, waiting: null, typeFirst: false, ...more },
});

const PLAN: PlanAnswer = {
  outcome: "changes",
  title: "Declare 2 tables in models/edw.yml",
  files: [previewFile("models/edw.yml", "file:///w/models/edw.yml", false, "sources:\n  - name: edw\n    tables:\n      - name: hub\n", [{ range: { start: { line: 4, character: 0 }, end: { line: 4, character: 0 } }, newText: "      - name: lks_ami_cursins\n" }])],
};

function draw(view: SourcesView | null, more: Partial<ScreenProps> = {}): string {
  const draft: Draft = { ...emptyDraft(), ticked: new Set(ITEMS.slice(0, 2).map(itemKey)) };
  const props: ScreenProps = { view, draft, plan: PLAN, planning: false, declaring: false, canDeclare: true, status: null, mac: false, post: () => {}, onChange: () => {}, onDeclare: () => {}, ...more };
  return renderToStaticMarkup(createElement(SourcesScreen, props));
}

test("the tab names the project, counts what is ticked, and its button says how many tables it declares", () => {
  const html = draw(listView(ITEMS));
  assert.match(html, /Missing sources/);
  assert.match(html, /2 of 3 tables ticked/);
  assert.match(html, /<button[^>]*class="button primary"[^>]*title="Declare \(Ctrl\+Enter\)"[^>]*>Declare 2 tables<\/button>/);
  assert.doesNotMatch(html, />Cancel</, "nothing waits: no Cancel");
});

test("each source is a group with its name, its kind and its file; a table written by hand has its name in a field", () => {
  const html = draw(listView(ITEMS));
  assert.match(html, /<span class="source-name">edw<\/span>/);
  assert.match(html, /source\(\) not declared/);
  assert.match(html, /aria-label="Source name for the tables of raw_shop"[^>]*value="raw_shop"/);
  assert.match(html, /written by hand/);
  assert.match(html, /from raw_shop/);
  assert.match(html, /<select aria-label="The file that declares edw">/);
  assert.match(html, /<option value="models\/edw.yml" selected="">models\/edw.yml<\/option>/);
  assert.match(html, /4 columns/);
  assert.match(html, /refunds.sql:4 and 1 more/);
  assert.equal((html.match(/data-ticked="true"/g) ?? []).length, 2);
  assert.equal((html.match(/data-ticked="false"/g) ?? []).length, 1);
});

test("what will be written is the file's lines, the added ones marked", () => {
  const html = draw(listView(ITEMS));
  assert.match(html, /Will be written/);
  assert.match(html, /<p class="written-title">Declare 2 tables in models\/edw.yml<\/p>/);
  assert.match(html, /class="code-row added"[^]*?- name: lks_ami_cursins/);
  assert.match(html, /class="code-row context"[^]*?- name: hub/);
  assert.match(html, /\+1/);
});

test("a project's names are text, never markup", () => {
  const html = draw(listView([call("<img src=x onerror=alert(1)>")]), { draft: emptyDraft(), plan: null });
  assert.doesNotMatch(html, /<img/);
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;/);
});

test("nothing ticked: the button only says Declare, and the column says what to do", () => {
  const html = draw(listView(ITEMS), { draft: emptyDraft(), plan: null, canDeclare: false });
  assert.match(html, />Declare<\/button>/);
  assert.match(html, /Tick a table to see what is written\./);
});

test("nothing missing: one line, the field to type a table, and no column of what is written", () => {
  const html = draw(listView([]), { draft: emptyDraft(), plan: null });
  assert.match(html, /Every table the project reads is declared\./);
  assert.match(html, /Add a table/);
  assert.doesNotMatch(html, /Will be written/);
  assert.doesNotMatch(html, /class="button primary"/);
});

test("a command that waits says so and offers Cancel; a refusal is a line above the tables", () => {
  const waiting = draw(listView(ITEMS, { waiting: "Convert to dbt Model goes on once these tables are declared." }));
  assert.match(waiting, /Convert to dbt Model goes on once these tables are declared\./);
  assert.match(waiting, />Cancel</);
  const refused = draw(listView(ITEMS), { plan: { outcome: "refused", message: "models/edw.yml writes its sources in brackets." } });
  assert.match(refused, /class="banner banner-note" role="note">[^]*models\/edw.yml writes its sources in brackets\./);
});

test("after a declaration the sentence stands above the list, with the button that converts the models", () => {
  const html = draw(listView(ITEMS), { status: { ok: true, text: "Declared 2 tables in models/edw.yml.", useSource: "Use source() in 1 model" } });
  assert.match(html, /role="status">[^]*Declared 2 tables in models\/edw.yml\.[^]*Use source\(\) in 1 model/);
});

test("the states without a list: one sentence and at most one button", () => {
  assert.match(draw(noticeView("noProject")), /Open a dbt project[^]*Open Folder/);
  assert.match(draw(noticeView("indexing")), /still reading the project/);
  assert.match(draw(noticeView("failed", "the server stopped")), /could not be read[^]*the server stopped[^]*Retry/);
  assert.match(draw(null), /aria-busy="true"/);
});
