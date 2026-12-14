// Runs as out/test/lineageLabels.test.mjs. What a label of the Lineage panel says about where its transformation is.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { GraphEdge } from "../src/generated/GraphEdge";
import { labelTitle, placeText } from "../src/webview/RoutedEdge";

const at = (line: number) => ({ uri: "file:///w/models/marts/dim%20customers.sql", range: { start: { line, character: 4 }, end: { line, character: 20 } } });
const edge = (over: Partial<GraphEdge>): { edge: GraphEdge } => ({
  edge: { kind: "column", from: { node: "a", column: "amount" }, to: { node: "b", column: "lifetime_value" }, label: "aggregated", at: at(6), ...over },
});

test("a place is the file's name, decoded, and its line from 1", () => {
  assert.equal(placeText("file:///w/models/orders.sql", 0), "orders.sql:1");
  assert.equal(placeText("file:///w/models/dim%20customers.sql?x#y", 11), "dim customers.sql:12");
  assert.equal(placeText("file:///w/models/%E0%A4%A.sql", 2), "%E0%A4%A.sql:3", "a bad escape is shown as it is");
});

test("the tooltip names the column, what is done to it, and where a click goes", () => {
  assert.equal(labelTitle(edge({}), "aggregated"), "lifetime_value aggregated: open dim customers.sql:7");
  assert.equal(labelTitle(edge({ kind: "rows", from: { node: "a", column: "order_id" }, to: { node: "b", column: null }, label: "join key" }), "join key"), "order_id join key: open dim customers.sql:7");
  assert.equal(labelTitle(edge({ at: null }), "aggregated"), "aggregated", "no place: no promise of one");
});
