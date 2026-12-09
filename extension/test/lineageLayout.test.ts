import assert from "node:assert/strict";
import { test } from "node:test";
import type { GraphColumn } from "../src/generated/GraphColumn";
import type { GraphPayload } from "../src/generated/GraphPayload";
import { layoutGraph, sizeNodes } from "../src/webview/layout";
import fixture from "../dev/fixture.json";

const path = (fixture as unknown as { columns: Record<string, GraphPayload> }).columns.amount_total;

test("the path of a column says how each column is transformed, until the transformations are hidden", async () => {
  const shown = await layoutGraph(path, new Set());
  const labels = shown.edges.map((e) => e.label?.text).filter(Boolean);
  assert.ok(labels.includes("aggregated") && labels.includes("join key"), labels.join(", "));

  const hidden = await layoutGraph(path, new Set(), undefined, false);
  assert.deepEqual(
    hidden.edges.map((e) => e.label),
    hidden.edges.map(() => null),
  );
  // The lines stay: a filter or join still reads as one, dashed.
  assert.equal(
    hidden.edges.filter((e) => e.rowUse).length,
    shown.edges.filter((e) => e.rowUse).length,
  );
  assert.ok(hidden.edges.length > 0);
});

test("a card with a primary key column has room for its key", () => {
  const column = (primaryKey: boolean): GraphColumn => ({
    name: "order_line_identifier",
    dataType: "bigint",
    coverage: "traced",
    note: null,
    primaryKey,
  });
  const graph = (primaryKey: boolean): GraphPayload => ({
    centre: "model.shop.lines",
    column: null,
    stale: false,
    edges: [],
    nodes: [
      {
        id: "model.shop.lines",
        display: "lines",
        kind: "model",
        layer: "marts",
        color: null,
        materialization: "table",
        distance: 0,
        uri: null,
        columns: [column(primaryKey)],
        problem: null,
      },
    ],
  });
  const open = new Set(["model.shop.lines"]);
  const [plain] = sizeNodes(graph(false), open);
  const [keyed] = sizeNodes(graph(true), open);
  assert.equal(keyed.width - plain.width, 20);
});
