import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AnalysedTexts } from "../src/analysed";
import { CARD_COMMANDS } from "../src/cardCommands";
import { formatReaction, SaveWindow } from "../src/format";
import { EDITOR_SETTINGS, editorOptions } from "../src/initOptions";

// Runs as out/test/editing.test.mjs.
const extensionDir = fileURLToPath(new URL("../../", import.meta.url));
const repoDir = path.join(extensionDir, "..");
const manifest = JSON.parse(fs.readFileSync(path.join(extensionDir, "package.json"), "utf8"));

/** The fenced blocks of a section of format.md. */
function formatGolden(section: string): string[] {
  const text = fs.readFileSync(path.join(repoDir, "server/fixtures/edit/goldens/format.md"), "utf8");
  return text
    .split(`\n## ${section}\n`)[1]
    .split("\n## ")[0]
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

test("the_line_says_when_the_checks_of_a_file_stopped", () => {
  const texts = new AnalysedTexts();
  const uri = "file:///w/shop/models/orders.sql";
  assert.equal(texts.note({ uri, version: 1, outcome: "failed", scratch: false }), true);
  assert.equal(texts.line(uri), "The checks of this file stopped unexpectedly. dbt S2: Show Log has the reason.");
  assert.equal(texts.note({ uri, version: 2, outcome: "failed", scratch: false }), false);
  // Any outcome that is not `failed` takes it away, waiting for the project too.
  assert.equal(texts.note({ uri, version: 3, outcome: "waitingForProject", scratch: false }), true);
  assert.equal(texts.line(uri), undefined);
  texts.note({ uri, version: 4, outcome: "failed", scratch: false });
  assert.equal(texts.note({ uri, version: 5, outcome: "jinjaIncomplete", scratch: false }), true);
  assert.equal(texts.line(uri), "SQL checks wait until the Jinja of this file is complete.");
});

test("editor_options_come_from_the_settings_with_their_defaults", () => {
  assert.deepEqual(editorOptions({}, "/w", "/home/me"), {
    completion: { modelsAsRef: true },
    format: { sqlfmtPath: "", sqlfmtArgs: [] },
    inlayHints: { starColumns: true },
    style: { enabled: true },
  });
  assert.deepEqual(
    editorOptions({ modelsAsRef: false, sqlfmtPath: " ~/bin/sqlfmt ", sqlfmtArgs: ["--line-length", "100"], starColumns: false }, "/w", "/home/me"),
    {
      completion: { modelsAsRef: false },
      format: { sqlfmtPath: "/home/me/bin/sqlfmt", sqlfmtArgs: ["--line-length", "100"] },
      inlayHints: { starColumns: false },
      style: { enabled: true },
    },
  );
  assert.equal(editorOptions({ sqlfmtPath: "tools/sqlfmt" }, "/w", "/home/me").format.sqlfmtPath, "/w/tools/sqlfmt");
});

test("the_editor_settings_are_contributed_and_none_restarts_the_server", () => {
  const properties = manifest.contributes.configuration.properties;
  for (const key of EDITOR_SETTINGS) assert.ok(properties[`dbtS2.${key}`], key);
  // A cloned repository cannot choose the program that runs on save.
  assert.equal(properties["dbtS2.format.sqlfmtPath"].scope, "machine");
  const projects = fs.readFileSync(path.join(extensionDir, "src/projects.ts"), "utf8");
  const restarting = /const SERVER_SETTINGS = \[([^\]]*)\]/.exec(projects)![1];
  for (const key of EDITOR_SETTINGS) assert.ok(!restarting.includes(`"${key}"`), key);
});

test("jinja_sql_formats_with_dbt_s2_by_default", () => {
  const defaults = manifest.contributes.configurationDefaults["[jinja-sql]"];
  assert.equal(defaults["editor.defaultFormatter"], `${manifest.publisher}.${manifest.name}`);
  assert.equal(defaults["editor.semanticHighlighting.enabled"], true);
  // On also where an inline completion (Copilot) runs; inside ref('…') too.
  assert.deepEqual(defaults["editor.quickSuggestions"], { other: "on", comments: "off", strings: "on" });
  // Expand Selection gives the server's steps only, as reading.md lists them.
  assert.equal(defaults["editor.smartSelect.selectSubwords"], false);
  assert.equal(defaults["editor.smartSelect.selectLeadingAndTrailingWhitespace"], false);
});

test("a_format_request_within_a_save_is_on_save", () => {
  const saves = new SaveWindow(5000);
  const uri = "file:///w/shop/models/orders.sql";
  assert.equal(saves.isSaving(uri, 1000), false);
  saves.willSave(uri, 1000);
  assert.equal(saves.isSaving(uri, 1010), true);
  assert.equal(saves.isSaving("file:///w/shop/models/other.sql", 1010), false);
  saves.didSave(uri);
  assert.equal(saves.isSaving(uri, 1020), false);
  // A save that never ended does not make a later Format Document an on-save one.
  saves.willSave(uri, 2000);
  assert.equal(saves.isSaving(uri, 7001), false);
});

test("formatting_by_hand_says_why_in_a_notification_on_save_in_the_status_bar", () => {
  const message = formatGolden("Refused, with what the user reads")[0];
  assert.match(message, /^Not formatted: /);
  const refused = { outcome: "notFormatted" as const, message };
  assert.deepEqual(formatReaction(refused, false), { apply: false, notify: message });
  assert.deepEqual(formatReaction(refused, true), { apply: false, note: message });
  assert.deepEqual(formatReaction({ outcome: "formatted", edits: [] }, true), { apply: true, note: null });
  assert.deepEqual(formatReaction({ outcome: "unchanged" }, false), { apply: false, note: null });
  // A failed or missing server: no edits, nothing said, the save goes on.
  assert.deepEqual(formatReaction(undefined, true), { apply: false });
});

test("hover_cards_may_run_only_listed_dbt_s2_commands", () => {
  const commands = new Set(manifest.contributes.commands.map((c: { command: string }) => c.command));
  assert.ok(CARD_COMMANDS.includes("dbtS2.showChunkPlan"));
  for (const command of CARD_COMMANDS) {
    assert.ok(command.startsWith("dbtS2."), command);
    assert.ok(commands.has(command), `${command} is not in package.json`);
  }
  // Never every command.
  const projects = fs.readFileSync(path.join(extensionDir, "src/projects.ts"), "utf8");
  assert.match(projects, /markdown: \{ isTrusted: \{ enabledCommands: CARD_COMMANDS \} \}/);
  assert.doesNotMatch(projects, /isTrusted: true/);
});

// ---- docs/moving-from-dbt-power-user.md ----------------------------------------------

/** The rows of the markdown tables under a heading: cells, trimmed. */
function tableRows(page: string, heading: string): string[][] {
  const section = page.split(`\n## ${heading}\n`)[1].split("\n## ")[0];
  return section
    .split("\n")
    .filter((line) => line.startsWith("|") && !/^\|[-| ]+\|$/.test(line))
    .slice(1)
    .map((line) => line.slice(1, -1).split(" | ").map((cell) => cell.trim()));
}

const normaliseKey = (key: string) => key.toLowerCase().split("+").sort().join("+");
/** Keys VS Code binds itself to what the page names. */
const VSCODE_KEYS = new Map([
  ["f12", "Go to Definition"],
  ["f12+shift", "Go to References"],
  ["alt+f+shift", "Format Document"],
]);
/** Names that are no command of ours, and where they are. */
const NOT_COMMANDS = new Map([
  ["Save as CSV…", "src/webview/results/ResultsApp.tsx"],
  ["Open SQL", "src/webview/results/ResultsApp.tsx"],
  ["Declare", "src/sourcesView.ts"],
  ["Show Call Hierarchy", ""],
  ["Describe customer_keys in customer_keys.yml", "../server/fixtures/edit/goldens/changes.md"],
  ["Add 1 column to customers_current.yml", "../server/fixtures/edit/goldens/changes.md"],
]);

test("everything_the_page_promises_before_0_5_0_exists", (t) => {
  const page = fs.readFileSync(path.join(repoDir, "docs/moving-from-dbt-power-user.md"), "utf8");
  const titles = new Set<string>(manifest.contributes.commands.map((c: { title: string }) => c.title));
  const settings = new Set(Object.keys(manifest.contributes.configuration.properties));
  const bound = new Set<string>(manifest.contributes.keybindings.map((k: { key: string }) => normaliseKey(k.key)));
  const missing: string[] = [];
  const notYet: string[] = [];

  const rows = [
    ...tableRows(page, "What you did, and what you do now").map((cells) => ({ text: cells[1], from: cells[2] })),
    ...tableRows(page, "Settings that have a successor").map((cells) => ({ text: cells[1], from: cells[1].includes("(0.5.0)") ? "0.5.0" : "0.4.0" })),
  ];
  for (const { text, from } of rows) {
    const only05 = !from.includes("0.4.");
    const names = [...text.matchAll(/(?<!\*)\*([^*]+)\*(?!\*)/g)].map((m) => m[1]);
    const keys = [...text.matchAll(/\*\*((?:Ctrl|Alt|Shift|F\d)[^*]*)\*\*/g)].map((m) => m[1]);
    const settingNames = [...text.matchAll(/`(dbtS2\.[\w.]+)`/g)].map((m) => m[1]);
    const found = (what: string, ok: boolean) => {
      if (ok) return;
      // A row for 0.5.0, or an earlier one with a part in 0.5.0: listed, not failed.
      if (only05 || from.includes("0.5.0")) notYet.push(what);
      else missing.push(what);
    };
    for (const name of names) {
      const elsewhere = NOT_COMMANDS.get(name);
      if (elsewhere !== undefined) {
        if (elsewhere) assert.ok(fs.readFileSync(path.join(extensionDir, elsewhere), "utf8").includes(name), `${name} in ${elsewhere}`);
        continue;
      }
      found(`command ${name}`, titles.has(name));
    }
    for (const key of keys) found(`key ${key}`, bound.has(normaliseKey(key)) || VSCODE_KEYS.has(normaliseKey(key)));
    for (const setting of settingNames) found(`setting ${setting}`, settings.has(setting));
  }
  // The keys of the first paragraph, and the formatter id of the settings block.
  for (const key of [...page.split("\n## ")[0].matchAll(/\*\*((?:Ctrl|Alt|Shift)[^*]*)\*\*/g)].map((m) => m[1])) {
    if (!bound.has(normaliseKey(key))) missing.push(`key ${key}`);
  }
  assert.ok(page.includes(`"editor.defaultFormatter": "${manifest.publisher}.${manifest.name}"`));
  t.diagnostic(`not yet (0.5.0): ${notYet.join("; ")}`);
  assert.deepEqual(missing, []);
  assert.deepEqual(notYet, []);
});
