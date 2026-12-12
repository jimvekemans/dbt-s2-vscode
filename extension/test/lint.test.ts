import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import type { ChunkPlanView } from "../src/generated/ChunkPlanView";
import { chooseRule, chunkPlanPick, ruleItems, type RuleItem } from "../src/lintText";

const read = (relative: string) => fs.readFileSync(new URL(relative, import.meta.url), "utf8");
const manifest = () => JSON.parse(read("../../package.json"));

/** The fenced blocks of a section of the lint goldens. */
function goldenBlocks(name: string): string[] {
  const text = read("../../../server/fixtures/lint/goldens/messages.md");
  const section = text.split(`\n## ${name}\n`)[1].split("\n## ")[0];
  return section
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

/** `name  severity  text` lines, split where two or more spaces are. */
const columns = (line: string) => line.split(/\s{2,}/);

/** The rules of the house style: `id  kind  summary`. */
function styleRules(): { label: string; description: string }[] {
  const text = read("../../../server/fixtures/edit/goldens/style.md");
  const block = text.split("\n## rules\n")[1].split("```\n")[1];
  return block
    .trimEnd()
    .split("\n")
    .map(columns)
    .map(([label, , description]) => ({ label, description }));
}

test("disabled rules setting lists every lint rule and every style rule", () => {
  const lint = goldenBlocks("rules")[0]
    .split("\n")
    .map(columns)
    .map(([label, , description]) => ({ label, description }));
  assert.ok(lint.length > 0);
  assert.ok(styleRules().length > 0);
  assert.deepEqual(ruleItems(manifest()), [...lint, ...styleRules()]);
  const setting = manifest().contributes.configuration.properties["dbtS2.lint.disabledRules"];
  assert.deepEqual(setting.default, []);
  assert.equal(setting.scope, manifest().contributes.configuration.properties["dbtS2.vars"].scope);
});

test("chunk plan pick shows every input with its detail", () => {
  const [title, ...lines] = goldenBlocks("chunk-lens-pick")[0].split("\n");
  const inputs = lines.map(columns).map(([name, detail], line) => ({
    name,
    detail,
    uri: "file:///w/models/marts/customer_orders.sql",
    range: { start: { line, character: 26 }, end: { line, character: 26 + name.length } },
  }));
  const view: ChunkPlanView = {
    model: "customer_orders",
    notChunked: null,
    summary: goldenBlocks("chunk-plan")[0].split("\n")[0],
    lens: goldenBlocks("chunk-lens")[0],
    pickTitle: title,
    checked: goldenBlocks("chunk-lens-pick-checked")[0],
    inputs,
  };
  const pick = chunkPlanPick(view);
  assert.equal(pick.title, "customer_orders: what each of the 4 chunks reads");
  assert.equal(pick.placeholder, "Checked: 4 joins, 1 GROUP BY, 1 window. No findings.");
  assert.deepEqual(
    pick.items.map((item) => [item.label, item.description]),
    lines.map((line) => columns(line)),
  );
  assert.deepEqual(
    pick.items.map((item) => item.input),
    [0, 1, 2, 3, 4],
  );
});

test("explain without a rule asks which one", async () => {
  const rules = ruleItems(manifest());
  let offered: RuleItem[] | undefined;
  const pickSecond = async (items: RuleItem[]) => {
    offered = items;
    return items[1];
  };
  assert.equal(await chooseRule(undefined, rules, pickSecond), "chunk-repeat");
  assert.equal(offered?.length, rules.length, "every rule is offered");
  assert.deepEqual(offered?.[0], {
    label: "chunk-join",
    description: "a join between two chunk-filtered inputs that does not match their filter columns",
  });
  offered = undefined;
  assert.equal(await chooseRule("chunk-join", rules, pickSecond), "chunk-join");
  assert.equal(offered, undefined, "a given rule is not asked for");
  assert.equal(await chooseRule(undefined, rules, async () => undefined), undefined);
});
