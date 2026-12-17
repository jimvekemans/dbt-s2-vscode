// Runs as out/test/planOutline.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { planCommandRows } from "../src/actionsText";
import type { PlanResult } from "../src/generated/PlanResult";
import type { PlanStep } from "../src/generated/PlanStep";
import { PLAN_WELCOME, childSteps, explainedWhat, messageNode, outline, outlineBase, welcomeNode, type PlanNode } from "../src/planOutline";

const step = (more: Partial<PlanStep> = {}): PlanStep => ({
  operator: "ColumnStoreScan",
  detail: null,
  estimatedRows: null,
  actualRows: null,
  actualMillis: null,
  flag: null,
  finding: null,
  location: null,
  table: null,
  estimatedCost: null,
  networkBytes: null,
  fields: [],
  children: [],
  ...more,
});
const moves = (operator: string, children: PlanStep[] = []) => step({ operator, flag: "repartition", finding: "Rows are sent between leaves to be regrouped.", children });
const result = (more: Partial<PlanResult> = {}): PlanResult => ({
  kind: "explain",
  outcome: "plan",
  header: "customer_orders · default · plan · 0.2 s · 1 computed on the fly",
  model: "customer_orders",
  cte: null,
  steps: [step({ operator: "Gather", children: [moves("Repartition", [step({ operator: "Broadcast", flag: "broadcast", finding: "A copy of the table goes to every leaf.", children: [step()] })])] })],
  raw: "{}",
  profilePrompt: "Profile customer_orders?",
  problem: null,
  sql: null,
  statementToken: "token",
  ...more,
});
const BASE = outlineBase(3);

const text = (node: PlanNode) => (node.kind === "message" ? node.text : node.kind === "command" ? node.row.label : node.step.operator);
const flat = (nodes: PlanNode[]): PlanNode[] => nodes.flatMap((n) => [n, ...(n.kind === "step" ? flat(childSteps(n)) : [])]);

test("what was explained is the model, or the model and its CTE", () => {
  assert.equal(explainedWhat(result()), "customer_orders");
  assert.equal(explainedWhat(result({ cte: "paid" })), "customer_orders.paid");
  assert.equal(explainedWhat(result({ model: "checks.sql · line 3" })), "checks.sql · line 3");
});

test("under Explain a plan has its header first, then the three commands, how many steps move rows, and the steps", () => {
  const rows = outline(BASE, result());
  assert.deepEqual(rows.slice(0, 5).map(text), ["customer_orders · default · plan · 0.2 s · 1 computed on the fly", "Show Query Plan Diagram", "Profile", "Open Raw Plan", "2 steps move rows between leaves"]);
  assert.deepEqual(rows.slice(5).map(text), ["Gather"]);
  assert.equal(rows[0].kind === "message" && rows[0].tooltip, "customer_orders · default · plan · 0.2 s · 1 computed on the fly");
  assert.equal(rows[0].kind === "message" && rows[0].icon, "info");
});

test("the command rows are the pure text's own, with their commands", () => {
  const commands = outline(BASE, result()).filter((n) => n.kind === "command");
  assert.deepEqual(commands.map((n) => n.kind === "command" && n.row), planCommandRows());
  assert.deepEqual(commands.map((n) => n.id), planCommandRows().map((r) => r.id), "their ids are the rows' own, for every result");
});

test("one step that moves rows says so in the singular, and none says nothing", () => {
  const one = outline(BASE, result({ steps: [moves("Repartition")] }));
  assert.equal(text(one[4]), "1 step moves rows between leaves");
  const none = outline(BASE, result({ steps: [step({ operator: "Gather" })] }));
  assert.deepEqual(none.slice(4).map(text), ["Gather"]);
});

test("a result that is no plan has its header and the problem, and no command", () => {
  const refused = result({ outcome: "rejected", kind: "explain", header: "customer_orders · default · rejected", steps: [], problem: { message: "SingleStore does not accept this statement.", code: 1064, command: "dbt run --select stg_orders" } });
  const rows = outline(BASE, refused);
  assert.deepEqual(rows.map(text), ["customer_orders · default · rejected", "SingleStore does not accept this statement."]);
  assert.equal(rows.some((n) => n.kind === "command"), false);
  assert.equal(rows[0].kind === "message" && rows[0].icon, "warning");
  assert.equal(rows[1].kind === "message" && rows[1].tooltip, "dbt run --select stg_orders");
  const cancelled = outline(BASE, result({ outcome: "cancelled", header: "customer_orders · default · cancelled", steps: [], problem: null }));
  assert.deepEqual(cancelled.map(text), ["customer_orders · default · cancelled"], "the header says it, once");
});

test("the steps nest as the plan does, each with its path and its parent", () => {
  const all = flat(outline(BASE, result())).filter((n) => n.kind === "step");
  assert.deepEqual(all.map((n) => n.kind === "step" && n.path.join(".")), ["0", "0.0", "0.0.0", "0.0.0.0"]);
  assert.deepEqual(all.map(text), ["Gather", "Repartition", "Broadcast", "ColumnStoreScan"]);
  const [gather, repartition] = all;
  assert.equal(gather.parent, undefined, "right below the Explain row");
  assert.equal(repartition.parent, gather);
});

test("every row of an outline has an id of its own, and a result's ids are not the next result's", () => {
  const ids = (base: string) => flat(outline(base, result())).map((n) => n.id);
  const first = ids(outlineBase(1));
  assert.equal(new Set(first).size, first.length, first.join(", "));
  const second = ids(outlineBase(2));
  const own = (list: string[]) => list.filter((id) => !planCommandRows().some((r) => r.id === id));
  for (const id of own(second)) assert.equal(first.includes(id), false, `${id} is in both`);
  assert.ok(first.every((id) => id.startsWith("file.explain")), "every id is below the Explain row's");
});

test("nothing explained shows the old welcome sentence, muted, and a sentence of its own has its id", () => {
  assert.equal(PLAN_WELCOME, "While live, choose Explain above a model or a scratch SQL statement to see SingleStore's plan here.");
  const welcome = welcomeNode(BASE);
  assert.equal(welcome.kind === "message" && welcome.muted, true);
  assert.equal(text(welcome), PLAN_WELCOME);
  const sentence = messageNode(`${BASE}/message`, "Explaining…", { icon: "loading~spin" });
  assert.equal(sentence.kind === "message" && sentence.muted, false);
  assert.equal(sentence.kind === "message" && sentence.tooltip, "Explaining…");
  assert.notEqual(sentence.id, welcome.id);
});
