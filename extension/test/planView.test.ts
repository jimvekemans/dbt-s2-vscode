import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PlanStep } from "../src/generated/PlanStep";
import { describeCard, gatherSteps, timeShares } from "../src/planCards";
import { CardBody } from "../src/webview/plan/CardBody";
import { Details } from "../src/webview/plan/Details";

// Runs as out/test/planView.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const profiled = JSON.parse(fs.readFileSync(fileURLToPath(new URL("plan_steps_profile.json", GOLDENS)), "utf8")) as PlanStep[];
const shares = timeShares(profiled);

/** The words a card or the details put on screen, one line each. */
const words = (markup: string) => markup.replace(/<[^>]+>/g, "\n").replace(/&quot;/g, '"').replace(/&#x27;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&").split("\n").filter((line) => line.trim() !== "");

const at = (test: (found: PlanStep) => boolean) => {
  const found = gatherSteps(profiled).find((each) => test(each.step));
  assert.ok(found);
  return found;
};

test("a_scan_card_shows_the_table_the_rows_and_the_time_in_words", () => {
  const scan = at((step) => step.table?.table === "orders");
  const shown = words(renderToStaticMarkup(createElement(CardBody, { card: describeCard(scan.step, shares.get(scan.key) ?? null) })));
  assert.deepEqual(shown, ["Read a columnstore table", "ColumnStoreScan", "dbt_s2_fixture.orders AS o", "800,000 rows", "estimated 400,000", "8 ms · 40% of the time"]);
});

test("a_card_that_moves_rows_says_so_and_how_much", () => {
  const broadcast = at((step) => step.operator === "Broadcast");
  const card = describeCard(broadcast.step, shares.get(broadcast.key) ?? null);
  const shown = words(renderToStaticMarkup(createElement(CardBody, { card })));
  assert.deepEqual(shown, ["Copy rows to every leaf", "Broadcast", "AS r1", "50,000 rows", "estimated 50,000", "4 ms · 20% of the time", "999.7 KB sent over the network", "Moves rows between leaves"]);
});

test("the_details_of_a_step_hold_its_sentence_and_every_value_it_has", () => {
  const regroup = at((step) => step.operator === "Repartition");
  const markup = renderToStaticMarkup(createElement(Details, { step: regroup.step, share: shares.get(regroup.key) ?? null, onClose: () => undefined, onOpen: () => undefined }));
  const shown = words(markup);
  assert.ok(shown.includes(regroup.step.finding!), "the sentence of the finding");
  assert.ok(shown.includes("Every value SingleStore gave for this step"));
  for (const field of regroup.step.fields) {
    assert.ok(shown.includes(field.name) && shown.includes(field.value), `${field.name}: ${field.value}`);
  }
  assert.ok(shown.includes("Cost (estimated)") && shown.includes("846,429"));
  assert.ok(!markup.includes("Open "), "a step that reads no model offers no file");
});

test("a_scan_of_a_model_offers_to_open_it", () => {
  const scan = at((step) => step.table?.table === "orders");
  const located = { ...scan.step, location: { uri: "file:///shop/models/orders.sql", range: { start: { line: 0, character: 0 }, end: { line: 0, character: 6 } } } };
  const shown = words(renderToStaticMarkup(createElement(Details, { step: located, share: 0.4, onClose: () => undefined, onOpen: () => undefined })));
  assert.ok(shown.includes("Open orders.sql"), shown.join(" | "));
  assert.ok(shown.includes("40%"));
});
