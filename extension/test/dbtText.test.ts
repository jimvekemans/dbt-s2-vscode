import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import {
  CLEAN_PROJECT_BUTTON,
  CLEAN_UP_WAREHOUSE_BUTTON,
  DEFAULT_GRACE_DAYS,
  MOST_GRACE_DAYS,
  BUILD_OPTION_ROWS,
  BUILD_WITH_OPTIONS_COMMAND,
  DBT_COMMANDS,
  DEFAULT_DOCS_PORT,
  DocsServers,
  PROJECT_TASKS,
  RunLock,
  alreadyRunning,
  buildKindOf,
  isModifiedKind,
  optionsOf,
  readBuildOptions,
  refreshOf,
  runActions,
  runSteps,
  chooseDbtProgram,
  exitCodeOf,
  readBuildArgs,
  readCleanupMacro,
  readDocsPort,
  readGraceDays,
  readTargetFlag,
  runPickItems,
  targetQuestion,
  targetToConfirm,
  taskButton,
  taskFailed,
  timeOfDay,
  waitUntil,
  withTargetAnswer,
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

test("the four project commands are the golden's, in its order, each contributed for an open project", () => {
  const titles = goldenBlocks("project commands")[0]
    .split("\n")
    .map((line) => line.split(/\s{2,}/)[0]);
  assert.deepEqual(
    PROJECT_TASKS.map((entry) => entry.title),
    titles,
  );
  const contributed = new Map<string, string>(
    manifest().contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry.title]),
  );
  const palette = new Map<string, string>(
    manifest().contributes.menus.commandPalette.map((entry: { command: string; when: string }) => [entry.command, entry.when]),
  );
  for (const entry of PROJECT_TASKS) {
    assert.equal(contributed.get(entry.id), entry.title);
    assert.equal(palette.get(entry.id), "dbtS2.active", entry.id);
  }
});

test("a project command that failed says so in the golden's words", () => {
  assert.equal(taskFailed("Clean Project", 1), goldenBlocks("project commands")[5]);
});

test("the docs port is a whole number a program may listen on, else the default", () => {
  const setting = manifest().contributes.configuration.properties["dbtS2.docs.port"];
  assert.equal(setting.default, DEFAULT_DOCS_PORT);
  assert.equal(readDocsPort(9001), 9001);
  for (const unusable of [undefined, "9001", 80, 70000, 9001.5, Number.NaN]) assert.equal(readDocsPort(unusable), DEFAULT_DOCS_PORT);
  assert.equal(readDocsPort(setting.minimum), setting.minimum);
  assert.equal(readDocsPort(setting.maximum), setting.maximum);
});

test("the cleanup's settings: whole days up to ten years, a macro name or the server's default", () => {
  const properties = manifest().contributes.configuration.properties;
  const days = properties["dbtS2.cleanup.graceDays"];
  assert.equal(days.default, DEFAULT_GRACE_DAYS);
  assert.equal(days.minimum, 0);
  assert.equal(days.maximum, MOST_GRACE_DAYS);
  assert.equal(readGraceDays(0), 0);
  assert.equal(readGraceDays(30), 30);
  assert.equal(readGraceDays(99999), MOST_GRACE_DAYS);
  for (const unusable of [undefined, "7", -1, 1.5, Number.NaN]) assert.equal(readGraceDays(unusable), DEFAULT_GRACE_DAYS);
  const macro = properties["dbtS2.cleanup.macro"];
  assert.equal(macro.default, "cleanup_user_models", "the same default as the server's");
  assert.ok(new RegExp(macro.pattern).test("drop_my_tables") && !new RegExp(macro.pattern).test("--help"));
  assert.equal(readCleanupMacro(" drop_my_tables "), "drop_my_tables");
  for (const none of [undefined, "", "  ", 3]) assert.equal(readCleanupMacro(none), undefined);
  assert.equal(taskButton("cleanUpWarehouse"), CLEAN_UP_WAREHOUSE_BUTTON);
  assert.equal(taskButton("cleanProject"), CLEAN_PROJECT_BUTTON);
  const cleanup = read("../../../server/fixtures/edit/goldens/running.md").split("\n## warehouse cleanup\n")[1];
  assert.ok(cleanup.includes(`the buttons \`${CLEAN_UP_WAREHOUSE_BUTTON}\` and \`Cancel\``), "the golden names the button");
});

test("waiting for the docs server ends with its first answer, when it stopped, or when the tries are used up", async () => {
  const asked: number[] = [];
  const wait = (stopAt: number) => ({ tries: 5, pause: async () => undefined, stopped: () => asked.length >= stopAt });
  const answersAt = (turn: number) => async () => asked.push(asked.length) > turn;
  assert.equal(await waitUntil(answersAt(2), wait(99)), true);
  assert.equal(asked.length, 3);
  asked.length = 0;
  assert.equal(await waitUntil(answersAt(99), wait(99)), false);
  assert.equal(asked.length, 5);
  asked.length = 0;
  assert.equal(await waitUntil(answersAt(99), wait(2)), false);
  assert.equal(asked.length, 2);
});

test("a docs server that runs keeps the address it was started on, whatever the port setting says later", () => {
  const first = { name: "first server" };
  const other = { name: "another project's server" };
  const servers = new DocsServers<{ name: string }>();
  assert.equal(servers.urlOf("shop"), undefined);
  assert.equal(servers.has("shop"), false);
  servers.add("shop", first, "http://127.0.0.1:8580/");
  servers.add("elsewhere", other, "http://127.0.0.1:8581/");
  assert.equal(servers.has("shop"), true);
  assert.equal(servers.urlOf("shop"), "http://127.0.0.1:8580/");
  assert.deepEqual(servers.handles(), [first, other]);
  // The end of one server leaves the other's address; the project is then free to start another.
  servers.end(first);
  assert.equal(servers.has("shop"), false);
  assert.equal(servers.urlOf("shop"), undefined);
  assert.equal(servers.urlOf("elsewhere"), "http://127.0.0.1:8581/");
  servers.end(first);
  assert.deepEqual(servers.handles(), [other]);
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
    refresh: "normal" as const,
    label: "Run Model stg_orders",
    description: "built · 14:02",
    detail: "dbt run --select stg_orders",
  };
  assert.deepEqual(runPickItems([row]), [{ label: row.label, description: row.description, detail: row.detail, row }]);
});

// The shapes of the Rust test `a_flag_value_is_found_apart_attached_and_after_a_short_flag` (s2-lsp, dbt_runs.rs).
test("a target is found apart, attached and after a short flag, the last one winning", () => {
  assert.equal(readTargetFlag(["-t", "a"]), "a");
  assert.equal(readTargetFlag(["--target=b"]), "b");
  assert.equal(readTargetFlag(["-tc"]), "c");
  assert.equal(readTargetFlag(["-t", "a", "-td"]), "d");
  assert.equal(readTargetFlag(["--target-path", "x", "--threads", "4"]), undefined);
  assert.equal(readTargetFlag(["--target", "a", "--defer", "--target=b"]), "b");
  assert.equal(readTargetFlag(["--target=b", "-t", "a"]), "a");
  assert.equal(readTargetFlag(["-t=e"]), "e");
  assert.equal(readTargetFlag(["--target"]), undefined);
  assert.equal(readTargetFlag(["-t", "a", "--target"]), undefined);
  assert.equal(readTargetFlag([]), undefined);
});

test("a target is asked about only when the workspace's value names it, once per folder and target", () => {
  const folder = "file:///w/shop";
  const none: string[] = [];
  assert.equal(targetToConfirm({ workspaceValue: ["--target", "prod"] }, none, folder), "prod");
  assert.equal(targetToConfirm({ workspaceFolderValue: ["--defer", "-tprod"] }, none, folder), "prod");
  assert.equal(targetToConfirm({ workspaceFolderValue: ["--target", "dev"], workspaceValue: ["--target", "prod"] }, none, folder), "dev");
  assert.equal(targetToConfirm({ workspaceValue: ["-t", "a", "--target=b"] }, none, folder), "b");
  // The value that applies is the folder's: it names no target, so there is nothing to ask.
  assert.equal(targetToConfirm({ workspaceFolderValue: ["--defer"], workspaceValue: ["--target", "prod"] }, none, folder), undefined);
  assert.equal(targetToConfirm({ workspaceFolderValue: [], workspaceValue: ["--target", "prod"] }, none, folder), undefined);
  // The user's own settings never ask, and do not hide the workspace's.
  assert.equal(targetToConfirm({ globalValue: ["--target", "prod"] }, none, folder), undefined);
  assert.equal(targetToConfirm({ globalValue: ["--target", "dev"], workspaceValue: ["--target", "prod"] }, none, folder), "prod");
  for (const inspected of [undefined, {}, { workspaceValue: [] }, { workspaceValue: ["--target="] }, { workspaceValue: ["--target", 3] }]) {
    assert.equal(targetToConfirm(inspected, none, folder), undefined, JSON.stringify(inspected));
  }
});

test("a yes is remembered for the folder and the target, and another target or folder asks again", () => {
  const inspected = { workspaceValue: ["--target", "prod"] };
  const accepted = withTargetAnswer([], "file:///w/shop", "prod");
  assert.equal(targetToConfirm(inspected, accepted, "file:///w/shop"), undefined);
  assert.equal(targetToConfirm(inspected, accepted, "file:///w/other"), "prod");
  assert.equal(targetToConfirm({ workspaceValue: ["--target", "dev"] }, accepted, "file:///w/shop"), "dev");
  assert.deepEqual(withTargetAnswer(accepted, "file:///w/shop", "prod"), accepted, "a second yes adds nothing");
  assert.equal(withTargetAnswer(accepted, "file:///w/shop", "dev").length, 2);
  assert.notDeepEqual(withTargetAnswer([], "a", "b c"), withTargetAnswer([], "a b", "c"));
});

test("the question and its button are the golden's, for any target", () => {
  const [message, button] = goldenBlocks("the command line")[3].split("\nbutton: ");
  assert.deepEqual(targetQuestion("prod"), { message, button });
  assert.deepEqual(targetQuestion("qa-2"), { message: message.replaceAll("prod", "qa-2"), button: button.replaceAll("prod", "qa-2") });
});

test("dbtS2.dbt.buildArgs says that a target of the workspace asks first", () => {
  assert.match(manifest().contributes.configuration.properties["dbtS2.dbt.buildArgs"].markdownDescription, /`--target` .* asks before the first dbt command/);
});

test("the steps of the modified nodes run in order, and the build is skipped when the clone fails", async () => {
  const ran: string[] = [];
  const runner = (codes: Record<string, number>) => async (step: string) => {
    ran.push(step);
    return codes[step];
  };
  assert.deepEqual(await runSteps(["clone", "build"], runner({ clone: 0, build: 0 })), [0, 0]);
  assert.deepEqual(ran, ["clone", "build"]);
  ran.length = 0;
  assert.deepEqual(await runSteps(["clone", "build"], runner({ clone: 1, build: 0 })), [1]);
  assert.deepEqual(ran, ["clone"], "no build after a clone that failed");
  ran.length = 0;
  assert.deepEqual(await runSteps(["clone", "build"], runner({ clone: 130, build: 0 })), [130]);
  ran.length = 0;
  assert.deepEqual(await runSteps(["build"], runner({ build: 1 })), [1]);
  assert.deepEqual(await runSteps([], runner({})), []);
});

test("a run of the modified nodes offers Show Problems only", () => {
  assert.equal(isModifiedKind("modifiedClone"), true);
  assert.equal(isModifiedKind("buildModel"), false);
  assert.deepEqual(runActions("modifiedBuild"), ["Show Problems"]);
  assert.deepEqual(runActions("runModel"), ["Run Again", "Show Problems"]);
});

type MenuEntry = { command: string; when?: string; group?: string };
const MODEL_FILE = "dbtS2.active && resourceExtname == .sql && resourceScheme == file && !dbtS2.editorScratch";

test("the editor title of a model has Preview Model, Run Model, Test Model and Open Compiled SQL, in that order, each with an icon", () => {
  const { commands, menus } = manifest().contributes;
  const icons = new Map<string, string | undefined>(commands.map((entry: { command: string; icon?: string }) => [entry.command, entry.icon]));
  const title = (menus["editor/title"] as MenuEntry[]).filter((entry) => entry.group?.startsWith("navigation"));
  const order = (entry: MenuEntry) => Number(entry.group?.split("@")[1]);
  const shown = title.filter((entry) => entry.when?.includes("resourceExtname == .sql") && entry.when.includes("resourceScheme == file"));
  const sorted = [...shown].sort((a, b) => order(a) - order(b)).map((entry) => entry.command);
  assert.deepEqual(sorted, ["dbtS2.previewModel", "dbtS2.runModel", "dbtS2.testModel", "dbtS2.openCompiledSql"]);
  for (const command of sorted) assert.match(icons.get(command) ?? "", /^\$\([a-z-]+\)$/, command);
  for (const entry of shown.filter((entry) => entry.command !== "dbtS2.openCompiledSql")) assert.equal(entry.when, MODEL_FILE, entry.command);
  // The run menu of the editor title keeps the play icon; the buttons beside it are not drawn alike.
  assert.equal(new Set(sorted.map((command) => icons.get(command))).size, sorted.length);
  assert.ok(!sorted.some((command) => icons.get(command) === icons.get("dbtS2.buildModel")), "no button looks like Build Model");
});

test("every command of a model's run menu has an icon, so the button shows the one last chosen as an icon", () => {
  const { commands, menus } = manifest().contributes;
  const icons = new Map<string, string | undefined>(commands.map((entry: { command: string; icon?: string }) => [entry.command, entry.icon]));
  const run = (menus["editor/title/run"] as MenuEntry[]).filter((entry) => entry.when === MODEL_FILE);
  const order = (entry: MenuEntry) => Number(entry.group?.split("@")[1]);
  assert.deepEqual(
    [...run].sort((a, b) => order(a) - order(b)).map((entry) => entry.command),
    [
      "dbtS2.buildModel",
      "dbtS2.buildWithUpstream",
      "dbtS2.buildWithDownstream",
      "dbtS2.buildWithBoth",
      BUILD_WITH_OPTIONS_COMMAND,
      "dbtS2.runModel",
      "dbtS2.testModel",
      "dbtS2.showRuns",
    ],
  );
  for (const entry of run) assert.ok(icons.get(entry.command), entry.command);
  const palette = new Map<string, string>(menus.commandPalette.map((entry: MenuEntry) => [entry.command, entry.when]));
  assert.equal(palette.get(BUILD_WITH_OPTIONS_COMMAND), palette.get("dbtS2.buildModel"));
  const command = commands.find((entry: { command: string }) => entry.command === BUILD_WITH_OPTIONS_COMMAND);
  assert.deepEqual([command?.category, command?.title], ["dbt S2", "Build with Options…"]);
});

test("Build with Options picks the build of its neighbours and the refresh, and keeps only what was ticked", () => {
  assert.deepEqual(BUILD_OPTION_ROWS.map((row) => row.option), ["upstream", "downstream", "fullRefresh"]);
  assert.deepEqual(BUILD_OPTION_ROWS.map((row) => row.description), ["+model", "model+", "--full-refresh"]);
  const kinds = [[], ["upstream"], ["downstream"], ["upstream", "downstream"]] as const;
  assert.deepEqual(
    kinds.map((picked) => buildKindOf(optionsOf(picked))),
    ["buildModel", "buildWithUpstream", "buildWithDownstream", "buildWithBoth"],
  );
  assert.equal(refreshOf(optionsOf(["fullRefresh"])), "full");
  assert.equal(refreshOf(optionsOf(["upstream"])), "normal");
  assert.equal(buildKindOf(optionsOf(["fullRefresh"])), "buildModel");
  assert.deepEqual(readBuildOptions({ upstream: true, downstream: "yes", fullRefresh: true, extra: 1 }), {
    upstream: true,
    downstream: false,
    fullRefresh: true,
  });
  for (const nothing of [undefined, null, "upstream", 7, []]) {
    assert.deepEqual(readBuildOptions(nothing), { upstream: false, downstream: false, fullRefresh: false });
  }
});
