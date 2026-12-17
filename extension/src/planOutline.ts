// The plan under the Explain row: its rows in words, and the ids that keep them in place. No `vscode` import: unit-tested.

import { EXPLAIN_ROW, planCommandRows, type ActionRow } from "./actionsText";
import type { PlanResult } from "./generated/PlanResult";
import type { PlanStep } from "./generated/PlanStep";
import { describeMoves } from "./planCards";
import { gatherFindings } from "./planText";

/** What the row below Explain says while nothing is explained. */
export const PLAN_WELCOME = "While live, choose Explain above a model or a scratch SQL statement to see SingleStore's plan here.";

/** A row of the outline: a sentence, one of the three commands, or a step of the plan. */
export type PlanNode =
  | { kind: "message"; id: string; text: string; tooltip: string | undefined; icon: string; muted: boolean; parent: undefined }
  | { kind: "command"; id: string; row: ActionRow; parent: undefined }
  | { kind: "step"; id: string; step: PlanStep; path: number[]; parent: PlanNode | undefined };

/** The prefix of the ids of one result: the next result is a new outline, with its own state. */
export const outlineBase = (serial: number): string => `${EXPLAIN_ROW}#${serial}`;

/** A sentence of its own: `id` is unique in the tree, as the ids of the outline are. */
export function messageNode(id: string, text: string, look: { icon: string; tooltip?: string; muted?: boolean }): PlanNode {
  return { kind: "message", id, text, tooltip: look.tooltip ?? text, icon: look.icon, muted: look.muted ?? false, parent: undefined };
}

export const welcomeNode = (base: string): PlanNode => messageNode(`${base}/welcome`, PLAN_WELCOME, { icon: "info", muted: true });

/** What was explained, as the plan names it: the model, or the CTE of it. */
export function explainedWhat(result: Pick<PlanResult, "model" | "cte">): string {
  return result.cte ? `${result.model}.${result.cte}` : result.model;
}

function stepNode(id: string, step: PlanStep, path: number[], parent: PlanNode | undefined): PlanNode {
  return { kind: "step", id, step, path, parent };
}

/** The steps right below a step; a step's id is its parent's and its place, so that a row keeps its id while the outline stays. */
export function childSteps(parent: Extract<PlanNode, { kind: "step" }>): PlanNode[] {
  return parent.step.children.map((step, index) => stepNode(`${parent.id}.${index}`, step, [...parent.path, index], parent));
}

/**
 * Everything under the Explain row for a result: the header of what ran first; for a plan, the three commands, how many
 * steps move rows and the steps; for anything else, the problem in words.
 */
export function outline(base: string, result: PlanResult): PlanNode[] {
  const plan = result.outcome === "plan";
  const header: PlanNode = { kind: "message", id: `${base}/header`, text: result.header, tooltip: result.header, icon: plan ? "info" : "warning", muted: false, parent: undefined };
  if (!plan) {
    const problem = result.problem;
    const detail: PlanNode[] = problem ? [{ kind: "message", id: `${base}/problem`, text: problem.message, tooltip: problem.command ?? problem.message, icon: "warning", muted: false, parent: undefined }] : [];
    return [header, ...detail];
  }
  const commands = planCommandRows().map((row): PlanNode => ({ kind: "command", id: row.id, row, parent: undefined }));
  const moving = gatherFindings(result.steps).length;
  const moves = moving === 0 ? [] : [messageNode(`${base}/moves`, describeMoves(moving), { icon: "warning" })];
  const steps = result.steps.map((step, index) => stepNode(`${base}/step/${index}`, step, [index], undefined));
  return [header, ...commands, ...moves, ...steps];
}
