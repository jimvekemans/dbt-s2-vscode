import assert from "node:assert/strict";
import { test } from "node:test";
import type { PlanStep } from "../src/generated/PlanStep";
import { gatherFindings, stepDescription, stepLabel } from "../src/planText";

const step = (more: Partial<PlanStep>): PlanStep => ({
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

test("a_plan_step_reads_with_its_rows_and_time", () => {
  assert.equal(stepLabel(step({ detail: "dbt_s2_fixture.orders AS o" })), "ColumnStoreScan dbt_s2_fixture.orders AS o");
  assert.equal(stepDescription(step({ estimatedRows: 400000 })), "est 400,000 rows");
  assert.equal(stepDescription(step({ estimatedRows: 7, actualRows: 7, actualMillis: 5 })), "7 rows · 5 ms (est 7)");
  assert.equal(stepDescription(step({})), "");
});

test("the_explain_tree_flags_repartition_and_broadcast", () => {
  const broadcast = step({ operator: "Broadcast", flag: "broadcast", finding: "Every row of customers is copied to every leaf." });
  const tree = [step({ operator: "Gather", children: [step({ operator: "Repartition", flag: "repartition", finding: "Rows are sent between leaves.", children: [broadcast] })] })];
  assert.deepEqual(gatherFindings(tree), ["Rows are sent between leaves.", "Every row of customers is copied to every leaf."]);
});
