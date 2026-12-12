import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";
import {
  createProjectFile,
  describeTurnOffBlock,
  readTurnOffPlace,
  rulesOptions,
  RULE_SETTINGS,
  sayThatNothingChanges,
  withRuleOff,
  writeNewFile,
  type ScopedValues,
} from "../src/rulesText";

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
  assert.ok(rules.length > 0, "the server lists its rules");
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
  assert.deepEqual(Object.keys(properties["dbtS2.style.imports"].properties), ["style", "macro", "call", "entries", "order", "cte_names", "materialize_off"]);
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
  // Only the settings that name rules and values are asked for.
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

test("turning_a_rule_off_in_the_workspace_keeps_the_other_rules", () => {
  assert.deepEqual(withRuleOff({ "alias-as": "on", "join-type": "on" }, "join-type"), { "alias-as": "on", "join-type": "off" });
  assert.deepEqual(withRuleOff(undefined, "select-star"), { "select-star": "off" });
  // What is no object of states is no setting to keep.
  assert.deepEqual(withRuleOff(["join-type"], "select-star"), { "select-star": "off" });
  assert.deepEqual(withRuleOff("off", "select-star"), { "select-star": "off" });
  const kept = { coalesce: "fix" };
  withRuleOff(kept, "join-type");
  assert.deepEqual(kept, { coalesce: "fix" }, "the setting that was read is not changed");
  assert.equal(readTurnOffPlace("projectFile"), "projectFile");
  assert.equal(readTurnOffPlace("workspace"), "workspace");
  assert.equal(readTurnOffPlace("user"), undefined);
  assert.equal(readTurnOffPlace(undefined), undefined);
});

test("a_turn_off_is_not_made_on_a_project_file_whose_text_on_screen_is_not_the_saved_one", () => {
  const saved = { isDirty: false, version: 3 };
  const said = "dbt_s2.yml has changes that are not saved. Save it, then turn the rule off.";
  // Not open, or open as it was saved and not changed since: the edit fits.
  assert.equal(describeTurnOffBlock("dbt_s2.yml", undefined, undefined), undefined);
  assert.equal(describeTurnOffBlock("dbt_s2.yml", saved, saved), undefined);
  assert.equal(describeTurnOffBlock("dbt_s2.yml", undefined, saved), undefined, "opened while the server worked, and saved");
  // Typed into and not saved.
  assert.equal(describeTurnOffBlock("dbt_s2.yml", saved, { isDirty: true, version: 4 }), said);
  assert.equal(describeTurnOffBlock("dbt_s2.yml", undefined, { isDirty: true, version: 1 }), said);
  // Typed into and saved while the server worked: the edit was measured on the text before.
  assert.equal(describeTurnOffBlock("dbt_s2.yml", saved, { isDirty: false, version: 5 }), said);
});

test("a_setting_that_changes_nothing_is_said_once", async () => {
  const sentence = "`select-star` stays on in shop: dbt_s2.yml names it, and the project file wins over your user settings.";
  const shown: { message: string; buttons: string[] }[] = [];
  let opened = 0;
  const answering = (answer: string | undefined) => async (message: string, ...buttons: string[]) => {
    shown.push({ message, buttons });
    return answer;
  };
  await sayThatNothingChanges(sentence, answering("Show Rules"), () => void opened++);
  assert.deepEqual(shown, [{ message: sentence, buttons: ["Show Rules"] }], "one message, with Show Rules");
  assert.equal(opened, 1, "Show Rules was asked for");
  await sayThatNothingChanges(sentence, answering(undefined), () => void opened++);
  assert.equal(shown.length, 2, "one message for each notice");
  assert.equal(opened, 1, "a dismissed message opens nothing");
});

test("the_project_file_schema_names_every_rule_and_every_file_name", () => {
  const loaded = manifest();
  const validation = loaded.contributes.yamlValidation;
  assert.deepEqual(validation, [
    { fileMatch: ["dbt_s2.yml", "dbt_s2.yaml", "dbt-s2.yml", "dbt-s2.yaml"], url: "./schemas/dbt_s2.schema.json" },
  ]);
  const schema = JSON.parse(read("../../schemas/dbt_s2.schema.json"));
  const setting = loaded.contributes.configuration.properties["dbtS2.rules"].properties;
  assert.deepEqual(Object.keys(schema.properties.rules.properties), Object.keys(setting), "every rule, in the registry's order");
  for (const [id, property] of Object.entries<{ enum: string[]; markdownDescription: string }>(setting)) {
    const named = schema.properties.rules.properties[id];
    assert.deepEqual(named.oneOf[0].enum, property.enum, `${id}: fix only where the setting has it`);
    assert.equal(named.description, property.markdownDescription, id);
  }
  // Every `style:` key has its setting, `dbtS2.style.<camelCase>`, and `extends` has its own.
  const styleKeys = Object.keys(schema.properties.style.properties);
  const camel = (key: string) => key.replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase());
  const properties = loaded.contributes.configuration.properties;
  const settingsOfKeys = Object.keys(properties).filter((name) => name.startsWith("dbtS2.style.") && !["dbtS2.style.enabled", "dbtS2.style.extends"].includes(name));
  assert.deepEqual(settingsOfKeys.sort(), styleKeys.map((key) => `dbtS2.style.${camel(key)}`).sort(), "the keys and the settings are the same list");
  for (const key of styleKeys) assert.ok(properties[`dbtS2.style.${camel(key)}`], `${key} has a setting`);
  assert.ok(properties["dbtS2.style.extends"] && schema.properties.extends, "extends is a key and a setting");
  // A rule that the project defines is named like any other, by an id of the same shape.
  assert.ok(Object.keys(schema.properties.rules.patternProperties).length === 1);
  assert.ok(Object.keys(properties["dbtS2.rules"].patternProperties).length === 1);
  assert.equal(schema.additionalProperties, false);
  // The package carries it.
  assert.match(read("../../.vscodeignore"), /^!schemas\/\*\*$/m);
});
