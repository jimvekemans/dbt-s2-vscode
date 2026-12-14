// Runs as out/test/sourcesManifest.test.mjs, so the extension's folder is two up. Add Missing Sources, Add Source… and Convert to dbt Model in the manifest.
import assert from "node:assert/strict";
import * as fs from "node:fs";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { CONVERT_TO_MODEL_COMMAND } from "../src/convertText";
import { ADD_SOURCE_COMMAND, CONVERT_TO_MODEL, MISSING_SOURCES, PLAN_SOURCES } from "../src/generated/methods";
import { ADD_MISSING_SOURCES_COMMAND } from "../src/sourcesText";

const dir = (file: string) => fileURLToPath(new URL(`../../${file}`, import.meta.url));
const read = (file: string) => fs.readFileSync(dir(file), "utf8");
const manifest = JSON.parse(read("package.json"));

type Entry = { command: string; title?: string; category?: string; when?: string; group?: string };
const commands: Entry[] = manifest.contributes.commands;
const palette: Entry[] = manifest.contributes.menus.commandPalette;
const editorContext: Entry[] = manifest.contributes.menus["editor/context"];
const entry = (list: Entry[], command: string): Entry => {
  const found = list.find((item) => item.command === command);
  assert.ok(found, command);
  return found;
};

/** VS Code's `when` for the few forms the three commands use: `&&` binds tighter than `||`, `!key`, `key == value`, `key`. */
function holds(when: string, context: Record<string, string | boolean>): boolean {
  assert.doesNotMatch(when, /[()]/, "no parentheses: the engine the extension supports may not read them");
  return when.split("||").some((all) =>
    all.split("&&").every((term) => {
      const text = term.trim();
      const equal = /^([\w.]+) == (\S+)$/.exec(text);
      if (equal) return String(context[equal[1]] ?? "") === equal[2];
      const key = /^(!?)([\w.]+)$/.exec(text);
      assert.ok(key, `a term this test reads: ${text}`);
      return key[1] === "!" ? !context[key[2]] : Boolean(context[key[2]]);
    }),
  );
}

const model = { "dbtS2.active": true, "dbtS2.editorInProject": true, "dbtS2.editorScratch": false, resourceExtname: ".sql", resourceScheme: "file" };
const untitled = { "dbtS2.active": true, "dbtS2.editorInProject": false, "dbtS2.editorScratch": true, resourceExtname: "", resourceScheme: "untitled" };
const looseSql = { "dbtS2.active": true, "dbtS2.editorInProject": false, "dbtS2.editorScratch": true, resourceExtname: ".sql", resourceScheme: "file" };
const analysis = { "dbtS2.active": true, "dbtS2.editorInProject": true, "dbtS2.editorScratch": true, resourceExtname: ".sql", resourceScheme: "file" };
const yaml = { "dbtS2.active": true, "dbtS2.editorInProject": true, "dbtS2.editorScratch": false, resourceExtname: ".yml", resourceScheme: "file" };
const outside = { "dbtS2.active": false, "dbtS2.editorInProject": false, "dbtS2.editorScratch": false, resourceExtname: ".sql", resourceScheme: "file" };
const noEditor = { "dbtS2.active": true };

test("the three commands are contributed under dbt S2, with the titles the docs use", () => {
  assert.deepEqual(entry(commands, "dbtS2.addMissingSources"), { command: "dbtS2.addMissingSources", title: "Add Missing Sources", category: "dbt S2" });
  assert.deepEqual(entry(commands, "dbtS2.addSource"), { command: "dbtS2.addSource", title: "Add Source…", category: "dbt S2" });
  assert.deepEqual(entry(commands, "dbtS2.convertToModel"), { command: "dbtS2.convertToModel", title: "Convert to dbt Model", category: "dbt S2" });
  assert.equal(ADD_MISSING_SOURCES_COMMAND, "dbtS2.addMissingSources");
  assert.equal(ADD_SOURCE_COMMAND, "dbtS2.addSource", "the server's light bulb runs the command this manifest contributes");
  assert.equal(CONVERT_TO_MODEL_COMMAND, "dbtS2.convertToModel");
});

test("the commands that ask the server use the methods the protocol names", () => {
  assert.deepEqual([MISSING_SOURCES, PLAN_SOURCES, CONVERT_TO_MODEL], ["dbtS2/missingSources", "dbtS2/planSources", "dbtS2/convertToModel"]);
});

test("the sources commands are in the Command Palette of a window with a project, and in no other menu", () => {
  for (const command of ["dbtS2.addMissingSources", "dbtS2.addSource"]) {
    const when = entry(palette, command).when ?? "";
    assert.equal(when, "dbtS2.active");
    assert.equal(holds(when, model), true);
    assert.equal(holds(when, noEditor), true, "no editor needed: they work on the project");
    assert.equal(holds(when, outside), false, "no project, no sources");
    for (const [name, list] of Object.entries<Entry[]>(manifest.contributes.menus)) {
      if (name !== "commandPalette") assert.equal(list.some((item) => item.command === command), false, `${command} in ${name}`);
    }
  }
});

test("Convert to dbt Model is offered for a SQL file of a project and for scratch SQL, and for no other file", () => {
  const when = entry(palette, "dbtS2.convertToModel").when ?? "";
  assert.equal(holds(when, model), true, "a model");
  assert.equal(holds(when, analysis), true, "SQL of the project that runs statement by statement");
  assert.equal(holds(when, untitled), true, "an untitled editor");
  assert.equal(holds(when, looseSql), true, "a .sql file outside the model folders");
  assert.equal(holds(when, yaml), false, "a properties file");
  assert.equal(holds(when, outside), false, "a file of no project");
  assert.equal(holds(when, noEditor), false, "no editor, nothing to convert");
});

test("Convert to dbt Model is in the editor's menu, after the other dbt S2 entries, for the same files", () => {
  const item = entry(editorContext, "dbtS2.convertToModel");
  assert.match(item.group ?? "", /^dbtS2@\d+$/);
  const others = editorContext.filter((other) => other !== item && /^dbtS2@\d+$/.test(other.group ?? "")).map((other) => Number(other.group?.split("@")[1]));
  assert.ok(others.length > 0);
  assert.ok(Number(item.group?.split("@")[1]) > Math.max(...others), "last of its group");
  assert.equal(editorContext[editorContext.length - 1], item, "after the existing entries in the list too");
  const when = item.when ?? "";
  assert.equal(holds(when, model), true);
  assert.equal(holds(when, untitled), true, "the right-click of an untitled editor");
  assert.equal(holds(when, looseSql), true);
  assert.equal(holds(when, analysis), true);
  assert.equal(holds(when, yaml), false);
  assert.equal(holds(when, outside), false);
});

test("the commands are registered where the Documentation tab and the light bulb expect them", () => {
  const convert = read("src/convert.ts");
  assert.match(convert, /registerCommand\(CONVERT_TO_MODEL_COMMAND,/);
  const sources = read("src/sources.ts");
  assert.match(sources, /registerCommand\(ADD_MISSING_SOURCES_COMMAND,/);
  assert.match(sources, /registerCommand\(ADD_SOURCE_COMMAND,/);
  const extension = read("src/extension.ts");
  assert.match(extension, /new Converts\(/);
  assert.match(extension, /new Sources\(/);
  assert.match(extension, /^\s+converts,$/m, "and disposed with the others");
  assert.match(extension, /^\s+sources,$/m);
  // The tab's button for scratch SQL runs this command by its id.
  assert.match(read("src/docsPanel.ts"), new RegExp(`const CONVERT_COMMAND = "${CONVERT_TO_MODEL_COMMAND}"`));
});

test("these commands call no language model: nothing here generates or suggests SQL", () => {
  for (const file of ["sources.ts", "sourcesText.ts", "convert.ts", "convertText.ts", "readWait.ts"]) {
    assert.doesNotMatch(read(`src/${file}`), /vscode\.(lm|chat)\b|languageModel|\bcopilot\b|openai|anthropic/i, file);
  }
});

test("the Sources tab is a panel container with one webview view, offered by its own key, and the package carries its files", () => {
  const { viewsContainers, views } = manifest.contributes;
  assert.equal(viewsContainers.panel.find((entry: { id: string }) => entry.id === "dbtS2Sources")?.title, "Sources");
  assert.deepEqual(views.dbtS2Sources, [{ type: "webview", id: "dbtS2.sources", name: "Sources", when: "dbtS2.sourcesView" }]);
  const ignore = read(".vscodeignore").split("\n");
  for (const file of ["!out/webview/sources.js", "!out/webview/sources.css"]) assert.ok(ignore.includes(file), file);
});
