import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MAX_DESCRIPTION_BYTES, noticeView, type DocsView, type SaveRequest } from "../src/docsText";
import type { DocColumn } from "../src/generated/DocColumn";
import type { ModelDocs } from "../src/generated/ModelDocs";
import { DocsScreen, type ScreenProps } from "../src/webview/docs/DocsApp";
import { Drafts, MODEL_KEY, columnKey } from "../src/webview/docs/drafts";

// Runs as out/test/docsView.test.mjs.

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
  tags: ["finance", "daily"],
  uri: "file:///work/shop/models/orders.sql",
  entry: { uri: "file:///work/shop/models/orders.yml", range: { start: { line: 3, character: 2 }, end: { line: 20, character: 0 } } },
  writesTo: "models/orders.yml",
  createsFile: false,
  description: "One row per order.",
  descriptionReadOnly: false,
  columns: [
    column("id", "The key.", { tests: ["unique", "not_null"] }),
    column("amount", "", { dataType: "decimal(18,2)" }),
    column("currency", "", { dataType: null, state: "notInYaml" }),
    column("legacy", "Dropped.", { dataType: null, state: "notReturned" }),
  ],
  tests: ["unique_combination"],
  parents: [
    { name: "stg_orders", kind: "model", uri: "file:///work/shop/models/stg_orders.sql" },
    { name: "raw.orders", kind: "source", uri: null },
  ],
  children: [{ name: "report", kind: "model", uri: "file:///work/shop/models/report.sql" }],
  notEditable: null,
  stale: false,
};

const screen = (view: DocsView | null, drafts = new Drafts(undefined, () => undefined), more: Partial<ScreenProps> = {}) =>
  renderToStaticMarkup(createElement(DocsScreen, { view, drafts, saving: false, status: null, mac: false, post: () => undefined, onSave: () => undefined, onDiscard: () => undefined, ...more }));

/** The text a markup puts on screen, one piece to a line, as a screen reader would read the text nodes. */
const words = (markup: string) =>
  markup
    .replace(/<textarea[^>]*>([^<]*)<\/textarea>/g, "\n$1\n")
    .replace(/<[^>]+>/g, "\n")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "");

const docsView = (docs: ModelDocs = MODEL): DocsView => ({ kind: "docs", docs });
const buttons = (markup: string) => [...markup.matchAll(/<button[^>]*>(.*?)<\/button>/g)].map((match) => match[1].replace(/<[^>]+>/g, ""));

test("a model shows its name, what it is, its description, its columns and its neighbours", () => {
  const markup = screen(docsView());
  const shown = words(markup);
  for (const text of ["orders", "model", "table", "finance", "daily", "models/orders.yml", "1 of 3 columns described", "Description", "One row per order.", "Columns"]) {
    assert.ok(shown.includes(text), `${text} in ${shown.join(" | ")}`);
  }
  // One row per column: its name, type, description, state and tests.
  for (const text of ["id", "bigint", "The key.", "described", "unique", "not_null", "amount", "decimal(18,2)", "listed", "currency", "not in YAML", "legacy", "no longer returned"]) {
    assert.ok(shown.includes(text), text);
  }
  for (const text of ["Column", "Type", "State", "Tests", "Depends on", "Used by", "stg_orders", "raw.orders", "report", "unique_combination"]) assert.ok(shown.includes(text), text);
  assert.match(markup, /aria-label="Columns of orders"/);
  assert.match(markup, /aria-label="Description of amount"/);
  assert.match(markup, /aria-label="Model description"/);
  assert.equal([...markup.matchAll(/<textarea/g)].length, 1 + 4, "the model's description and one field for each column");
  assert.equal((markup.match(/role="row"/g) ?? []).length, 1 + 4, "a header and a row for each column");
  // Nothing to save yet.
  assert.deepEqual(buttons(markup).filter((text) => /Save|Discard/.test(text)), []);
  // A neighbour with a file is a button that opens it; one without is only a name.
  const pressable = buttons(markup);
  for (const text of ["orders", "models/orders.yml", "stg_orders (model)", "report (model)"]) assert.ok(pressable.includes(text), `${text} in ${pressable.join(" | ")}`);
  assert.ok(!pressable.some((text) => text.includes("raw.orders")), "a source without a file is not a link");
});

test("what is typed shows as edited, counts in the counter, and offers Save N descriptions and Discard", () => {
  const drafts = new Drafts(undefined, () => undefined);
  drafts.edit(MODEL.node, columnKey("amount"), "What was paid.", "");
  drafts.edit(MODEL.node, MODEL_KEY, "One row per order, per day.", MODEL.description);
  const markup = screen(docsView(), drafts);
  const shown = words(markup);
  assert.ok(shown.includes("What was paid."), "the draft is in the field");
  assert.ok(shown.includes("One row per order, per day."));
  assert.ok(shown.includes("edited"), "the row says it is edited");
  assert.equal(shown.filter((line) => line === "edited").length, 1, "the model's description is no row");
  assert.ok(shown.includes("2 of 3 columns described"), "amount counts once it is typed");
  assert.ok(shown.includes("Save 2 descriptions"));
  assert.ok(shown.includes("Discard"));
  assert.match(markup, /title="Save \(Ctrl\+Enter\)"/);
  assert.match(markup, /aria-keyshortcuts="Control\+Enter"/);
  const mac = screen(docsView(), drafts, { mac: true });
  assert.match(mac, /title="Save \(Cmd\+Enter\)"/);
  assert.match(mac, /aria-keyshortcuts="Meta\+Enter"/);
  // One change says "1 description".
  const one = new Drafts(undefined, () => undefined);
  one.edit(MODEL.node, columnKey("amount"), "Paid.", "");
  assert.ok(words(screen(docsView(), one)).includes("Save 1 description"));
  // Typing the saved text again leaves nothing to save.
  one.edit(MODEL.node, columnKey("amount"), "", "");
  assert.ok(!words(screen(docsView(), one)).some((line) => line.startsWith("Save ")));
});

test("a save in progress says so and cannot be pressed again", () => {
  const drafts = new Drafts(undefined, () => undefined);
  drafts.edit(MODEL.node, columnKey("amount"), "Paid.", "");
  const markup = screen(docsView(), drafts, { saving: true });
  assert.ok(words(markup).includes("Saving…"));
  assert.match(markup, /<button[^>]*disabled=""[^>]*>Saving…<\/button>/);
});

test("a draft that is too long says so and cannot be saved", () => {
  const drafts = new Drafts(undefined, () => undefined);
  drafts.edit(MODEL.node, columnKey("amount"), "a".repeat(MAX_DESCRIPTION_BYTES + 1), "");
  const markup = screen(docsView(), drafts);
  const shown = words(markup);
  assert.ok(shown.includes("Over 8 KB."));
  assert.ok(shown.includes("A description is over 8 KB. Shorten it to save."));
  assert.match(markup, /<button[^>]*disabled=""[^>]*>Save 1 description<\/button>/);
  assert.match(markup, /aria-invalid="true"/);
});

test("a model without an entry says where a save will write, and a model with one does not", () => {
  const without: ModelDocs = { ...MODEL, entry: null, writesTo: "models/marts/customer_keys.yml", createsFile: true };
  assert.ok(words(screen(docsView(without))).includes("Will be written to models/marts/customer_keys.yml, a new file"));
  assert.ok(words(screen(docsView({ ...without, createsFile: false }))).includes("Will be written to models/marts/customer_keys.yml"));
  assert.ok(!words(screen(docsView())).some((line) => line.startsWith("Will be written")));
});

test("descriptions written with Jinja are shown, with the reason, and cannot be edited", () => {
  const model: ModelDocs = {
    ...MODEL,
    descriptionReadOnly: true,
    description: "Rendered text of the doc block.",
    columns: [column("id", "Rendered column text.", { readOnly: true }), column("amount", "")],
  };
  const markup = screen(docsView(model));
  const shown = words(markup);
  assert.ok(shown.includes("Rendered text of the doc block.") && shown.includes("Rendered column text."));
  assert.equal(shown.filter((line) => line === "Written with Jinja. Edit it in the properties file.").length, 2, "the model's, and the one column's");
  const fields = [...markup.matchAll(/<textarea([^>]*)>/g)].map((match) => /readonly=""/.test(match[1]));
  assert.deepEqual(fields, [true, true, false], "the model's description, id, amount");
});

test("a model that cannot be edited says why and has no field to edit", () => {
  const sentence = "The columns of orders are written in brackets in orders.yml. Edit the file.";
  const markup = screen(docsView({ ...MODEL, notEditable: sentence }));
  assert.ok(words(markup).includes(sentence));
  const fields = [...markup.matchAll(/<textarea([^>]*)>/g)].map((match) => /readonly=""/.test(match[1]));
  assert.ok(fields.length > 0 && fields.every(Boolean));
  assert.ok(!words(markup).some((line) => line.startsWith("Will be written")), "a save writes nothing");
});

test("a model whose columns are from the last analysis says so", () => {
  assert.ok(words(screen(docsView({ ...MODEL, stale: true }))).includes("The columns are from the last analysis: the SQL has changed since."));
  assert.ok(!words(screen(docsView())).includes("The columns are from the last analysis: the SQL has changed since."));
});

test("the answer of the last save is a line above the table", () => {
  const ok = screen(docsView(), undefined, { status: { ok: true, text: "Wrote 2 descriptions to models/orders.yml." } });
  assert.ok(words(ok).includes("Wrote 2 descriptions to models/orders.yml."));
  assert.match(ok, /role="status"/);
  const refused = screen(docsView(), undefined, { status: { ok: false, text: "The entry is written in brackets." } });
  assert.match(refused, /role="alert"/);
});

test("a wide model has a filter and Not described only; a narrow one has not", () => {
  const wide: ModelDocs = { ...MODEL, columns: Array.from({ length: 60 }, (_, at) => column(`c_${at}`, at % 2 === 0 ? "Said." : "")) };
  const markup = screen(docsView(wide));
  assert.match(markup, /type="search"[^>]*aria-label="Filter columns"|aria-label="Filter columns"[^>]*type="search"/);
  assert.ok(buttons(markup).includes("Not described only"));
  assert.match(markup, /aria-pressed="false"/);
  assert.ok(words(markup).includes("30 of 60 columns described"));
  assert.equal((markup.match(/role="row"/g) ?? []).length, 61);
  const narrow = screen(docsView());
  assert.ok(!narrow.includes('type="search"'));
  assert.ok(!buttons(narrow).includes("Not described only"));
});

test("a model that returns no column says so instead of an empty table", () => {
  const markup = screen(docsView({ ...MODEL, columns: [], parents: [], children: [], tests: [] }));
  assert.ok(words(markup).includes("dbt S2 can read no column of this model. They appear here once the SQL compiles."));
  assert.ok(words(markup).includes("No columns"));
  assert.ok(!markup.includes('role="table"'));
  assert.equal(words(markup).filter((line) => line === "None").length, 2, "no model it depends on, none that uses it");
});

test("a state without a model is one sentence and at most one button", () => {
  for (const why of ["noProject", "noEditor", "notAModel", "notAnEntry", "scratch", "indexing", "serverDown", "failed"] as const) {
    const view = noticeView(why, { canConvert: why === "scratch", detail: why === "failed" ? "boom" : undefined });
    const markup = screen(view);
    assert.equal(view.kind, "notice");
    if (view.kind !== "notice") continue;
    const shown = words(markup);
    assert.ok(shown.includes(view.text), why);
    assert.ok(buttons(markup).length <= 1, `${why}: ${buttons(markup).join(", ")}`);
    assert.equal(buttons(markup).length, view.action === null ? 0 : 1, why);
    assert.ok(!markup.includes("<textarea"), `${why}: no fields`);
    assert.match(markup, why === "failed" ? /role="alert"/ : /role="status"/);
  }
  assert.deepEqual(buttons(screen(noticeView("noProject"))), ["Open Folder"]);
  assert.deepEqual(buttons(screen(noticeView("failed", { detail: "boom" }))), ["Retry"]);
  assert.ok(words(screen(noticeView("failed", { detail: "boom" }))).includes("boom"));
  assert.match(screen(noticeView("indexing")), /class="load on"/, "the thin bar moves while the project is indexed");
  assert.match(screen(docsView()), /class="load"/);
});

test("before the first answer the tab shows its shape, not a blank panel", () => {
  const markup = screen(null);
  assert.match(markup, /aria-busy="true"/);
  assert.match(markup, /aria-label="Loading"/);
});

test("everything the project says is drawn as text: markup and Markdown stay as typed", () => {
  const hostile = '<b>bold</b> **strong** [link](https://evil.example) <img src=x onerror="alert(1)"> <script>alert(1)</script> &amp;';
  const model: ModelDocs = {
    ...MODEL,
    name: `<i>${MODEL.name}</i>`,
    kind: "<u>model</u>",
    tags: [hostile],
    writesTo: "<em>models/orders.yml</em>",
    description: hostile,
    columns: [column("<b>id</b>", hostile, { dataType: "<s>bigint</s>", tests: [hostile] })],
    tests: [hostile],
    parents: [{ name: hostile, kind: "model", uri: "file:///work/x.sql" }],
    children: [{ name: hostile, kind: "<b>seed</b>", uri: null }],
    notEditable: null,
    stale: true,
  };
  const markups = [
    screen(docsView(model)),
    screen(docsView({ ...model, notEditable: hostile })),
    screen(docsView({ ...model, entry: null, writesTo: hostile })),
    screen(noticeView("failed", { detail: hostile })),
    screen(docsView(model), undefined, { status: { ok: false, text: hostile } }),
  ];
  for (const markup of markups) {
    for (const tag of ["<b>", "<i>", "<u>", "<s>", "<em>", "<img", "<script", "<a ", "<a>"]) assert.ok(!markup.includes(tag), `${tag} in the markup`);
    assert.ok(!/<[^>]*\son\w+=/.test(markup), "no attribute made of the text");
    assert.ok(!/href=/.test(markup), "no link made of Markdown");
  }
  const shown = words(markups[0]);
  assert.ok(shown.includes(hostile), "the description, as typed");
  assert.ok(shown.includes("<b>id</b>") && shown.includes("<s>bigint</s>") && shown.includes("<i>orders</i>"));
  assert.ok(markups[0].includes("&lt;b&gt;bold&lt;/b&gt; **strong** [link](https://evil.example)"), "escaped, and no Markdown read");
  assert.ok(words(markups[1]).includes(hostile), "the sentence of a model that cannot be edited");
  assert.ok(words(markups[3]).includes(hostile));
  // The page is drawn by text nodes only: no code path reads HTML.
  for (const file of ["DocsApp.tsx", "Columns.tsx", "drafts.ts", "api.ts", "main.tsx"]) {
    const source = fs.readFileSync(new URL(`../../src/webview/docs/${file}`, import.meta.url), "utf8");
    assert.ok(!/dangerouslySetInnerHTML|innerHTML|outerHTML|insertAdjacentHTML|document\.write|\beval\(|new Function/.test(source), `${file} makes markup of text`);
    assert.ok(!/https?:\/\//.test(source.replace(/\/\/.*$/gm, "")), `${file} names an external resource`);
  }
});

// The drafts

test("a draft is kept per model, and typing the saved text again leaves none", () => {
  const drafts = new Drafts(undefined, () => undefined);
  drafts.edit("a", columnKey("x"), "typed in a", "");
  drafts.edit("b", columnKey("x"), "typed in b", "");
  drafts.edit("a", MODEL_KEY, "model a", "old");
  assert.equal(drafts.getText("a", columnKey("x")), "typed in a");
  assert.equal(drafts.getText("b", columnKey("x")), "typed in b");
  assert.deepEqual([...drafts.draftOf("a").columns], [["x", "typed in a"]]);
  assert.equal(drafts.draftOf("a").description, "model a");
  assert.equal(drafts.draftOf("elsewhere").description, undefined);
  drafts.edit("a", columnKey("x"), "", "");
  assert.equal(drafts.getText("a", columnKey("x")), undefined, "as saved: no draft");
  drafts.discard("a");
  assert.equal(drafts.getText("a", MODEL_KEY), undefined);
  assert.equal(drafts.getText("b", columnKey("x")), "typed in b", "Discard is for the model on screen");
});

test("a keystroke is heard by its own field, the counters and the line that says how the last save went, and by no other field", () => {
  const drafts = new Drafts(undefined, () => undefined);
  const heard: string[] = [];
  drafts.subscribe("m", columnKey("a"), () => heard.push("a"));
  drafts.subscribe("m", columnKey("b"), () => heard.push("b"));
  drafts.subscribe("m", MODEL_KEY, () => heard.push("model"));
  drafts.subscribe("other", columnKey("a"), () => heard.push("other a"));
  drafts.subscribeAll(() => heard.push("counters"));
  drafts.subscribeEdits(() => heard.push("typing"));
  const revision = drafts.revision();
  drafts.edit("m", columnKey("a"), "x", "");
  assert.deepEqual(heard, ["a", "counters", "typing"]);
  assert.notEqual(drafts.revision(), revision);
  heard.length = 0;
  // What a save wrote is no draft any more, and typing is not what is heard then.
  drafts.dropSent({ node: "m", columns: [{ name: "a", description: "x" }] });
  assert.deepEqual(heard, ["a", "counters"]);
  assert.equal(drafts.getText("m", columnKey("a")), undefined);
});

test("what a save wrote goes, and what was typed while it was written stays", () => {
  const drafts = new Drafts(undefined, () => undefined);
  drafts.edit("m", columnKey("a"), "  Paid.  ", "");
  drafts.edit("m", columnKey("b"), "Typed after the save started", "");
  drafts.edit("m", MODEL_KEY, "Model.", "");
  const sent: SaveRequest = { node: "m", description: "Model.", columns: [{ name: "a", description: "Paid." }, { name: "b", description: "Typed" }] };
  drafts.dropSent(sent);
  assert.equal(drafts.getText("m", columnKey("a")), undefined, "sent as cleaned: gone");
  assert.equal(drafts.getText("m", columnKey("b")), "Typed after the save started", "it changed since");
  assert.equal(drafts.getText("m", MODEL_KEY), undefined);
  assert.deepEqual([...drafts.draftOf("m").columns], [["b", "Typed after the save started"]]);
});

test("the drafts are written to the webview's state a moment after the last keystroke, and read back", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const written: unknown[] = [];
  const drafts = new Drafts(undefined, (saved) => written.push(saved));
  drafts.edit("m", columnKey("a"), "one", "");
  t.mock.timers.tick(200);
  drafts.edit("m", columnKey("a"), "one two", "");
  t.mock.timers.tick(200);
  assert.deepEqual(written, [], "a burst of keystrokes is one write");
  t.mock.timers.tick(150);
  assert.deepEqual(written, [{ drafts: [{ node: "m", columns: [["a", "one two"]] }] }]);
  const again = new Drafts(written[0] as ConstructorParameters<typeof Drafts>[0], () => undefined);
  assert.equal(again.getText("m", columnKey("a")), "one two", "back after a reload");
  drafts.discard("m");
  t.mock.timers.tick(400);
  assert.deepEqual(written[1], { drafts: [] }, "a discarded draft is not kept");
});
