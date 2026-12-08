import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PlanStep } from "../src/generated/PlanStep";
import { describeMoves } from "../src/planCards";
import { buildModel, stepNextTo } from "../src/planModel";

// Runs as out/test/planModel.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const recorded = (name: string) => JSON.parse(fs.readFileSync(fileURLToPath(new URL(name, GOLDENS)), "utf8")) as PlanStep[];
const explained = recorded("plan_steps_explain.json");
const profiled = recorded("plan_steps_profile.json");

test("every_step_has_a_card_a_box_and_a_label_a_screen_reader_can_read", () => {
  for (const plan of [explained, profiled]) {
    const model = buildModel(plan);
    assert.equal(model.cards.size, model.layout.boxes.length);
    assert.equal(model.layout.boxes.length, 12);
    for (const [key, card] of model.cards) assert.ok(model.labels.get(key)!.startsWith(card.title), key);
  }
  const root = buildModel(profiled).labels.get("0")!;
  assert.equal(root, "Gather rows from the leaves. Gather. AS remote_0. 7 rows. estimated 7. 0 ms. 189 bytes sent over the network.");
});

test("the_steps_that_move_rows_between_leaves_are_counted_by_their_flags", () => {
  assert.equal(buildModel(explained).moves, 2);
  assert.equal(describeMoves(buildModel(explained).moves), "2 steps move rows between leaves");
  assert.equal(describeMoves(1), "1 step moves rows between leaves");
  assert.equal(buildModel([{ ...explained[0], children: [], flag: null }]).moves, 0);
});

test("the_arrows_walk_the_diagram_up_down_and_along_a_row", () => {
  const model = buildModel(explained);
  assert.equal(stepNextTo(model, "0", "up"), null, "nothing above the answer");
  assert.equal(stepNextTo(model, "0", "down"), "0.0");
  assert.equal(stepNextTo(model, "0.0", "up"), "0");
  const side = model.layout.boxes.filter((box) => box.depth === 7).sort((a, b) => a.x - b.x);
  assert.equal(side.length, 2, "the join is fed by two steps");
  assert.equal(stepNextTo(model, side[0].key, "right"), side[1].key);
  assert.equal(stepNextTo(model, side[1].key, "left"), side[0].key);
  assert.equal(stepNextTo(model, side[0].key, "left"), null);
  assert.equal(stepNextTo(model, side[1].key, "right"), null);
  const leaf = model.layout.boxes.find((box) => !model.layout.boxes.some((other) => other.parent === box.key))!;
  assert.equal(stepNextTo(model, leaf.key, "down"), null, "nothing under a table");
  assert.equal(stepNextTo(model, "9.9", "up"), null, "an unknown step has no neighbour");
});
