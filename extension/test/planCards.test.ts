import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { PlanStep } from "../src/generated/PlanStep";
import {
  categoryOf,
  describeCard,
  describeDetails,
  formatBytes,
  gatherSteps,
  OPERATOR_WORDS,
  operatorWords,
  PLAN_TEXT,
  rowWeights,
  timeShares,
} from "../src/planCards";

// Runs as out/test/planCards.test.mjs.
const GOLDENS = new URL("../../../server/fixtures/live/goldens/", import.meta.url);
const read = (name: string) => fs.readFileSync(fileURLToPath(new URL(name, GOLDENS)), "utf8");
const explained = JSON.parse(read("plan_steps_explain.json")) as PlanStep[];
const profiled = JSON.parse(read("plan_steps_profile.json")) as PlanStep[];

/** The fenced blocks of the `plan-diagram` section of the goldens. */
function diagramBlocks(): string[][] {
  const section = read("messages.md")
    .split(/^## /m)
    .find((s) => s.startsWith("plan-diagram\n"));
  assert.ok(section, "no golden plan-diagram");
  return [...section.matchAll(/```\n([\s\S]*?)\n```/g)].map((match) => match[1].split("\n"));
}

const find = (steps: PlanStep[], operator: string): PlanStep => {
  const found = gatherSteps(steps).find((at) => at.step.operator === operator);
  assert.ok(found, `no ${operator} in the plan`);
  return found.step;
};
const scanOf = (steps: PlanStep[], table: string): PlanStep => {
  const found = gatherSteps(steps).find((at) => at.step.table?.table === table);
  assert.ok(found, `no scan of ${table} in the plan`);
  return found.step;
};
const share = (steps: PlanStep[], step: PlanStep) => timeShares(steps).get(gatherSteps(steps).find((at) => at.step === step)!.key) ?? null;

test("the_operator_words_are_those_of_the_goldens", () => {
  const [words] = diagramBlocks();
  assert.deepEqual(
    Object.entries(OPERATOR_WORDS).map(([engine, plain]) => `${engine}: ${plain}`),
    words,
  );
  assert.equal(operatorWords("HashJoin"), "Join rows with a hash table");
});

test("an_operator_the_goldens_do_not_list_reads_as_its_words", () => {
  assert.equal(operatorWords("QuantumFold"), "Quantum fold");
  assert.equal(operatorWords("ColumnStoreFilter"), "Column store filter");
  assert.equal(operatorWords("(unnamed step)"), "(unnamed step)");
});

test("the_other_sentences_of_the_diagram_are_those_of_the_goldens", () => {
  const [, , texts] = diagramBlocks();
  assert.deepEqual(
    Object.entries(PLAN_TEXT).map(([key, text]) => `${key}: ${text}`),
    texts,
  );
});

test("rows_move_between_leaves_only_in_a_gather_a_regroup_and_a_copy", () => {
  const moving = ["Gather", "GatherMerge", "Repartition", "Broadcast"];
  for (const operator of moving) assert.equal(categoryOf(operator), "move", operator);
  assert.equal(categoryOf("ColumnStoreScan"), "read");
  assert.equal(categoryOf("HashTableProbe"), "join");
  assert.equal(categoryOf("ShuffleGroupBy"), "group");
  assert.equal(categoryOf("Project"), "shape");
  assert.equal(categoryOf("QuantumFold"), "other");
});

test("a_scan_card_names_its_table_and_the_rows_it_expects", () => {
  const card = describeCard(scanOf(explained, "orders"), null);
  assert.equal(card.title, "Read a columnstore table");
  assert.equal(card.engine, "ColumnStoreScan");
  assert.equal(card.category, "read");
  assert.equal(card.table, "dbt_s2_fixture.orders");
  assert.equal(card.alias, "o");
  assert.equal(card.rows, null, "the scan carries the table's rows, not its own estimate");
  assert.equal(card.estimate, "400,000 rows (estimated)");
  assert.equal(card.time, null);
  assert.equal(card.banner, null);
});

test("a_step_without_a_table_shows_what_the_engine_said_it_works_on", () => {
  const join = describeCard(find(explained, "HashTableProbe"), null);
  assert.equal(join.table, null);
  assert.equal(join.detail, "r1.customer_id = o.customer_id");
  assert.equal(describeCard(find(explained, "HashJoin"), null).join, "inner join");
  const result = describeCard(find(explained, "TableScan"), null);
  assert.equal(result.title, "Read an intermediate result");
  assert.equal(result.table, null);
});

test("a_profile_card_shows_the_rows_counted_and_the_time_with_its_share", () => {
  const orders = scanOf(profiled, "orders");
  const card = describeCard(orders, share(profiled, orders));
  assert.equal(card.rows, "800,000 rows");
  assert.equal(card.estimate, "estimated 400,000");
  assert.deepEqual(card.time, { text: "8 ms · 40% of the time", share: 0.4 });
  const idle = describeCard(find(profiled, "Gather"), share(profiled, find(profiled, "Gather")));
  assert.deepEqual(idle.time, { text: "0 ms", share: 0 });
  assert.equal(idle.rows, "7 rows");
});

test("the_shares_of_the_time_add_up_to_the_whole", () => {
  const shares = timeShares(profiled);
  assert.equal([...shares.values()].reduce((sum, each) => sum + each, 0), 1);
  assert.equal(timeShares(explained).size, 0, "an explain has no time");
  const nothing = { ...find(profiled, "Gather"), children: [] };
  assert.equal(timeShares([nothing]).size, 0, "no time at all has no shares");
});

test("a_tiny_share_reads_as_less_than_a_percent", () => {
  const step = (millis: number): PlanStep => ({ ...find(profiled, "Project"), actualMillis: millis, children: [] });
  const tree = { ...step(1000), children: [step(1)] };
  assert.equal(describeCard(tree.children[0], timeShares([tree]).get("0.0") ?? null).time?.text, "1 ms · less than 1% of the time");
});

test("data_movement_stands_out_and_a_flagged_step_says_why", () => {
  const broadcast = describeCard(find(profiled, "Broadcast"), null);
  assert.equal(broadcast.moves, true);
  assert.equal(broadcast.title, "Copy rows to every leaf");
  assert.equal(broadcast.banner, "Moves rows between leaves");
  assert.equal(broadcast.sent, "999.7 KB sent over the network");
  const gather = describeCard(find(explained, "Gather"), null);
  assert.equal(gather.moves, true);
  assert.equal(gather.banner, null, "a gather is no finding");
  assert.equal(describeCard(find(explained, "Project"), null).moves, false);
  assert.equal(describeCard(find(profiled, "Project"), null).sent, null, "only a step that moves rows reports traffic");
});

test("sizes_read_in_bytes_then_thousands", () => {
  assert.equal(formatBytes(189), "189 bytes");
  assert.equal(formatBytes(1), "1 byte");
  assert.equal(formatBytes(999_745), "999.7 KB");
  assert.equal(formatBytes(2_752_512), "2.8 MB");
  assert.equal(formatBytes(3_400_000_000), "3.4 GB");
});

test("the_lines_the_goldens_show_are_the_lines_of_the_recorded_cards", () => {
  const [, lines] = diagramBlocks();
  const shown = new Set<string>();
  for (const steps of [explained, profiled]) {
    const shares = timeShares(steps);
    for (const at of gatherSteps(steps)) {
      const card = describeCard(at.step, shares.get(at.key) ?? null);
      for (const line of [card.rows, card.estimate, card.time?.text, card.sent, card.banner, card.join]) if (line) shown.add(line);
      for (const line of [card.rows, card.estimate]) if (line) shown.add(line);
    }
  }
  // `189 bytes sent over the network` is the gather of the profile.
  for (const line of lines) assert.ok(shown.has(line), `no card shows "${line}"; shown: ${[...shown].join(" | ")}`);
});

test("the_details_hold_every_value_the_engine_gave_and_the_sentence_of_a_finding", () => {
  const broadcast = find(profiled, "Broadcast");
  const details = describeDetails(broadcast, share(profiled, broadcast));
  assert.equal(details.title, "Copy rows to every leaf");
  assert.equal(details.finding, broadcast.finding);
  assert.deepEqual(details.facts.slice(0, 4), [
    { label: "Rows (estimated)", value: "50,000" },
    { label: "Rows", value: "50,000" },
    { label: "Time", value: "4 ms" },
    { label: "Share of the time", value: "20%" },
  ]);
  assert.ok(details.facts.some((fact) => fact.label === "Sent over the network" && fact.value === "999.7 KB"));
  assert.deepEqual(details.fields, broadcast.fields, "every value, as the engine named it");
  assert.ok(details.fields.length > 10);
  const orders = describeDetails(scanOf(profiled, "orders"), 0.4);
  assert.deepEqual(orders.facts[0], { label: "Table", value: "dbt_s2_fixture.orders AS o" });
  assert.deepEqual(orders.facts[1], { label: "Rows in the table (estimated)", value: "400,000" });
  assert.equal(orders.finding, null);
  const cost = describeDetails(find(explained, "Repartition"), null);
  assert.ok(cost.facts.some((fact) => fact.label === "Cost (estimated)" && fact.value === "846,429"));
});

test("the_link_of_a_step_is_as_heavy_as_the_rows_it_carries", () => {
  const keyOf = (steps: PlanStep[], step: PlanStep) => gatherSteps(steps).find((at) => at.step === step)!.key;
  const counted = rowWeights(profiled);
  assert.equal(counted.get(keyOf(profiled, scanOf(profiled, "orders"))), 1, "800,000 rows are the most");
  const few = counted.get(keyOf(profiled, find(profiled, "Gather")))!;
  assert.ok(few > 0 && few < 0.3, `7 rows weigh ${few}`);
  assert.equal(counted.get(keyOf(profiled, find(profiled, "HashJoin"))) ?? 0, 0, "no rows weigh nothing");
  const guessed = rowWeights(explained);
  assert.equal(guessed.get(keyOf(explained, scanOf(explained, "orders"))), 1, "the estimate stands in without a profile");
  assert.equal(rowWeights([{ ...find(explained, "HashTableProbe"), children: [] }]).size, 0, "a plan of unknown rows has no weights");
});
