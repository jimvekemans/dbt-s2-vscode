import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PlannedStatement } from "../src/generated/PlannedStatement";
import type { PreviewOutcome } from "../src/generated/PreviewOutcome";
import type { PreviewResult } from "../src/generated/PreviewResult";
import { isCancelling, parseResultsMessage, RERUN_FILE_CHANGED, type ResultsView } from "../src/results";
import { ScratchRun, stateOf, stateWords, stripLabel, stripSpoken, stripTooltip, summaryLine, type RunEntry } from "../src/scratchRun";
import { RerunButton } from "../src/webview/results/RerunButton";
import { RowLimitSelect } from "../src/webview/results/RowLimitSelect";
import { Strip } from "../src/webview/results/Strip";

// Runs as out/test/scratchRun.test.mjs.
const extensionDir = fileURLToPath(new URL("../../", import.meta.url));
const manifest = JSON.parse(fs.readFileSync(path.join(extensionDir, "package.json"), "utf8"));
const MESSAGES = path.join(extensionDir, "../server/fixtures/live/goldens/messages.md");

/** The fenced text under `## <name>` in the goldens. */
function golden(name: string): string {
  const section = fs.readFileSync(MESSAGES, "utf8").split(/^## /m).find((each) => each.startsWith(`${name}\n`));
  assert.ok(section, `no golden ${name}`);
  const match = /```\n([\s\S]*?)\n```/.exec(section);
  assert.ok(match, `golden ${name} has no fenced block`);
  return match[1];
}

const entry = (state: RunEntry["state"], rows?: number, line = 12, excerpt = "select customer_id, count(*)…"): RunEntry => ({
  state,
  line,
  excerpt,
  rows,
  startedAt: undefined,
});

/** The six states of the strip's golden, in its order. */
const SIX: RunEntry[] = [entry("rows", 200), entry("rows", 0), entry("failed"), entry("notSent"), entry("running"), entry("waiting")];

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
  // In an open suggestion list Shift+Enter keeps its meaning there.
  assert.equal(shiftEnter[0].when, "editorTextFocus && dbtS2.editorScratch && !findWidgetVisible && !suggestWidgetVisible");
  // The keys of one statement stay as they were.
  const sameWhen = bindings.filter((b) => b.command === "dbtS2.runScratch").map((b) => b.when);
  const scratchKeys = "editorTextFocus && dbtS2.editorScratch && !findWidgetVisible";
  assert.deepEqual(sameWhen, [scratchKeys, scratchKeys]);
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

test("the_summary_counts_rows_failures_and_not_run", () => {
  const done = (entries: RunEntry[], elapsedMs: number) => summaryLine({ file: "checks.sql", target: "default", entries, elapsedMs });
  // Six statements: four succeeded (one of them returned no rows), one failed, one was refused by the guard.
  const six = [entry("rows", 3), entry("rows", 0), entry("rows", 7), entry("notSent"), entry("failed"), entry("rows", 1)];
  assert.equal(done(six, 2400), golden("run-summary"));
  // Two statements, both succeeded, one with no rows; a count of 0 leaves its part out.
  assert.equal(done([entry("rows", 200), entry("rows", 0)], 600), "checks.sql · 2 statements · default · 2 succeeded · 0.6 s");
  // The one part that stays at 0 is the succeeded.
  assert.equal(done([entry("failed"), entry("failed")], 12_000), "checks.sql · 2 statements · default · 0 succeeded · 2 failed · 12 s");
  // A cancelled statement is not hidden in "not run", and a statement the guard refused is not one the run never reached.
  const cancelled = [entry("rows", 1), entry("cancelled"), entry("notRun"), entry("notRun")];
  assert.equal(done(cancelled, 3200), "checks.sql · 4 statements · default · 1 succeeded · 1 cancelled · 2 not run · 3.2 s");
  const everything = [entry("rows", 1), entry("failed"), entry("cancelled"), entry("notSent"), entry("notRun")];
  assert.equal(done(everything, 900), "checks.sql · 5 statements · default · 1 succeeded · 1 failed · 1 cancelled · 1 not sent · 1 not run · 0.9 s");
  // While it goes on: the statement it is at.
  const running = [entry("rows", 3), entry("rows", 1), entry("running"), entry("waiting"), entry("waiting"), entry("waiting")];
  assert.equal(summaryLine({ file: "checks.sql", target: "default", entries: running, elapsedMs: undefined }), golden("run-summary-running"));
});

test("the_strip_names_each_state", () => {
  assert.deepEqual(
    SIX.map((each, index) => stripLabel(index, each)),
    golden("run-strip").split("\n"),
  );
  assert.equal(stripLabel(0, entry("rows", 1)), "1 · 1 row");
  assert.equal(stripLabel(0, entry("rows", 1204)), "1 · 1,204 rows");
  assert.equal(stripLabel(2, entry("cancelled")), "3 · cancelled");
  // A run that was stopped: the one that ran, then the ones it never reached.
  const stopped = [entry("rows", 3), entry("cancelled"), entry("notRun"), entry("notRun")];
  assert.deepEqual(
    stopped.map((each, index) => stripLabel(index, each)),
    golden("run-strip-stopped").split("\n"),
  );
  assert.equal(stripTooltip(entry("rows", 1)), golden("run-strip-tooltip"));
  assert.equal(stripSpoken(2, 6, entry("failed")), "Statement 3 of 6, line 12: failed");
  assert.equal(stripSpoken(3, 6, entry("notSent")), "Statement 4 of 6, line 12: not sent");
  assert.equal(stripSpoken(3, 6, entry("notRun")), "Statement 4 of 6, line 12: not run");
  // On screen: one tab per statement, each with its number and its word in the text.
  const markup = renderToStaticMarkup(createElement(Strip, { entries: SIX, open: 0, onOpen: () => undefined }));
  const tabs = [...markup.matchAll(/<button[^>]*role="tab"[^>]*>([^<]*)<\/button>/g)].map((match) => match[1]);
  assert.deepEqual(tabs, golden("run-strip").split("\n"));
  assert.match(markup, /role="tablist"/);
  assert.equal([...markup.matchAll(/aria-selected="true"/g)].length, 1);
  assert.match(markup, /title="line 12: select customer_id, count\(\*\)…"/);
  assert.match(markup, /aria-label="Statement 3 of 6, line 12: failed"/);
  // Failed reads as failed without any colour: the word is in the text, and the state is not only a class.
  assert.ok(stateWords(entry("failed")) !== stateWords(entry("rows", 0)));
});

test("a_hundred_entries_are_a_hundred_tabs_in_one_row_that_scrolls", () => {
  const many = Array.from({ length: 100 }, (_, index) => entry(index % 7 === 3 ? "failed" : "rows", index, index + 1));
  const markup = renderToStaticMarkup(createElement(Strip, { entries: many, open: 41, onOpen: () => undefined }));
  assert.equal([...markup.matchAll(/role="tab"/g)].length, 100);
  // One tab stop: the open entry; the others are reached with the arrow keys.
  assert.equal([...markup.matchAll(/tabindex="0"/g)].length, 1);
  assert.equal([...markup.matchAll(/tabindex="-1"/g)].length, 99);
});

const planned = (count: number): PlannedStatement[] =>
  Array.from({ length: count }, (_, index) => ({
    range: { start: { line: index * 2, character: 0 }, end: { line: index * 2, character: 8 } },
    excerpt: `select ${index + 1}`,
  }));

const rowsResult = (rows: number, outcome: PreviewOutcome = "rows"): PreviewResult => ({
  resultId: 1,
  outcome,
  header: "checks.sql · line 1 · default · 200 rows · 0.4 s",
  model: "checks.sql",
  node: null,
  cte: null,
  target: "default",
  variant: "normal",
  variants: [],
  rowLimit: 200,
  page: outcome === "rows" ? { columns: [], rows: Array.from({ length: rows }, () => []) } : null,
  moreRows: false,
  problem: null,
  sql: "select 1",
});

test("one_statement_shows_no_strip", () => {
  const one = new ScratchRun("checks.sql", "default", planned(1));
  assert.equal(one.view(1000).kind, "running", "while it runs, as one statement does today");
  one.apply({ kind: "running", index: 0 }, 1000);
  one.apply({ kind: "done", index: 0, result: rowsResult(3) }, 1500);
  one.end({ ended: "finished", elapsedMs: 500 });
  const view = one.view(2000);
  assert.equal(view.kind, "result");
  assert.equal(view.kind === "result" && view.result.header, "checks.sql · line 1 · default · 200 rows · 0.4 s");
  // Two or more: the strip.
  const two = new ScratchRun("checks.sql", "default", planned(2));
  assert.equal(two.view(1000).kind, "run");
});

test("the_first_entry_is_open_and_only_the_user_changes_it", () => {
  const run = new ScratchRun("checks.sql", "default", planned(3));
  const opened = () => {
    const view = run.view(0);
    return view.kind === "run" ? view.run.open : -1;
  };
  assert.equal(opened(), 0);
  run.apply({ kind: "running", index: 0 }, 1);
  run.apply({ kind: "done", index: 0, result: rowsResult(1) }, 2);
  run.apply({ kind: "running", index: 1 }, 3);
  run.apply({ kind: "done", index: 1, result: rowsResult(0, "rejected") }, 4);
  run.apply({ kind: "done", index: 2, result: rowsResult(0, "notSent") }, 5);
  assert.equal(stateOf("notRun"), "notRun");
  run.end({ ended: "finished", elapsedMs: 4 });
  assert.equal(opened(), 0, "a failure does not take the panel to it");
  run.choose(1);
  assert.equal(opened(), 1);
  run.choose(7);
  assert.equal(opened(), 1, "an entry that is not there is not opened");
  const view = run.view(0);
  assert.ok(view.kind === "run" && view.run.shown?.outcome === "rejected");
  assert.deepEqual(
    view.kind === "run" ? view.run.entries.map((each) => each.state) : [],
    ["rows", "failed", "notSent"],
  );
});

test("the_panel_takes_the_message_that_opens_an_entry_and_no_other", () => {
  assert.deepEqual(parseResultsMessage({ type: "openEntry", index: 3 }), { type: "openEntry", index: 3 });
  assert.equal(parseResultsMessage({ type: "openEntry", index: -1 }), undefined);
  assert.equal(parseResultsMessage({ type: "openEntry", index: "3" }), undefined);
});

test("rerun_of_a_selection_is_disabled_once_the_file_changed", () => {
  const rerun = (fileChanged: boolean) => renderToStaticMarkup(createElement(RerunButton, { fileChanged, onRerun: () => undefined }));
  const fresh = rerun(false);
  assert.ok(!/disabled/.test(fresh), fresh);
  assert.match(fresh, /title="Run this preview again"/);
  const stale = rerun(true);
  assert.match(stale, /<button[^>]* disabled=""/);
  assert.match(stale, /title="The file changed since this run\. Press Shift\+Enter to run again\."/);
  assert.equal(RERUN_FILE_CHANGED, "The file changed since this run. Press Shift+Enter to run again.");
});

test("the_rows_selector_is_disabled_with_rerun_once_the_file_changed", () => {
  const rows = (fileChanged: boolean) => renderToStaticMarkup(createElement(RowLimitSelect, { rowLimit: 200, fileChanged, onRowLimit: () => undefined }));
  const fresh = rows(false);
  assert.ok(!/disabled|title=/.test(fresh), fresh);
  const stale = rows(true);
  assert.match(stale, /<select[^>]* disabled=""/);
  // The same words as Rerun: changing the rows would run the old ranges again.
  assert.match(stale, /<label[^>]* title="The file changed since this run\. Press Shift\+Enter to run again\."/);
});

test("an_entry_opened_after_the_file_changed_shows_no_place_in_it", () => {
  const run = new ScratchRun("checks.sql", "default", planned(3));
  assert.deepEqual(run.rangeOf(1), planned(3)[1].range);
  run.fileChanged();
  // The editor is not shown an old range: nothing is marked or revealed.
  assert.equal(run.rangeOf(0), undefined);
  assert.equal(run.rangeOf(1), undefined);
  // The entries and their results stay.
  run.apply({ kind: "done", index: 1, result: rowsResult(2) }, 1);
  run.choose(1);
  assert.equal(run.resultOf(1)?.page?.rows.length, 2);
});

test("cancel_says_cancelling_until_the_run_it_was_chosen_in_has_ended", () => {
  // A run of one statement is shown as a single statement: the server's next step is another running view of it.
  const running = (startedAt: number): ResultsView => ({ kind: "running", what: "Running line 1 of checks.sql…", startedAt });
  assert.equal(isCancelling(4, { view: running(10), run: 4 }), true);
  assert.equal(isCancelling(4, { view: running(11), run: 4 }), true, "the statement started: still cancelling");
  assert.equal(isCancelling(4, { view: { kind: "result", result: rowsResult(0, "cancelled") }, run: 4 }), false);
  // A run of several statements keeps telling its statements while it stops.
  const strip = (elapsedMs: number | undefined): ResultsView => {
    const view = new ScratchRun("checks.sql", "default", planned(3)).view(0);
    assert.ok(view.kind === "run");
    return { kind: "run", run: { ...view.run, elapsedMs } };
  };
  assert.equal(isCancelling(7, { view: strip(undefined), run: 7 }), true);
  assert.equal(isCancelling(7, { view: strip(900), run: 7 }), false);
  // A newer run starts with Cancel; so does a run nobody cancelled.
  assert.equal(isCancelling(4, { view: running(12), run: 5 }), false);
  assert.equal(isCancelling(undefined, { view: running(12), run: 5 }), false);
});
