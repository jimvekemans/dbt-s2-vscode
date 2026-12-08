import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PlanStep } from "../src/generated/PlanStep";
import { describeCard, gatherSteps, timeShares } from "../src/planCards";
import { CARD_WIDTH, layoutPlan, sizeCard, SPACING, type PlacedBox, type PlanLayout, type Size } from "../src/planLayout";

// Runs as out/test/planLayout.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const recorded = (name: string) => JSON.parse(fs.readFileSync(fileURLToPath(new URL(name, GOLDENS)), "utf8")) as PlanStep[];
const explained = recorded("plan_steps_explain.json");
const profiled = recorded("plan_steps_profile.json");

const step = (operator: string, children: PlanStep[] = []): PlanStep => ({
  operator,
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
  children,
});

/** A plan of steps with random children, the same every run. */
function randomPlan(seed: number, depth: number): PlanStep {
  let state = seed;
  const next = () => (state = (state * 1103515245 + 12345) % 2147483648) / 2147483648;
  let count = 0;
  const grow = (level: number): PlanStep => {
    const fan = level >= depth ? 0 : Math.floor(next() * 4);
    return step(`Step${count++}`, Array.from({ length: fan }, () => grow(level + 1)));
  };
  return grow(0);
}

/** Cards of all widths and heights, by the step's name. */
const oddSize = (found: PlanStep): Size => {
  const n = Number(found.operator.replace(/\D/g, ""));
  return { width: 120 + ((n * 37) % 160), height: 40 + ((n * 53) % 90) };
};

const apart = (a: PlacedBox, b: PlacedBox) => a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;

function assertSound(steps: PlanStep[], layout: PlanLayout) {
  const placed = gatherSteps(steps);
  assert.deepEqual(layout.boxes.map((box) => box.key).sort(), placed.map((at) => at.key).sort(), "every step is placed once");
  for (const [i, a] of layout.boxes.entries())
    for (const b of layout.boxes.slice(i + 1)) assert.ok(apart(a, b), `${a.key} and ${b.key} overlap`);
  const byKey = new Map(layout.boxes.map((box) => [box.key, box]));
  const parented = placed.filter((at) => at.path.length > 1);
  assert.deepEqual(
    layout.links.map((link) => `${link.from}>${link.to}`).sort(),
    parented.map((at) => `${at.key}>${at.path.slice(0, -1).join(".")}`).sort(),
    "one link from each step to the step it feeds",
  );
  for (const link of layout.links) {
    const child = byKey.get(link.from)!;
    const parent = byKey.get(link.to)!;
    assert.equal(child.parent, link.to);
    assert.deepEqual(link.points[0], { x: child.x + child.width / 2, y: child.y }, `${link.from} leaves by its top`);
    assert.deepEqual(link.points.at(-1), { x: parent.x + parent.width / 2, y: parent.y + parent.height }, `${link.to} is entered by its bottom`);
    link.points.slice(1).forEach((point, i) => assert.ok(point.x === link.points[i].x || point.y === link.points[i].y, `${link.from} has a slanted link`));
    assert.ok(child.y >= parent.y + parent.height + SPACING.above, `${link.from} is not below ${link.to}`);
    assert.ok(link.points.every((point) => point.y <= child.y && point.y >= parent.y + parent.height), "a link stays between its cards");
  }
  for (const box of layout.boxes) {
    assert.ok(box.x >= SPACING.margin && box.y >= SPACING.margin, `${box.key} is outside the margin`);
    assert.ok(box.x + box.width + SPACING.margin <= layout.width && box.y + box.height + SPACING.margin <= layout.height, `${box.key} is outside the diagram`);
  }
  const level = new Map<number, PlacedBox[]>();
  for (const box of layout.boxes) level.set(box.depth, [...(level.get(box.depth) ?? []), box]);
  for (const boxes of level.values()) {
    const ordered = [...boxes].sort((a, b) => a.x - b.x);
    ordered.slice(1).forEach((box, i) => assert.ok(box.x - (ordered[i].x + ordered[i].width) >= SPACING.between, `${ordered[i].key} and ${box.key} are too close`));
  }
}

test("every_step_is_placed_and_no_two_cards_overlap", () => {
  for (let seed = 1; seed <= 40; seed++) {
    const plan = [randomPlan(seed, 1 + (seed % 6))];
    assertSound(plan, layoutPlan(plan, oddSize));
  }
});

test("the_recorded_plans_are_laid_out_with_their_real_cards", () => {
  for (const plan of [explained, profiled]) {
    const shares = timeShares(plan);
    const sizeOf = (found: PlanStep) => sizeCard(describeCard(found, shares.get(gatherSteps(plan).find((at) => at.step === found)!.key) ?? null));
    assertSound(plan, layoutPlan(plan, sizeOf));
  }
});

test("the_answer_is_at_the_top_and_a_parent_is_centred_over_the_steps_that_feed_it", () => {
  const layout = layoutPlan(explained, () => ({ width: CARD_WIDTH, height: 100 }));
  const byKey = new Map(layout.boxes.map((box) => [box.key, box]));
  assert.equal(byKey.get("0")!.y, SPACING.margin);
  assert.equal(byKey.get("0")!.parent, null);
  const centre = (box: PlacedBox) => box.x + box.width / 2;
  for (const box of layout.boxes) {
    const fed = layout.boxes.filter((other) => other.parent === box.key);
    if (fed.length === 0) continue;
    assert.ok(Math.abs(centre(box) - (centre(fed[0]) + centre(fed.at(-1)!)) / 2) < 0.5, `${box.key} is off centre`);
  }
});

test("a_step_fed_by_one_step_has_a_straight_link", () => {
  const layout = layoutPlan([step("Gather", [step("Project")])], () => ({ width: CARD_WIDTH, height: 100 }));
  assert.equal(layout.links[0].points.length, 2);
});

test("a_join_has_a_bus_link_for_each_side", () => {
  const layout = layoutPlan([step("HashJoin", [step("Left"), step("Right")])], () => ({ width: CARD_WIDTH, height: 100 }));
  assert.deepEqual(layout.links.map((link) => link.points.length), [4, 4]);
  assert.equal(layout.links[0].points[1].y, layout.links[1].points[1].y, "both sides meet on one line");
});

test("several_answers_stand_side_by_side", () => {
  const plan = [randomPlan(3, 3), randomPlan(4, 3)].map((root, i) => ({ ...root, operator: `Root${i}` }));
  assertSound(plan, layoutPlan(plan, oddSize));
});

test("an_empty_plan_has_an_empty_diagram", () => {
  assert.deepEqual(layoutPlan([], oddSize), { boxes: [], links: [], width: 2 * SPACING.margin, height: 2 * SPACING.margin });
});

test("a_card_is_as_tall_as_what_it_shows", () => {
  const plain = sizeCard(describeCard(step("Project"), null));
  assert.equal(plain.width, CARD_WIDTH);
  const scan = sizeCard(describeCard(profiled[0].children[0], null));
  assert.ok(scan.height >= plain.height);
  const flagged = recorded("plan_steps_profile.json");
  const moving = gatherSteps(flagged).find((at) => at.step.operator === "Broadcast")!.step;
  const shown = describeCard(moving, 0.2);
  assert.ok(sizeCard(shown).height > sizeCard(describeCard({ ...moving, flag: null, networkBytes: null, actualRows: null, actualMillis: null }, null)).height);
});
