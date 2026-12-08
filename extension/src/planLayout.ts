// Where each step of a plan sits in the diagram: the answer at the top, the tables it reads at
// the bottom, rows flowing upward. No `vscode`, no React: unit-tested.

import type { PlanStep } from "./generated/PlanStep";
import { stepKey, type Card, type StepAt } from "./planCards";

export interface Size {
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

export interface PlacedBox extends Size, Point {
  key: string;
  path: number[];
  depth: number;
  /** The key of the step this one feeds; none for the answer. */
  parent: string | null;
}

/** The way rows take from a step up to the step it feeds. */
export interface PlacedLink {
  /** The key of the step the rows leave. */
  from: string;
  /** The key of the step they enter. */
  to: string;
  points: Point[];
}

export interface PlanLayout {
  boxes: PlacedBox[];
  links: PlacedLink[];
  width: number;
  height: number;
}

export interface Spacing {
  /** Between two cards side by side. */
  between: number;
  /** Between a card and the cards that feed it. */
  above: number;
  /** Around the whole diagram. */
  margin: number;
}

export const SPACING: Spacing = { between: 28, above: 56, margin: 24 };
export const CARD_WIDTH = 288;

interface Subtree {
  at: StepAt;
  size: Size;
  children: Subtree[];
  /** Room the subtree needs side by side: its widest row of cards. */
  extent: number;
}

function measureSubtree(step: PlanStep, path: number[], sizeOf: (step: PlanStep) => Size, between: number): Subtree {
  const children = step.children.map((child, index) => measureSubtree(child, [...path, index], sizeOf, between));
  const size = sizeOf(step);
  const side = children.reduce((sum, child) => sum + child.extent, 0) + between * Math.max(0, children.length - 1);
  return { at: { path, key: stepKey(path), depth: path.length - 1, step }, size, children, extent: Math.max(size.width, side) };
}

/** Each subtree keeps to its own stretch of the row, so no two cards can meet. */
function placeSubtree(tree: Subtree, left: number, tops: readonly number[], between: number, boxes: PlacedBox[], parent: string | null): PlacedBox {
  const box: PlacedBox = { key: tree.at.key, path: tree.at.path, depth: tree.at.depth, parent, x: 0, y: tops[tree.at.depth], ...tree.size };
  boxes.push(box);
  const side = tree.children.reduce((sum, child) => sum + child.extent, 0) + between * Math.max(0, tree.children.length - 1);
  let cursor = left + (tree.extent - side) / 2;
  const fed = tree.children.map((child) => {
    const placed = placeSubtree(child, cursor, tops, between, boxes, box.key);
    cursor += child.extent + between;
    return placed;
  });
  const centre = fed.length > 0 ? (fed[0].x + fed[0].width / 2 + fed[fed.length - 1].x + fed[fed.length - 1].width / 2) / 2 : left + tree.extent / 2;
  box.x = Math.min(Math.max(centre - box.width / 2, left), left + tree.extent - box.width);
  return box;
}

/** Up from the step the rows leave to the step they enter, along a line shared by its siblings. */
function routeLink(child: PlacedBox, parent: PlacedBox, above: number): PlacedLink {
  const start = { x: child.x + child.width / 2, y: child.y };
  const end = { x: parent.x + parent.width / 2, y: parent.y + parent.height };
  const bus = child.y - above / 2;
  const points = start.x === end.x ? [start, end] : [start, { x: start.x, y: bus }, { x: end.x, y: bus }, end];
  return { from: child.key, to: parent.key, points };
}

export function layoutPlan(steps: readonly PlanStep[], sizeOf: (step: PlanStep) => Size, spacing: Spacing = SPACING): PlanLayout {
  const { between, above, margin } = spacing;
  const trees = steps.map((step, index) => measureSubtree(step, [index], sizeOf, between));
  const heights: number[] = [];
  const measureLevels = (tree: Subtree) => {
    heights[tree.at.depth] = Math.max(heights[tree.at.depth] ?? 0, tree.size.height);
    tree.children.forEach(measureLevels);
  };
  trees.forEach(measureLevels);
  const tops = heights.map((_, depth) => margin + heights.slice(0, depth).reduce((sum, height) => sum + height + above, 0));
  const boxes: PlacedBox[] = [];
  let left = margin;
  for (const tree of trees) {
    placeSubtree(tree, left, tops, between, boxes, null);
    left += tree.extent + between;
  }
  const byKey = new Map(boxes.map((box) => [box.key, box]));
  const links = boxes.filter((box) => box.parent !== null).map((box) => routeLink(box, byKey.get(box.parent!)!, above));
  const width = Math.max(0, ...boxes.map((box) => box.x + box.width)) + margin;
  const height = Math.max(0, ...boxes.map((box) => box.y + box.height)) + margin;
  return { boxes, links, width: Math.max(width, 2 * margin), height: Math.max(height, 2 * margin) };
}

const LINES = { head: 52, table: 16, detail: 15, join: 16, rows: 18, estimate: 16, time: 28, sent: 16, banner: 28, foot: 10, gap: 2 };
const CHARS = { table: 34, detail: 38 };

const linesOf = (text: string, perLine: number) => Math.min(2, Math.max(1, Math.ceil(text.length / perLine)));

/** A table and a detail wrap to two lines at most; the rest is cut, and whole in the card's tooltip. */
export function countCardLines(card: Card): { table: number; detail: number } {
  const table = card.table ? linesOf(card.alias ? `${card.table} AS ${card.alias}` : card.table, CHARS.table) : 0;
  return { table, detail: card.detail ? linesOf(card.detail, CHARS.detail) : 0 };
}

/** As tall as what the card shows, so that the layout needs no measuring of the page. */
export function sizeCard(card: Card): Size {
  const lines = countCardLines(card);
  const parts = [
    LINES.head,
    lines.table > 0 ? lines.table * LINES.table + LINES.gap : 0,
    lines.detail > 0 ? lines.detail * LINES.detail + LINES.gap : 0,
    card.join ? LINES.join : 0,
    card.rows ? LINES.rows : 0,
    card.estimate ? LINES.estimate : 0,
    card.time ? LINES.time : 0,
    card.sent ? LINES.sent : 0,
    card.banner ? LINES.banner : 0,
    LINES.foot,
  ];
  return { width: CARD_WIDTH, height: parts.reduce((sum, part) => sum + part, 0) };
}
