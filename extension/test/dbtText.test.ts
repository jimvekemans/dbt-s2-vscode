import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import {
  DBT_COMMANDS,
  RunLock,
  alreadyRunning,
  chooseDbtProgram,
  exitCodeOf,
  readBuildArgs,
  runPickItems,
  timeOfDay,
} from "../src/dbtText";

const read = (relative: string) => fs.readFileSync(new URL(relative, import.meta.url), "utf8");
const manifest = () => JSON.parse(read("../../package.json"));

/** The fenced blocks of a section of the running golden. */
function goldenBlocks(name: string): string[] {
  const text = read("../../../server/fixtures/edit/goldens/running.md");
  const section = text.split(`\n## ${name}\n`)[1].split("\n## ")[0];
  return section
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

test("the seven commands are the golden's, in its order, and each is contributed", () => {
  const titles = goldenBlocks("commands")[0]
    .split("\n")
    .map((line) => line.split(/\s{2,}/)[0]);
  assert.deepEqual(
    DBT_COMMANDS.map((entry) => entry.title),
    titles,
  );
  const contributed = new Map<string, string>(
    manifest().contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry.title]),
  );
  for (const entry of DBT_COMMANDS) assert.equal(contributed.get(entry.id), entry.title);
  assert.equal(contributed.get("dbtS2.showRuns"), "Show Runs");
  const runMenu = manifest().contributes.menus["editor/title/run"].map((entry: { command: string }) => entry.command);
  for (const entry of DBT_COMMANDS.filter((entry) => entry.kind !== "buildProject")) assert.ok(runMenu.includes(entry.id), entry.id);
});

test("the dbt settings: a path only the user sets, and a list of arguments", () => {
  const properties = manifest().contributes.configuration.properties;
  assert.equal(properties["dbtS2.dbt.path"].scope, "machine");
  assert.equal(properties["dbtS2.dbt.buildArgs"].type, "array");
  assert.equal(properties["dbtS2.dbt.buildArgs"].items.type, "string");
  assert.equal(manifest().contributes.taskDefinitions[0].type, "dbtS2");
});

test("dbt comes from the setting, expanded, else from the PATH", () => {
  assert.equal(chooseDbtProgram(undefined, "/w", "/home/me"), "dbt");
  assert.equal(chooseDbtProgram("  ", "/w", "/home/me"), "dbt");
  assert.equal(chooseDbtProgram("~/bin/dbt", "/w", "/home/me"), "/home/me/bin/dbt");
  assert.equal(chooseDbtProgram("tools/dbt", "/w", "/home/me"), "/w/tools/dbt");
  assert.equal(chooseDbtProgram("/opt/dbt/target/release/dbt", "/w", "/home/me"), "/opt/dbt/target/release/dbt");
});

test("a setting without a slash is a program name for the PATH, not a file of the workspace", () => {
  assert.equal(chooseDbtProgram("dbtf", "/w", "/home/me"), "dbtf");
  assert.equal(chooseDbtProgram(" dbt-fusion ", "/w", "/home/me"), "dbt-fusion");
  assert.equal(chooseDbtProgram("./dbtf", "/w", "/home/me"), "/w/./dbtf");
  assert.equal(chooseDbtProgram("${workspaceFolder}/bin/dbt", "/w", "/home/me"), "/w/bin/dbt");
  assert.equal(chooseDbtProgram("~", "/w", "/home/me"), "/home/me");
  assert.match(manifest().contributes.configuration.properties["dbtS2.dbt.path"].markdownDescription, /without a `\/`/);
});

test("build arguments keep only strings", () => {
  assert.deepEqual(readBuildArgs(["--defer", 3, "--state", null, "prod"]), ["--defer", "--state", "prod"]);
  assert.deepEqual(readBuildArgs("--defer"), []);
  assert.deepEqual(readBuildArgs(undefined), []);
});

test("a second run of a project is refused with the golden's sentence", () => {
  const lock = new RunLock();
  const since = new Date(2026, 11, 6, 14, 2, 30);
  assert.equal(lock.claim("live_shop", "/p/shop", { title: "Build Model stg_orders", since }), undefined);
  const refusal = lock.claim("live_shop", "/p/shop", { title: "Test Model stg_orders", since: new Date() });
  assert.equal(refusal, goldenBlocks("when a run ends")[4]);
  assert.equal(lock.claim("other", "/p/other", { title: "Build Project", since }), undefined);
  lock.release("/p/shop");
  assert.equal(lock.isRunning("/p/shop"), false);
  assert.equal(lock.claim("live_shop", "/p/shop", { title: "Run Model stg_orders", since }), undefined);
  assert.equal(
    alreadyRunning("live_shop", { title: "Build Project", since: new Date(2026, 0, 1, 9, 5) }),
    "dbt is already running for live_shop (Build Project, since 09:05). Wait for it, or stop it in its terminal.",
  );
});

test("times of day are local HH:MM, and a task without an exit code was stopped", () => {
  assert.equal(timeOfDay(new Date(2026, 11, 6, 7, 4, 59)), "07:04");
  assert.equal(exitCodeOf(undefined), 130);
  assert.equal(exitCodeOf(127), 127);
  assert.equal(exitCodeOf(0), 0);
});

test("a row of Show Runs is its label, description and command line", () => {
  const row = {
    command: "runModel" as const,
    model: "stg_orders",
    label: "Run Model stg_orders",
    description: "built · 14:02",
    detail: "dbt run --select stg_orders",
  };
  assert.deepEqual(runPickItems([row]), [{ label: row.label, description: row.description, detail: row.detail, row }]);
});
