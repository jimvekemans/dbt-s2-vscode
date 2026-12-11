import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { editorOptions } from "../src/initOptions";
import { NOT_A_MODEL, reportName, reportToOffer, SHOW_REPORT } from "../src/refactorFileText";

const read = (relative: string) => fs.readFileSync(new URL(relative, import.meta.url), "utf8");
const manifest = () => JSON.parse(read("../../package.json"));

/** The fenced blocks of a section of the style goldens. */
function goldenBlocks(name: string): string[] {
  const text = read("../../../server/fixtures/edit/goldens/style.md");
  const section = text.split(`\n## ${name}\n`)[1].split("\n## ")[0];
  return section
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

test("the report is named by its model", () => {
  const report = goldenBlocks("report")[0];
  assert.equal(report.split("\n")[0], "Refactor File · models/marts/customer_orders.sql");
  assert.equal(reportName(report), "dbt S2: Refactor File · customer_orders.sql");
  assert.equal(reportName("Refactor File"), "dbt S2: Refactor File");
  assert.equal(SHOW_REPORT, "Show Report");
});

test("a file that is no model of a project is told in the golden words", () => {
  assert.equal(NOT_A_MODEL, goldenBlocks("messages")[5]);
});

test("the style setting reaches the server as an editor option, on by default", () => {
  assert.deepEqual(editorOptions({}, "/w", "/home/me").style, { enabled: true });
  assert.deepEqual(editorOptions({ styleEnabled: false }, "/w", "/home/me").style, { enabled: false });
});

test("Refactor File is a command of the palette and of the editor's menu for a model, and the setting is on by default", () => {
  const contributes = manifest().contributes;
  const command = contributes.commands.find((c: { command: string }) => c.command === "dbtS2.refactorFile");
  assert.deepEqual(command, { command: "dbtS2.refactorFile", title: "Refactor File", category: "dbt S2" });
  const palette = contributes.menus.commandPalette.find((m: { command: string }) => m.command === "dbtS2.refactorFile");
  assert.equal(palette.when, "dbtS2.editorInProject && resourceExtname == .sql && !dbtS2.editorScratch");
  const context = contributes.menus["editor/context"].find((m: { command: string }) => m.command === "dbtS2.refactorFile");
  assert.match(context.when, /resourceExtname == \.sql/);
  const setting = contributes.configuration.properties["dbtS2.style.enabled"];
  assert.equal(setting.type, "boolean");
  assert.equal(setting.default, true);
  assert.equal(setting.scope, contributes.configuration.properties["dbtS2.vars"].scope);
});

test("the lens and the light bulb title the style rules by the golden's words", () => {
  const rules = goldenBlocks("rules")[0].split("\n").map((line) => line.split(/\s{2,}/)[0]);
  assert.equal(rules.length, 21);
  assert.deepEqual(goldenBlocks("lens"), ["House style · 18 changes", "House style · 1 change"]);
});

test("the command that explains a rule is titled for lint and style rules alike, under the same id", () => {
  const command = manifest().contributes.commands.find((c: { command: string }) => c.command === "dbtS2.explainRule");
  assert.deepEqual(command, { command: "dbtS2.explainRule", title: "Explain Rule", category: "dbt S2" });
});

test("Show Report is offered with any answer that brings a report, a model with nothing changed included", () => {
  const report = "Refactor File · models/marts/m.sql\n\nFor you to decide (1, also in Problems)";
  assert.equal(reportToOffer({ outcome: "nothingToDo", report }), report);
  assert.equal(reportToOffer({ outcome: "nothingProven", report }), report);
  assert.equal(reportToOffer({ outcome: "nothingToDo", report: "" }), "");
  assert.equal(reportToOffer({ outcome: "notCompiling", report: "" }), "");
});

