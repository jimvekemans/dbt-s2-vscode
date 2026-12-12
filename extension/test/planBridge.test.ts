import assert from "node:assert/strict";
import { test } from "node:test";
import type { PlanResult } from "../src/generated/PlanResult";
import type { PlanStep } from "../src/generated/PlanStep";
import { isPlanLocation, panelTitle, parsePlanMessage, viewOf } from "../src/planBridge";

const result = (more: Partial<PlanResult>): PlanResult => ({
  kind: "explain",
  outcome: "plan",
  header: "customer_orders · default · plan · 0.1 s",
  model: "customer_orders",
  cte: null,
  steps: [],
  raw: null,
  profilePrompt: null,
  problem: null,
  sql: null,
  statementToken: null,
  ...more,
});

test("the_tab_is_titled_with_the_model_or_its_cte", () => {
  assert.equal(panelTitle(result({})), "Query Plan · customer_orders");
  assert.equal(panelTitle(result({ cte: "paid" })), "Query Plan · customer_orders.paid");
});

test("a_plan_becomes_a_diagram_and_anything_else_a_message", () => {
  const plan = viewOf(result({ kind: "profile" }));
  assert.deepEqual(plan, { kind: "plan", planKind: "profile", header: "customer_orders · default · plan · 0.1 s", steps: [] });
  const refused = viewOf(result({ outcome: "notSent", problem: { message: "Not sent: no such table.", code: null, command: null } }));
  assert.deepEqual(refused, { kind: "message", text: "Not sent: no such table.", working: false });
  const stopped = viewOf(result({ outcome: "cancelled", header: "customer_orders · cancelled" }));
  assert.deepEqual(stopped, { kind: "message", text: "customer_orders · cancelled", working: false });
});

test("the_webview_may_ask_only_for_what_the_panel_does", () => {
  assert.deepEqual(parsePlanMessage({ type: "ready" }), { type: "ready" });
  assert.deepEqual(parsePlanMessage({ type: "profile" }), { type: "profile" });
  assert.deepEqual(parsePlanMessage({ type: "openRaw" }), { type: "openRaw" });
  const range = { start: { line: 1, character: 0 }, end: { line: 1, character: 12 } };
  assert.deepEqual(parsePlanMessage({ type: "open", uri: "file:///shop/models/orders.sql", range }), { type: "open", uri: "file:///shop/models/orders.sql", range });
});

test("anything_else_the_webview_posts_is_dropped", () => {
  assert.equal(parsePlanMessage(null), undefined);
  assert.equal(parsePlanMessage("ready"), undefined);
  assert.equal(parsePlanMessage({ type: "delete" }), undefined);
  assert.equal(parsePlanMessage({ type: "open", uri: "", range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } } }), undefined);
  assert.equal(parsePlanMessage({ type: "open", uri: "file:///a.sql", range: { start: { line: -1, character: 0 }, end: { line: 0, character: 0 } } }), undefined);
  assert.equal(parsePlanMessage({ type: "open", uri: "file:///a.sql" }), undefined);
});

test("the webview may open only a place the plan holds", () => {
  const range = { start: { line: 1, character: 2 }, end: { line: 1, character: 9 } };
  const step = { location: { uri: "file:///p/models/a.sql", range } } as unknown as PlanStep;
  const plan = viewOf(result({ steps: [step, { location: null } as unknown as PlanStep] }));
  assert.equal(isPlanLocation(plan, "file:///p/models/a.sql", range), true);
  assert.equal(isPlanLocation(plan, "file:///etc/passwd", range), false);
  assert.equal(isPlanLocation(plan, "file:///p/models/a.sql", { ...range, end: { line: 2, character: 0 } }), false);
  assert.equal(isPlanLocation(undefined, "file:///p/models/a.sql", range), false);
  assert.equal(isPlanLocation({ kind: "message", text: "x", working: false }, "file:///p/models/a.sql", range), false);
});
