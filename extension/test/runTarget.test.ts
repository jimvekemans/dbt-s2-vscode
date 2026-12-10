import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { ConnectionTarget } from "../src/generated/ConnectionTarget";
import { readProfileTargets } from "../src/profiles";
import { notSaidYes, otherRunTarget, readingTarget, runConsentPrompt, runTargetItems, runTargetRefusal, runTargetText, runTargetTooltip } from "../src/runTargetText";

// Runs as out/test/runTarget.test.mjs.
const extensionDir = fileURLToPath(new URL("../../", import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(extensionDir, "package.json"), "utf8"));

test("a_file_runs_on_its_own_target_only_when_it_is_not_the_editors", () => {
  assert.equal(otherRunTarget(undefined, "dev"), undefined);
  assert.equal(otherRunTarget("", "dev"), undefined);
  assert.equal(otherRunTarget("  ", "dev"), undefined);
  assert.equal(otherRunTarget("dev", "dev"), undefined);
  assert.equal(otherRunTarget(" prod ", "dev"), "prod");
  assert.equal(otherRunTarget("prod", undefined), "prod");
});

test("the_status_bar_names_the_target_a_statement_runs_on", () => {
  assert.equal(runTargetText(undefined, "dev"), "$(database) dev");
  assert.equal(runTargetText("prod", "dev"), "$(database) prod");
  assert.equal(runTargetText(undefined, undefined), "$(database) profile default");
  assert.equal(
    runTargetTooltip("prod", "dev"),
    "Statements of this file run on target prod, over a read-only connection of its own. The editor stays on target dev. Click to choose another target for this file.",
  );
  assert.equal(
    runTargetTooltip("dev", "dev"),
    "Statements of this file run on target dev, the editor's target. Click to choose another target for this file.",
  );
});

test("the_picker_offers_the_editors_target_then_the_others_of_the_profile", () => {
  const items = runTargetItems(["dev", "run", "prod"], "dev", "prod");
  assert.deepEqual(
    items.map((item) => [item.label, item.description, item.value]),
    [
      ["Editor's target", "dev", ""],
      ["run", undefined, "run"],
      ["prod", "this file", "prod"],
      ["$(edit) Other target…", undefined, undefined],
    ],
  );
  assert.equal(runTargetItems(["dev", "prod"], "dev", undefined)[0].description, "dev · this file");
  // A target typed by hand stays on offer.
  assert.deepEqual(
    runTargetItems(["dev"], "dev", "acc").map((item) => item.label),
    ["Editor's target", "acc", "$(edit) Other target…"],
  );
});

test("a_target_that_cannot_be_run_on_says_so_by_name", () => {
  const needs: ConnectionTarget = { kind: "needsVariables", variables: ["PROD_PASSWORD"], message: "" };
  assert.equal(
    runTargetRefusal("prod", needs),
    "Cannot run on target prod: the dbt profile needs PROD_PASSWORD, which is not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.",
  );
  const other: ConnectionTarget = { kind: "notSingleStore", message: "Cannot go live: target prod of profile shop is of type postgres. dbt S2 connects to SingleStore only." };
  assert.equal(runTargetRefusal("prod", other), "Cannot run on target prod: target prod of profile shop is of type postgres. dbt S2 connects to SingleStore only.");
  const ready: ConnectionTarget = { kind: "ready", host: "h", port: "3306", user: "u", profile: "shop", target: "prod", database: "analytics" };
  assert.equal(runTargetRefusal("prod", ready), undefined);
});

test("the_consent_prompt_names_where_a_run_on_another_target_connects", () => {
  const prompt = runConsentPrompt({ kind: "ready", host: "s2-prod", port: "3306", user: "jim", profile: "shop", target: "prod", database: "analytics" });
  assert.equal(prompt.message, "Run on s2-prod:3306 as jim?");
  assert.equal(prompt.button, "Run on prod");
  assert.ok(prompt.detail.startsWith("Target prod of profile shop, database analytics."), prompt.detail);
  assert.ok(prompt.detail.includes("read-only"), prompt.detail);
});

test("a_run_that_was_not_said_yes_to_says_so_by_name_and_how_to_be_asked_again", () => {
  assert.equal(notSaidYes("nightly"), "Not run: you did not say yes to target nightly. Run the statement again to be asked.");
});

test("the_wait_before_the_question_names_the_target_that_is_read", () => {
  assert.equal(readingTarget("nightly"), "dbt S2: reading the project under target nightly");
});

test("the_targets_come_from_the_profiles_yml_dbt_reads", () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-targets-"));
  const project = path.join(root, "shop");
  const home = path.join(root, "home");
  fs.mkdirSync(project);
  fs.mkdirSync(path.join(home, ".dbt"), { recursive: true });
  fs.writeFileSync(path.join(project, "dbt_project.yml"), "name: shop\nprofile: shop\n");
  const profiles = "shop:\n  target: dev\n  outputs:\n    dev:\n      type: singlestore\n    prod:\n      type: singlestore\n";
  fs.writeFileSync(path.join(home, ".dbt", "profiles.yml"), profiles);
  assert.deepEqual(readProfileTargets(project, undefined, root, home), { targets: ["dev", "prod"], defaultTarget: "dev" });
  // The setting wins, with ${workspaceFolder} expanded.
  fs.mkdirSync(path.join(root, "conf"));
  fs.writeFileSync(path.join(root, "conf", "profiles.yml"), "shop:\n  target: run\n  outputs:\n    run:\n      type: singlestore\n");
  assert.deepEqual(readProfileTargets(project, "${workspaceFolder}/conf", root, home), { targets: ["run"], defaultTarget: "run" });
  assert.deepEqual(readProfileTargets(path.join(root, "nowhere"), undefined, root, home), { targets: [] });
  fs.rmSync(root, { recursive: true, force: true });
});

test("a_scratch_file_runs_from_the_run_menu_and_never_builds", () => {
  const commands = new Map<string, { title: string }>(manifest.contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry]));
  assert.equal(commands.get("dbtS2.runScratchOnTarget")?.title, "Run Statement on Target…");
  assert.equal(commands.get("dbtS2.chooseRunTarget")?.title, "Choose Target for This SQL File");
  for (const entry of manifest.contributes.menus["editor/title/run"] as { command: string; when: string }[]) {
    const scratch = ["dbtS2.runScratch", "dbtS2.runScratchFile", "dbtS2.runScratchOnTarget"].includes(entry.command);
    if (scratch) assert.equal(entry.when, "dbtS2.editorScratch", entry.command);
    else assert.ok(entry.when.endsWith("&& !dbtS2.editorScratch"), entry.command);
  }
  const palette = new Map<string, string>(manifest.contributes.menus.commandPalette.map((entry: { command: string; when: string }) => [entry.command, entry.when]));
  assert.equal(palette.get("dbtS2.runScratchOnTarget"), "dbtS2.editorScratch");
  assert.equal(palette.get("dbtS2.chooseRunTarget"), "dbtS2.editorScratch");
});
