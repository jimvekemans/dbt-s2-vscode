// Everything the diagram draws from a plan, worked out once: no `vscode`, no React.

import type { PlanStep } from "./generated/PlanStep";
import { describeCard, gatherSteps, rowWeights, timeShares, type Card, type StepAt } from "./planCards";
import { layoutPlan, sizeCard, type PlacedBox, type PlanLayout } from "./planLayout";

export interface PlanModel {
  steps: StepAt[];
  cards: Map<string, Card>;
  /** What a screen reader says of each card, by step key. */
  labels: Map<string, string>;
  shares: Map<string, number>;
  weights: Map<string, number>;
  layout: PlanLayout;
  /** Steps flagged as moving rows between leaves. */
  moves: number;
}

/** `Read a columnstore table. ColumnStoreScan. dbt_s2_fixture.orders AS o. 800,000 rows.` */
function describeLabel(card: Card): string {
  const table = card.table && (card.alias ? `${card.table} AS ${card.alias}` : card.table);
  const parts = [card.title, card.engine, table, card.detail, card.join, card.rows, card.estimate, card.time?.text, card.sent, card.banner];
  return parts.filter(Boolean).join(". ") + ".";
}

export function buildModel(plan: readonly PlanStep[]): PlanModel {
  const steps = gatherSteps(plan);
  const shares = timeShares(plan);
  const cards = new Map(steps.map((at) => [at.key, describeCard(at.step, shares.get(at.key) ?? null)]));
  const sizes = new Map(steps.map((at) => [at.step, sizeCard(cards.get(at.key)!)]));
  return {
    steps,
    cards,
    labels: new Map([...cards].map(([key, card]) => [key, describeLabel(card)])),
    shares,
    weights: rowWeights(plan),
    layout: layoutPlan(plan, (step) => sizes.get(step)!),
    moves: steps.filter((at) => at.step.flag !== null).length,
  };
}

export type Way = "up" | "down" | "left" | "right";

/** The step an arrow key leads to from `key`: the one it feeds, the first that feeds it, or along its row. */
export function stepNextTo(model: PlanModel, key: string, way: Way): string | null {
  const boxes = model.layout.boxes;
  const here = boxes.find((box) => box.key === key);
  if (!here) return null;
  const byPlace = (a: PlacedBox, b: PlacedBox) => a.x - b.x;
  if (way === "up") return here.parent;
  if (way === "down") return boxes.filter((box) => box.parent === key).sort(byPlace)[0]?.key ?? null;
  const row = boxes.filter((box) => box.depth === here.depth).sort(byPlace);
  const at = row.indexOf(here) + (way === "right" ? 1 : -1);
  return row[at]?.key ?? null;
}
