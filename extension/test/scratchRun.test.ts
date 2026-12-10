import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

// Runs as out/test/scratchRun.test.mjs.
const extensionDir = fileURLToPath(new URL("../../", import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(extensionDir, "package.json"), "utf8"));

interface Binding {
  command: string;
  key: string;
  when: string;
}

test("shift_enter_runs_the_selection_or_the_file_in_scratch_sql_only", () => {
  const bindings: Binding[] = manifest.contributes.keybindings;
  const shiftEnter = bindings.filter((b) => b.key === "shift+enter");
  assert.deepEqual(
    shiftEnter.map((b) => b.command),
    ["dbtS2.runScratchFile"],
  );
  assert.equal(shiftEnter[0].when, "editorTextFocus && dbtS2.editorScratch && !findWidgetVisible");
  // The keys of one statement stay as they were, with the same condition.
  const sameWhen = bindings.filter((b) => b.command === "dbtS2.runScratch").map((b) => b.when);
  assert.deepEqual(sameWhen, [shiftEnter[0].when, shiftEnter[0].when]);
});

test("run_selection_or_file_is_a_command_of_the_run_menu_and_the_palette", () => {
  const command = manifest.contributes.commands.find((c: { command: string }) => c.command === "dbtS2.runScratchFile");
  assert.equal(command?.title, "Run Selection or File");
  assert.equal(command?.category, "dbt S2");
  const menu = manifest.contributes.menus["editor/title/run"].find((m: { command: string }) => m.command === "dbtS2.runScratchFile");
  assert.equal(menu?.when, "dbtS2.editorScratch");
  const palette = manifest.contributes.menus.commandPalette.find((m: { command: string }) => m.command === "dbtS2.runScratchFile");
  assert.equal(palette?.when, "dbtS2.editorScratch");
});
