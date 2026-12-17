// Runs as out/test/traceText.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { ColumnAt } from "../src/generated/ColumnAt";
import type { ColumnRef } from "../src/generated/ColumnRef";
import type { TraceItem } from "../src/generated/TraceItem";
import type { TraceLevel } from "../src/generated/TraceLevel";
import {
  TRACE_NO_COLUMN,
  TRACE_STALE,
  TRACE_WELCOME,
  askFor,
  columnNodes,
  failedNode,
  itemLook,
  levelNodes,
  noteNode,
  rootNodes,
  sameTrace,
  traceDescription,
  welcomeNode,
  type TraceNode,
} from "../src/traceText";

const orders: ColumnRef = { node: "model.shop.customer_orders", display: "customer_orders", column: "paid_amount" };
const at = (more: Partial<ColumnAt> = {}): ColumnAt => ({ name: "paid_amount", kind: "output", columns: [orders], stale: false, ...more });
const item = (more: Partial<TraceItem> = {}): TraceItem => ({
  node: "model.shop.stg_payments",
  model: "stg_payments",
  column: "amount",
  layer: "staging",
  how: "renamed",
  note: null,
  location: null,
  expandable: true,
  ...more,
});
const level = (more: Partial<TraceLevel> = {}): TraceLevel => ({ column: orders, direction: "upstream", items: [item()], gap: null, stale: false, ...more });
const BASE = "file.trace#1";

function every(nodes: TraceNode[], visit: (node: TraceNode) => void): void {
  for (const node of nodes) visit(node);
}

test("the description of a held trace is the column, or the step and where it is", () => {
  assert.equal(traceDescription(at()), "paid_amount · customer_orders");
  assert.equal(traceDescription(at({ name: "paid", kind: "step" })), "paid, inside this model");
  assert.equal(traceDescription(at({ kind: "upstream" })), "paid_amount · customer_orders");
});

test("two lookups are one trace when the word and its columns are the same", () => {
  assert.equal(sameTrace(at(), at()), true);
  assert.equal(sameTrace(at(), at({ stale: true })), true, "staleness is no other column");
  assert.equal(sameTrace(at(), at({ name: "other" })), false);
  assert.equal(sameTrace(at(), at({ columns: [{ ...orders, column: "amount" }] })), false);
});

test("a trace starts with Comes from and Feeds into, and a step inside a model has no Feeds into", () => {
  const roots = rootNodes(BASE, at());
  assert.deepEqual(roots.map((n) => (n.kind === "group" ? n.direction : n.kind)), ["upstream", "downstream"]);
  assert.deepEqual(roots.map((n) => n.id), [`${BASE}/up`, `${BASE}/down`]);
  assert.deepEqual(rootNodes(BASE, at({ kind: "step" })).map((n) => n.id), [`${BASE}/up`]);
  assert.ok(roots.every((n) => n.parent === undefined), "right below the Trace Column row");
});

test("an answer older than the last save says so, first, with its tooltip", () => {
  const [first, ...rest] = rootNodes(BASE, at({ stale: true }));
  assert.equal(first.kind, "message");
  assert.equal(first.kind === "message" && first.text, TRACE_STALE);
  assert.equal(first.kind === "message" && first.tooltip, "This refreshes after the project is read again.");
  assert.equal(rest.length, 2);
  assert.equal(rootNodes(BASE, at()).some((n) => n.kind === "message"), false);
});

test("the sentences of an empty trace are the old ones", () => {
  assert.equal(TRACE_WELCOME, "Put the cursor on a column in a model to see where it comes from and what it feeds.");
  assert.equal(TRACE_NO_COLUMN, "Put the cursor on a column name in a model, then run Trace Column again.");
  const welcome = welcomeNode(BASE);
  assert.equal(welcome.kind === "message" && welcome.text, TRACE_WELCOME);
  assert.equal(welcome.kind === "message" && welcome.tone, "muted");
  const note = noteNode(BASE, "No lineage here: this file is a macro.");
  assert.equal(note.kind === "message" && note.text, "No lineage here: this file is a macro.");
  assert.notEqual(welcome.id, note.id);
});

test("every row of a trace has an id of its own, built from the path to it, also for the same column on two paths", () => {
  const [up, down] = rootNodes(BASE, at());
  const first = levelNodes(up, "upstream", level({ items: [item(), item({ column: "amount", how: "cast" })] }));
  const second = levelNodes(down, "downstream", level({ items: [item()] }));
  const deeper = levelNodes(first[0], "upstream", level({ items: [item({ model: "raw_payments", node: "source.shop.raw.payments" })] }));
  const ids = [up, down, ...first, ...second, ...deeper].map((n) => n.id);
  assert.equal(new Set(ids).size, ids.length, ids.join(", "));
  assert.deepEqual(first.map((n) => n.id), [`${BASE}/up/0`, `${BASE}/up/1`]);
  assert.equal(first[0].parent, up);
  assert.equal(deeper[0].parent, first[0]);
  assert.equal(first[0].id.startsWith(`${BASE}/`), true);
});

test("a level that is empty or cut short says why, in a row of its own", () => {
  const [up, down] = rootNodes(BASE, at());
  const none = levelNodes(up, "upstream", level({ items: [] }));
  assert.equal(none.length, 1);
  assert.equal(none[0].kind === "message" && none[0].text, "Nothing further upstream");
  const unused = levelNodes(down, "downstream", level({ items: [] }))[0];
  assert.equal(unused.kind === "message" && unused.text, "Not used by any other model");
  const gap = levelNodes(up, "upstream", level({ items: [], gap: "This column is not traced: it comes from a macro." }));
  assert.equal(gap.length, 1);
  assert.equal(gap[0].kind === "message" && gap[0].tone, "warning");
  const both = levelNodes(up, "upstream", level({ gap: "Not traced further." }));
  assert.deepEqual(both.map((n) => n.kind), ["item", "message"], "the items first, then why it stops");
  assert.equal(failedNode(up, "no answer").kind, "message");
  assert.equal(failedNode(up, "no answer").id, `${up.id}/error`);
});

test("a row asks for what opens it: a level from the server, the columns of a step, or nothing", () => {
  const [up, down] = rootNodes(BASE, at());
  assert.deepEqual(askFor(up), { kind: "level", column: orders, direction: "upstream" });
  assert.deepEqual(askFor(down), { kind: "level", column: orders, direction: "downstream" });
  const step = rootNodes(BASE, at({ kind: "step", columns: [orders, { ...orders, column: "amount" }] }))[0];
  assert.equal(askFor(step)?.kind, "columns");
  const [child] = levelNodes(up, "upstream", level());
  assert.deepEqual(askFor(child), { kind: "level", column: { node: "model.shop.stg_payments", display: "stg_payments", column: "amount" }, direction: "upstream" });
  const [rowUse] = levelNodes(down, "downstream", level({ items: [item({ column: null, how: "filter" })] }));
  assert.equal(askFor(rowUse), undefined, "a model that filters on the column has no column to trace on");
  assert.equal(askFor(noteNode(BASE, "x")), undefined);
});

test("the columns a step is built from open as columns of the model, each to be traced on", () => {
  const [step] = rootNodes(BASE, at({ kind: "step", name: "paid", columns: [orders, { ...orders, column: "amount" }] }));
  const rows = columnNodes(step, [orders, { ...orders, column: "amount" }]);
  assert.deepEqual(rows.map((n) => n.id), [`${BASE}/up/0`, `${BASE}/up/1`]);
  every(rows, (n) => {
    assert.equal(n.kind, "item");
    assert.equal(n.parent, step);
    assert.equal(askFor(n)?.kind, "level");
  });
  assert.equal(itemLook((rows[0] as { item: TraceItem }).item).opens, true);
});

test("an item reads as its column, the model it is in, how it is made and what is unusual", () => {
  const plain = itemLook(item());
  assert.deepEqual([plain.label, plain.description, plain.icon, plain.warns, plain.opens], ["amount", "stg_payments · renamed", "symbol-field", false, true]);
  assert.equal(plain.speech, "amount, stg_payments, renamed");
  assert.match(plain.tooltip, /^\*\*stg_payments\.amount\*\* · renamed\n\nIn staging$/);
  const noted = itemLook(item({ note: "may come from more than one table" }));
  assert.equal(noted.icon, "warning");
  assert.equal(noted.warns, true);
  assert.equal(noted.description, "stg_payments · renamed · may come from more than one table");
  assert.match(noted.tooltip, /\$\(warning\) may come from more than one table$/);
});

test("a model's use of the column to pick or join rows is a filter row, and does not open", () => {
  const use = itemLook(item({ column: null, how: "group key", layer: null, expandable: false }));
  assert.deepEqual([use.label, use.description, use.icon, use.opens], ["stg_payments", "grouped by", "filter", false]);
  assert.match(use.tooltip, /uses this column to choose or combine its rows \(grouped by\)\.$/);
  assert.match(itemLook(item({ column: null, how: "", layer: null })).tooltip, /\(filter or join\)\.$/);
  const copied = itemLook(item({ how: "copied", expandable: false }));
  assert.equal(copied.opens, false);
});
