import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import {
  DEFAULT_STATE_PATH,
  GIT_FAILED,
  GIT_MISSING,
  chainMembers,
  chainMembersOfView,
  checkpointLabel,
  describeManifest,
  emptyView,
  failureBody,
  fileParts,
  isListedFile,
  isUnder,
  stateText,
  compactSince,
  scopeLabel,
  manifestOlderThanSince,
  parseModifiedMessage,
  readOutcome,
  reasonParts,
  reasonTone,
  rowViews,
  relativeTime,
  runChoice,
  runLabel,
  selectionOf,
  selectionOfView,
  summaryText,
  tokenizeCommand,
  verbLabel,
  type ModifiedView,
} from "../src/modifiedText";
import { manifestPathOf, writeStatePath } from "../src/statePath";

const manifest = () => JSON.parse(fs.readFileSync(new URL("../../package.json", import.meta.url), "utf8"));

test("the webview's messages are checked, and anything else is dropped", () => {
  assert.deepEqual(parseModifiedMessage({ type: "runAll" }), { type: "runAll" });
  assert.deepEqual(parseModifiedMessage({ type: "mode", mode: "clone" }), { type: "mode", mode: "clone" });
  assert.deepEqual(parseModifiedMessage({ type: "runOne", name: "stg_orders" }), { type: "runOne", name: "stg_orders" });
  assert.equal(parseModifiedMessage({ type: "mode", mode: "rm -rf" }), undefined);
  assert.equal(parseModifiedMessage({ type: "verb", verb: "docs" }), undefined);
  assert.equal(parseModifiedMessage({ type: "runOne", name: "" }), undefined);
  assert.equal(parseModifiedMessage({ type: "nothing" }), undefined);
  assert.equal(parseModifiedMessage("runAll"), undefined);
});

test("a run of all selects the nodes that can be built, in the order of the rows", () => {
  const row = (name: string, buildable: boolean) => ({ kind: "model" as const, name, reasons: [], file: `${name}.sql`, buildable });
  assert.deepEqual(selectionOf([row("a", true), row("src", false), row("b", true)]), ["a", "b"]);
});

test("the state folder is saved relative to the project when it is inside it", () => {
  assert.equal(writeStatePath("/p/shop", "/p/shop/artifacts"), "artifacts");
  assert.equal(writeStatePath("/p/shop", "/p/shop/target/prod"), "target/prod");
  assert.equal(writeStatePath("/p/shop", "/elsewhere/state"), "/elsewhere/state");
  assert.equal(writeStatePath("/p/shop", "/p/shop"), ".");
  assert.equal(manifestPathOf("/p/shop", "artifacts"), "/p/shop/artifacts/manifest.json");
  assert.equal(manifestPathOf("/p/shop", "/elsewhere/state"), "/elsewhere/state/manifest.json");
});

test("files under the state folder are told apart, and the manifest is described", () => {
  assert.equal(isUnder("artifacts/manifest.json", "artifacts"), true);
  assert.equal(isUnder("artifacts/manifest.json", "./artifacts/"), true);
  assert.equal(isUnder("artifacts2/x", "artifacts"), false);
  assert.equal(isUnder("models/a.sql", "/elsewhere/state"), false);
  assert.equal(isUnder("models/a.sql", "."), false);
  assert.equal(describeManifest(undefined), "no manifest.json");
  assert.equal(describeManifest(new Date(2026, 11, 11, 9, 14)), "manifest.json of 2026-12-11 09:14");
});

test("the tab's commands, view and settings are contributed", () => {
  const contributes = manifest().contributes;
  const commands = new Map<string, string>(contributes.commands.map((entry: { command: string; title: string }) => [entry.command, entry.title]));
  for (const id of ["createCheckpoint", "deleteCheckpoint", "refreshModified", "changeStateFolder", "runAllModified"]) assert.ok(commands.has(`dbtS2.${id}`), id);
  assert.equal(contributes.views.dbtS2Modified[0].id, "dbtS2.modified");
  assert.ok(contributes.viewsContainers.panel.some((container: { id: string }) => container.id === "dbtS2Modified"));
  assert.equal(contributes.configuration.properties["dbtS2.state.path"].default, DEFAULT_STATE_PATH);
  assert.equal(contributes.configuration.properties["dbtS2.modified.baseRef"].default, "");
});

const resultView = (more: Partial<ModifiedView> = {}): ModifiedView => ({
  ...emptyView(
    { mode: "defer", verb: "test", scope: "modified", drawer: false },
    {
      kind: "result",
      rows: [
        { kind: "model", name: "a", reasons: [], file: "models/a.sql", buildable: true, outcome: null, command: null },
        { kind: "source", name: "src", reasons: [], file: "models/src.yml", buildable: false, outcome: null, command: null },
      ],
      inChain: [{ kind: "model", name: "c", reasons: [], file: "models/c.sql", buildable: true, outcome: null, command: null }],
      notes: [{ file: "macros/m.sql", text: "a macro changed" }],
      otherFiles: ["docs/readme.md"],
    },
  ),
  ...more,
});

test("a run uses the mode and verb of the view on screen, not a choice the tab has not caught up with", () => {
  const onScreen = resultView({ mode: "defer", verb: "test", scope: "modified", drawer: false });
  assert.deepEqual(runChoice(onScreen, { mode: "clone", verb: "build" }), { mode: "defer", verb: "test" });
  assert.deepEqual(runChoice(undefined, { mode: "clone", verb: "build" }), { mode: "clone", verb: "build" });
});

test("a git failure ends as a notice that says what git said, and never as a tab that loads", () => {
  const shown = failureBody(new Error("git add failed: fatal: adding files failed"));
  assert.deepEqual(shown, { kind: "notice", text: `${GIT_FAILED} git add failed: fatal: adding files failed`, why: "failed" });
  assert.deepEqual(failureBody(new Error(GIT_MISSING)), { kind: "notice", text: GIT_MISSING, why: "failed" });
  assert.deepEqual(failureBody("odd"), { kind: "notice", text: `${GIT_FAILED} odd`, why: "failed" });
  assert.equal(emptyView({ mode: "none", verb: "build", scope: "modified", drawer: false }, shown).loading, false);
});

test("Run All from the palette selects what the list on screen holds, and nothing before there is a list", () => {
  assert.deepEqual(selectionOfView(resultView()), ["a"]);
  assert.deepEqual(selectionOfView(undefined), []);
  assert.deepEqual(selectionOfView(emptyView({ mode: "none", verb: "build", scope: "modified", drawer: false }, { kind: "notice", text: "x" })), []);
});

test("the webview may open only the files the tab listed", () => {
  const view = resultView();
  for (const file of ["models/a.sql", "models/c.sql", "macros/m.sql", "docs/readme.md"]) assert.equal(isListedFile(view, file), true, file);
  assert.equal(isListedFile(view, "models/other.sql"), false);
  assert.equal(isListedFile(view, "../outside.sql"), false);
  assert.equal(isListedFile(undefined, "models/a.sql"), false);
});

test("two checkpoints made in one minute have different labels", () => {
  const at = new Date(2026, 11, 12, 14, 2, 7).getTime();
  assert.equal(checkpointLabel({ createdAt: at }), "Checkpoint 2026-12-12 14:02:07");
  assert.notEqual(checkpointLabel({ createdAt: at }), checkpointLabel({ createdAt: at + 20_000 }));
});

const MINUTE = 60_000;
const HOURS = 60 * MINUTE;

test("a time is told as its age, in the coarsest unit that is true", () => {
  const now = Date.UTC(2026, 11, 12, 15, 0, 0);
  assert.equal(relativeTime(now, now), "just now");
  assert.equal(relativeTime(now - 59_000, now), "just now");
  assert.equal(relativeTime(now + 5 * MINUTE, now), "just now", "a clock that is ahead is not an age in the future");
  assert.equal(relativeTime(now - 60_000, now), "1 min ago");
  assert.equal(relativeTime(now - 12 * MINUTE, now), "12 min ago");
  assert.equal(relativeTime(now - 59 * MINUTE, now), "59 min ago");
  assert.equal(relativeTime(now - 60 * MINUTE, now), "1 h ago");
  assert.equal(relativeTime(now - 23 * HOURS, now), "23 h ago");
  assert.equal(relativeTime(now - 24 * HOURS, now), "yesterday");
  assert.equal(relativeTime(now - 47 * HOURS, now), "yesterday");
  assert.equal(relativeTime(now - 72 * HOURS, now), "3 days ago");
  assert.match(relativeTime(now - 90 * 24 * HOURS, now), /^\d{4}-\d{2}-\d{2}$/);
});

test("the state is said once, with its age or that the manifest is missing", () => {
  const now = 1_000_000_000_000;
  assert.equal(stateText({ path: "artifacts", hasManifest: true, manifestAt: now - 12 * MINUTE }, now), "artifacts/manifest.json · 12 min ago");
  assert.equal(stateText({ path: "target/prod/", hasManifest: true, manifestAt: now }, now), "target/prod/manifest.json · just now");
  assert.equal(stateText({ path: "artifacts", hasManifest: false, manifestAt: null }, now), "artifacts/manifest.json · missing");
});

test("the checkpoints are worded by their time when made today, by their date when older, told apart when alike", () => {
  const now = new Date(2026, 11, 12, 18, 0, 0).getTime();
  const at = (day: number, hour: number, minute: number, second = 0) => new Date(2026, 11, day, hour, minute, second).getTime();
  const option = (id: string, time: number | null) => ({ id, label: id, at: time });
  assert.deepEqual(compactSince([option("a", at(12, 16, 19, 58)), option("b", at(11, 9, 30, 41)), option("mergeBase", null)], now), ["Checkpoint 16:19:58", "Checkpoint 2026-12-11", "mergeBase"]);
  assert.deepEqual(compactSince([option("a", at(10, 9, 30, 41)), option("b", at(10, 15, 2, 3))], now), ["Checkpoint 12-10 09:30:41", "Checkpoint 12-10 15:02:03"]);
  assert.equal(scopeLabel("modified", 3), "Modified");
  assert.equal(scopeLabel("chain", 3), "Chain +3");
  assert.equal(scopeLabel("chain", 0), "Chain");
});

test("the note about Chain and the list differing is for a manifest older than the checkpoint", () => {
  const view = (manifestAt: number | null, sinceAt: number | null) => ({ sinceAt, state: { path: "a", manifest: "", hasManifest: manifestAt !== null, manifestAt } });
  assert.equal(manifestOlderThanSince(view(100, 200)), true);
  assert.equal(manifestOlderThanSince(view(300, 200)), false);
  assert.equal(manifestOlderThanSince(view(null, 200)), false, "a missing manifest is the refusal's to say");
  assert.equal(manifestOlderThanSince(view(100, null)), false, "no checkpoint to compare with: the merge-base");
});

test("the primary button says what it runs, and the count line what is built", () => {
  assert.equal(verbLabel("build"), "Build");
  assert.equal(runLabel("build", "modified", 2), "Build 2 modified");
  assert.equal(runLabel("snapshot", "modified", 1), "Snapshot 1 modified");
  assert.equal(runLabel("test", "modified", 0), "Nothing to test");
  assert.equal(runLabel("build", "chain", 0), "Build chain");
  assert.equal(summaryText(4, 4), "4 changed");
  assert.equal(summaryText(6, 3), "6 changed · 3 to build");
});

test("a file is split into its folder and its name, and a reason into its word and its name", () => {
  assert.deepEqual(fileParts("models/staging/stg_orders.sql"), { dir: "models/staging/", base: "stg_orders.sql" });
  assert.deepEqual(fileParts("dbt_project.yml"), { dir: "", base: "dbt_project.yml" });
  assert.deepEqual(reasonParts("macro upper_status"), { word: "macro", name: "upper_status" });
  assert.deepEqual(reasonParts("seedData"), { word: "seed data", name: "" });
  assert.deepEqual(reasonParts("template"), { word: "SQL", name: "" });
  assert.equal(reasonTone("added"), "add");
  assert.equal(reasonTone("deleted"), "remove");
  assert.equal(reasonTone("macro cents"), "neutral");
});

test("a row shows the server's last run as its outcome, for the first rows only, and none when it never ran", () => {
  const row = (name: string, lastRun?: string) => ({ kind: "model" as const, name, reasons: ["template"], file: `models/${name}.sql`, buildable: true, ...(lastRun === undefined ? {} : { lastRun }) });
  const views = rowViews([row("a", "built in 0.2 s · 14:02"), row("b"), row("c", "failed · 14:03 · changed since")], 2);
  assert.deepEqual(
    views.map((view) => view.outcome),
    ["built in 0.2 s · 14:02", null, null],
    "the third row is past the limit",
  );
  assert.deepEqual(readOutcome(views[0]!.outcome), { tone: "ok", word: "built", time: "14:02", stale: false, full: "built in 0.2 s · 14:02" });
  assert.equal(readOutcome(views[1]!.outcome), null, "a row without lastRun has no last run");
  assert.ok(views.every((view) => view.command === null));
  assert.equal(views[0]!.name, "a");
});

test("the lens of a model's last run is read as a status, a word and a time", () => {
  assert.equal(readOutcome(null), null);
  assert.equal(readOutcome(""), null);
  assert.deepEqual(readOutcome("built in 1.2 s · 14:02"), { tone: "ok", word: "built", time: "14:02", stale: false, full: "built in 1.2 s · 14:02" });
  assert.deepEqual(readOutcome("failed after 3.4 s · 13:58 · changed since"), {
    tone: "fail",
    word: "failed",
    time: "13:58",
    stale: true,
    full: "failed after 3.4 s · 13:58 · changed since",
  });
  assert.equal(readOutcome("built with a warning · 09:01")?.tone, "warn");
  assert.equal(readOutcome("skipped: stg_orders failed · 09:01")?.word, "skipped");
  assert.equal(readOutcome("skipped: stg_orders failed · 09:01")?.tone, "warn");
  assert.equal(readOutcome("not rebuilt: nothing changed · 09:01")?.word, "reused");
  assert.equal(readOutcome("1 of 2 tests failed · 09:01")?.tone, "fail");
  assert.equal(readOutcome("3 tests passed · 09:01")?.word, "passed");
  assert.equal(readOutcome("built in 2 s")?.time, "", "a lens without a time");
});

test("a command line is cut so that the selection stands out and the flags recede", () => {
  const roles = (line: string) => tokenizeCommand(line).filter((token) => token.role !== "space").map((token) => `${token.role}:${token.text}`);
  assert.deepEqual(roles("dbt build --select stg_orders orders --state artifacts"), [
    "bin:dbt",
    "verb:build",
    "flag:--select",
    "select:stg_orders",
    "select:orders",
    "flag:--state",
    "arg:artifacts",
  ]);
  assert.deepEqual(roles("dbt clone --select +a --exclude a b --state s"), ["bin:dbt", "verb:clone", "flag:--select", "select:+a", "flag:--exclude", "select:a", "select:b", "flag:--state", "arg:s"]);
  const line = "dbt  build   --select a";
  assert.equal(tokenizeCommand(line).map((token) => token.text).join(""), line, "nothing is lost, spaces included");
});

test("the empty states can send the user to the folder and the source control view, and nowhere else", () => {
  assert.deepEqual(parseModifiedMessage({ type: "go", to: "folder" }), { type: "go", to: "folder" });
  assert.deepEqual(parseModifiedMessage({ type: "go", to: "scm" }), { type: "go", to: "scm" });
  assert.equal(parseModifiedMessage({ type: "go", to: "workbench.action.quit" }), undefined);
  assert.equal(parseModifiedMessage({ type: "go" }), undefined);
});

test("a clone of the chain names its members: the buildable modified nodes, and what lies between them", () => {
  const row = (name: string, buildable = true) => ({ kind: "model" as const, name, reasons: [], file: `${name}.sql`, buildable });
  assert.deepEqual(chainMembers([row("a"), row("src", false), row("b")], [row("k"), row("a"), row("off", false)]), ["a", "b", "k"]);
  assert.deepEqual(chainMembers([], []), []);
  assert.deepEqual(chainMembersOfView(resultView()), ["a", "c"]);
  assert.deepEqual(chainMembersOfView(undefined), []);
});

test("the tab may ask the host to copy the command it shows, to change its scope and to open its drawer, and nothing else", () => {
  assert.deepEqual(parseModifiedMessage({ type: "copy" }), { type: "copy" });
  assert.deepEqual(parseModifiedMessage({ type: "scope", scope: "chain" }), { type: "scope", scope: "chain" });
  assert.equal(parseModifiedMessage({ type: "scope", scope: "all" }), undefined);
  assert.deepEqual(parseModifiedMessage({ type: "drawer", open: true }), { type: "drawer", open: true });
  assert.equal(parseModifiedMessage({ type: "drawer", open: "yes" }), undefined);
});
