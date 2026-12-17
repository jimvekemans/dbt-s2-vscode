// What a plan step reads like in the outline under the Explain row. No `vscode` import: unit-tested.

import type { PlanStep } from "./generated/PlanStep";

const grouped = (n: number) => n.toLocaleString("en-US");

/** `ColumnStoreScan dbt_s2_fixture.orders AS o`. */
export function stepLabel(step: PlanStep): string {
  return step.detail ? `${step.operator} ${step.detail}` : step.operator;
}

/** `est 7 rows`, or after a profile `7 rows · 5 ms (est 7)`. */
export function stepDescription(step: PlanStep): string {
  const estimate = step.estimatedRows === null ? undefined : `est ${grouped(step.estimatedRows)}`;
  if (step.actualRows === null) return estimate ? `${estimate} rows` : "";
  const parts = [`${grouped(step.actualRows)} rows`];
  if (step.actualMillis !== null) parts.push(`${grouped(step.actualMillis)} ms`);
  return estimate ? `${parts.join(" · ")} (${estimate})` : parts.join(" · ");
}

/** Every flagged step's sentence, depth first. */
export function gatherFindings(steps: readonly PlanStep[]): string[] {
  return steps.flatMap((step) => [...(step.finding ? [step.finding] : []), ...gatherFindings(step.children)]);
}
