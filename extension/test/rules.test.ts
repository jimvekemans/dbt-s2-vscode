import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";
import { createProjectFile, rulesOptions, RULE_SETTINGS, writeNewFile, type ScopedValues } from "../src/rulesText";

const read = (relative: string) => fs.readFileSync(new URL(relative, import.meta.url), "utf8");
const manifest = () => JSON.parse(read("../../package.json"));

/** `name  kind-or-severity  summary` lines, split where two or more spaces are. */
const columns = (line: string) => line.split(/\s{2,}/);

/** The fenced block of a section of a golden file, as lines of columns. */
function goldenRows(file: string, section: string): string[][] {
  const text = read(file);
  const block = text.split(`\n## ${section}\n`)[1].split("```\n")[1];
  return block.trimEnd().split("\n").map(columns);
}

/** The server's rules, in its registry's order: the style rules, then the checks. */
function serverRules(): { id: string; summary: string; kind: string }[] {
  const style = goldenRows("../../../server/fixtures/edit/goldens/style.md", "rules").map(([id, kind, summary]) => ({ id, summary, kind }));
  const checks = goldenRows("../../../server/fixtures/lint/goldens/messages.md", "rules").map(([id, , summary]) => ({ id, summary, kind: "check" }));
  return [...style, ...checks];
}

test("every_rule_is_a_property_of_the_rules_setting", () => {
  const properties = manifest().contributes.configuration.properties;
  const setting = properties["dbtS2.rules"];
  const rules = serverRules();
  assert.equal(rules.length, 34);
  assert.deepEqual(Object.keys(setting.properties), rules.map((rule) => rule.id));
  for (const rule of rules) {
    const property = setting.properties[rule.id];
    assert.equal(property.type, "string", rule.id);
    assert.equal(property.markdownDescription, rule.summary, `${rule.id} has the server's summary as its description`);
    assert.equal("default" in property, false, `${rule.id}: no default names a state`);
    const states: string[] = property.enum;
    // `fix` is for a rule to decide only; which of them have one fix is the server's test to say.
    assert.deepEqual(states.slice(0, 2), ["on", "off"], rule.id);
    if (states.length === 3) {
      assert.equal(states[2], "fix", rule.id);
      assert.equal(rule.kind, "decide", `${rule.id} may be fix`);
    } else assert.equal(states.length, 2, rule.id);
  }
  assert.deepEqual(setting.default, {});
  assert.equal(setting.additionalProperties, false);
  assert.equal(setting.scope, properties["dbtS2.vars"].scope);
  // The deprecated list names the same rules, so that a setting of an existing user is still checked.
  const deprecated = properties["dbtS2.lint.disabledRules"];
  assert.deepEqual([...deprecated.items.enum].sort(), rules.map((rule) => rule.id).sort());
  assert.match(deprecated.markdownDeprecationMessage, /dbtS2\.rules/);
  for (const name of RULE_SETTINGS) {
    assert.ok(properties[name], `${name} is a setting of the extension`);
    assert.equal(properties[name].scope, setting.scope, name);
  }
});

test("the_four_style_settings_are_the_values_of_the_project_file", () => {
  const properties = manifest().contributes.configuration.properties;
  assert.equal(properties["dbtS2.style.finalCte"].type, "string");
  assert.deepEqual(Object.keys(properties["dbtS2.style.imports"].properties), ["style", "macro", "call", "entries"]);
  assert.equal(properties["dbtS2.style.removeCommentsStartingWith"].items.type, "string");
  assert.deepEqual(Object.keys(properties["dbtS2.style.avoidFunctions"].items.properties), ["name", "use", "because"]);
  for (const name of ["finalCte", "imports", "removeCommentsStartingWith", "avoidFunctions"]) {
    assert.equal("default" in properties[`dbtS2.style.${name}`], false, `dbtS2.style.${name} names nothing unless a person wrote it`);
  }
});

test("the_settings_of_each_scope_are_sent_apart", () => {
  const scopes: Record<string, ScopedValues> = {
    "dbtS2.rules": { globalValue: { "select-star": "off" }, workspaceValue: { "join-type": "off" }, workspaceFolderValue: { "alias-as": "on" } },
    "dbtS2.style.finalCte": { globalValue: "last" },
    "dbtS2.lint.disabledRules": { workspaceValue: ["chunk-join"] },
    "dbtS2.style.imports": {},
  };
  const inspect = (setting: string) => scopes[setting];
  assert.deepEqual(rulesOptions(inspect, true), {
    user: { "dbtS2.rules": { "select-star": "off" }, "dbtS2.style.finalCte": "last" },
    workspace: { "dbtS2.rules": { "join-type": "off" }, "dbtS2.lint.disabledRules": ["chunk-join"] },
    folder: { "dbtS2.rules": { "alias-as": "on" } },
  });
  // A folder opened on its own: its settings are the workspace's, and no folder scope exists.
  const alone = rulesOptions(inspect, false);
  assert.equal("folder" in alone, false);
  assert.deepEqual(alone.workspace, { "dbtS2.rules": { "join-type": "off" }, "dbtS2.lint.disabledRules": ["chunk-join"] });
  // Nothing set anywhere: three empty scopes, not defaults.
  assert.deepEqual(rulesOptions(() => undefined, true), { user: {}, workspace: {}, folder: {} });
  // Only the six settings are asked for.
  const asked: string[] = [];
  rulesOptions((setting) => (asked.push(setting), undefined), false);
  assert.deepEqual(asked, [...RULE_SETTINGS]);
});

function scratch(): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-rules-"));
}

test("create_never_overwrites_a_project_file", async () => {
  const folder = scratch();
  const target = path.join(folder, "dbt_s2.yml");
  const starter = { path: target, existing: null, text: "rules:\n  join-type: off\n" };

  // Nothing there: written, and said.
  const created = await createProjectFile(starter, writeNewFile);
  assert.deepEqual(created, { open: target, message: "Created dbt_s2.yml: every rule and value as it is in force now." });
  assert.equal(fs.readFileSync(target, "utf8"), starter.text);

  // The file appeared since the server looked: opened, not written over.
  fs.writeFileSync(target, "# mine\n");
  const raced = await createProjectFile(starter, writeNewFile);
  assert.deepEqual(raced, { open: target, message: "dbt_s2.yml is already there." });
  assert.equal(fs.readFileSync(target, "utf8"), "# mine\n");

  // Another of the four names is there: that one is opened, and no second file is made.
  const other = scratch();
  const dashed = path.join(other, "dbt-s2.yaml");
  fs.writeFileSync(dashed, "# theirs\n");
  const second = await createProjectFile({ path: path.join(other, "dbt_s2.yml"), existing: dashed, text: "x" }, writeNewFile);
  assert.deepEqual(second, { open: dashed, message: "dbt-s2.yaml is already there." });
  assert.deepEqual(fs.readdirSync(other), ["dbt-s2.yaml"]);
  assert.equal(fs.readFileSync(dashed, "utf8"), "# theirs\n");
});
