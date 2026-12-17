import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import type { PreviewOutcome } from "../src/generated/PreviewOutcome";
import {
  closeLabel,
  endStateOf,
  entryKey,
  keepAliveTitle,
  kindOfRun,
  limitNote,
  MAX_QUERIES,
  NO_QUERIES,
  queryPickItems,
  QueryList,
  queryStateOf,
  stateText,
  stopsAtOf,
  stateWord,
  tabLabel,
  tabSpoken,
  tabTooltip,
  uniqueTitles,
  type Listed,
  type QueryState,
  type QueryTab,
  type QueriesView,
} from "../src/queries";
import type { PreviewResult } from "../src/generated/PreviewResult";
import { runningText, type ResultsView } from "../src/results";
import { ScratchRun, statementAt, type RunEntry } from "../src/scratchRun";
import { KeepAliveSwitch } from "../src/webview/results/KeepAliveSwitch";
import { QueryTabs } from "../src/webview/results/QueryTabs";

// Runs as out/test/queries.test.mjs.

class Entry implements Listed {
  constructor(
    readonly id: string,
    public key: string | undefined,
    public running = false,
    /** Entries that ended are told apart by when: by default in the order they were made. */
    public endedAt = Number(id.slice(1)),
  ) {}
}

const listOf = (...entries: Entry[]) => {
  const list = new QueryList<Entry>();
  for (const entry of entries) list.add(entry);
  return list;
};
const ids = (list: QueryList<Entry>) => list.all.map((entry) => entry.id);

const MODEL = entryKey("/p", "file:///p/models/stg_orders.sql", { kind: "model" });
const PAID = entryKey("/p", "file:///p/models/stg_orders.sql", { kind: "cte", name: "paid" });
const SCRATCH = entryKey("/p", "file:///p/checks.sql", { kind: "scratch" });

test("a preview has one entry per file and scope: the same scope restarts its entry, running or not", () => {
  const model = new Entry("q1", MODEL, true);
  const paid = new Entry("q2", PAID);
  const list = listOf(model, paid);
  assert.equal(list.reusable(MODEL, "preview"), model, "a run that still goes on is the entry to cancel and restart");
  model.running = false;
  assert.equal(list.reusable(MODEL, "preview"), model);
  assert.equal(list.reusable(PAID, "preview"), paid);
  assert.equal(list.reusable(entryKey("/p", "file:///p/models/other.sql", { kind: "model" }), "preview"), undefined, "another file");
  assert.equal(list.reusable(entryKey("/q", "file:///p/models/stg_orders.sql", { kind: "model" }), "preview"), undefined, "another project");
  assert.equal(list.reusable(entryKey("/p", "file:///p/models/stg_orders.sql", { kind: "cte", name: "other" }), "preview"), undefined, "another CTE");
});

test("a scratch run takes the entry of its file once that has ended, and a file whose entry runs gets a second one", () => {
  const first = new Entry("q1", SCRATCH, true);
  const list = listOf(first, new Entry("q2", MODEL));
  assert.equal(list.reusable(SCRATCH, "scratch"), undefined, "the entry still runs: the new run gets one of its own");
  first.running = false;
  assert.equal(list.reusable(SCRATCH, "scratch"), first);
  // Two entries of one file: the newest that has ended.
  const second = new Entry("q3", SCRATCH);
  list.add(second);
  assert.equal(list.reusable(SCRATCH, "scratch"), second);
  second.running = true;
  assert.equal(list.reusable(SCRATCH, "scratch"), first);
  first.running = true;
  assert.equal(list.reusable(SCRATCH, "scratch"), undefined);
});

test("a statement and a file run of one file share an entry key, the scope of a CTE at a cursor has none yet", () => {
  assert.equal(entryKey("/p", "file:///p/checks.sql", { kind: "scratch" }), entryKey("/p", "file:///p/checks.sql", { kind: "scratchFile" }));
  assert.notEqual(SCRATCH, entryKey("/p", "file:///p/other.sql", { kind: "scratch" }));
  assert.notEqual(MODEL, PAID);
  assert.equal(entryKey("/p", "file:///p/models/stg_orders.sql", { kind: "at" }), undefined);
  assert.equal(new QueryList<Entry>().reusable(undefined, "preview"), undefined, "no key finds nothing, even an entry with none");
  assert.equal(listOf(new Entry("q1", undefined)).reusable(undefined, "scratch"), undefined);
  assert.deepEqual([kindOfRun({ kind: "model" }), kindOfRun({ kind: "cte", name: "a" }), kindOfRun({ kind: "at" }), kindOfRun({ kind: "scratch" }), kindOfRun({ kind: "scratchFile" })], ["preview", "preview", "preview", "scratch", "scratch"]);
});

test("the list keeps eight entries: the one that ended longest ago goes first, a running one never goes by itself", () => {
  assert.equal(MAX_QUERIES, 8);
  const list = new QueryList<Entry>();
  const made = Array.from({ length: 8 }, (_, index) => new Entry(`q${index + 1}`, `k${index + 1}`, index < 2));
  for (const entry of made) assert.deepEqual(list.add(entry), []);
  assert.equal(list.all.length, 8);
  // q1 and q2 run: the oldest that ended is q3.
  const gone = list.add(new Entry("q9", "k9"));
  assert.deepEqual(gone.map((entry) => entry.id), ["q3"]);
  assert.deepEqual(ids(list), ["q1", "q2", "q4", "q5", "q6", "q7", "q8", "q9"]);
  assert.deepEqual(list.add(new Entry("q10", "k10", true)).map((entry) => entry.id), ["q4"]);
  // The entry that comes never goes in its own place, even when it is the only one that has ended.
  const full = new QueryList<Entry>();
  for (let index = 1; index <= 8; index++) full.add(new Entry(`r${index}`, undefined, true));
  const grown = full.add(new Entry("r9", undefined));
  assert.deepEqual(grown, [], "all the others run: nothing goes, the list is longer for a while");
  assert.equal(full.all.length, 9);
});

test("the entry that ended longest ago goes, not the one made first", () => {
  const list = new QueryList<Entry>(3);
  // q1 was made first and ran long; q2 and q3 ended before it.
  for (const entry of [new Entry("q1", "a", false, 900), new Entry("q2", "b", false, 300), new Entry("q3", "c", false, 200)]) list.add(entry);
  assert.deepEqual(list.add(new Entry("q4", "d", false, 1000)).map((entry) => entry.id), ["q3"]);
  assert.deepEqual(ids(list), ["q1", "q2", "q4"]);
  // Two that ended in the same millisecond: the first in the row.
  const tied = new QueryList<Entry>(2);
  tied.add(new Entry("q1", "a", false, 5));
  tied.add(new Entry("q2", "b", false, 5));
  assert.deepEqual(tied.add(new Entry("q3", "c", false, 5)).map((entry) => entry.id), ["q1"]);
});

test("the entry that was open when it was pushed out leaves the new one open", () => {
  const list = new QueryList<Entry>(2);
  const a = new Entry("q1", "a");
  const b = new Entry("q2", "b", true);
  list.add(a);
  list.add(b);
  list.select("q1");
  assert.deepEqual(list.add(new Entry("q3", "c")).map((entry) => entry.id), ["q1"]);
  assert.equal(list.selected?.id, "q3");
});

test("a new run is selected by the panel, and the list opens only entries it holds", () => {
  const list = listOf(new Entry("q1", "a"), new Entry("q2", "b"));
  const open = () => list.selected?.id;
  assert.equal(open(), undefined, "nothing is open until a run selects its entry");
  assert.equal(list.select("q2"), true);
  assert.equal(open(), "q2");
  assert.equal(list.select("q9"), false, "an id the host did not issue");
  assert.equal(open(), "q2");
  assert.equal(list.find("q1")?.id, "q1");
  assert.equal(list.find("nope"), undefined);
});

test("closing the open tab opens its neighbour, the next one first; closing the last one leaves nothing open", () => {
  const list = listOf(new Entry("q1", "a"), new Entry("q2", "b"), new Entry("q3", "c"));
  list.select("q2");
  assert.equal(list.close("q2")?.id, "q2");
  assert.equal(list.selected?.id, "q3", "the next one");
  assert.equal(list.close("q3")?.id, "q3");
  assert.equal(list.selected?.id, "q1", "no next one: the one before");
  list.add(new Entry("q4", "d"));
  list.select("q1");
  assert.equal(list.close("q4")?.id, "q4");
  assert.equal(list.selected?.id, "q1", "closing a tab that is not open keeps the open one");
  assert.equal(list.close("q1")?.id, "q1");
  assert.equal(list.selected, undefined, "the last one: the panel is idle again");
  assert.deepEqual(list.all, []);
  assert.equal(list.close("q1"), undefined, "an entry that is gone");
});

test("a query that ends while another is open leaves the selection alone: only a run or the user moves it", () => {
  const list = listOf(new Entry("q1", "a", true), new Entry("q2", "b", true));
  list.select("q2");
  (list.all[0] as Entry).running = false;
  assert.equal(list.selected?.id, "q2");
  assert.equal(list.runningCount, 1);
});

test("a CTE at a cursor that turns out to be a scope held before replaces that entry in its place", () => {
  const model = new Entry("q1", MODEL);
  const older = new Entry("q2", PAID);
  const other = new Entry("q3", SCRATCH);
  const cursor = new Entry("q4", undefined);
  const list = listOf(model, older, other, cursor);
  list.select("q2");
  assert.deepEqual(list.rekey(cursor, PAID).map((entry) => entry.id), ["q2"]);
  assert.deepEqual(ids(list), ["q1", "q4", "q3"], "the new one took the place of the older");
  assert.equal(list.selected?.id, "q4", "and the tab that was open is the new one");
  assert.equal(cursor.key, PAID);
  // A scope nobody holds only gets its key; no key changes nothing else.
  const lone = new Entry("q5", undefined);
  list.add(lone);
  assert.deepEqual(list.rekey(lone, entryKey("/p", "file:///p/models/other.sql", { kind: "model" })), []);
  assert.deepEqual(list.rekey(lone, undefined), []);
  assert.deepEqual(ids(list), ["q1", "q4", "q3", "q5"]);
  // The CTE at the cursor was the model itself.
  assert.deepEqual(list.rekey(lone, MODEL).map((entry) => entry.id), ["q1"]);
  assert.deepEqual(ids(list), ["q5", "q4", "q3"]);
});

function tab(state: QueryState, extra: Partial<QueryTab> = {}): QueryTab {
  return { id: "q1", title: "stg_orders", state, startedAt: 1_000_000, statements: 0, at: 0, keepAlive: false, unseen: false, ...extra };
}

test("a tab says its name and how long it runs, or how it ended", () => {
  assert.equal(tabLabel(tab("running"), 1_012_300), "stg_orders · 12 s");
  assert.equal(tabLabel(tab("running"), 1_003_400), "stg_orders · 3.4 s");
  assert.equal(tabLabel(tab("running", { title: "checks.sql", statements: 6, at: 3 }), 1_065_000), "checks.sql · 3 of 6 · 1 min 05 s");
  assert.equal(tabLabel(tab("done", { title: "checks.sql", statements: 6 }), 0), "checks.sql · 6 statements · done");
  assert.equal(tabLabel(tab("failed", { title: "orders" }), 0), "orders · failed");
  const words: Record<QueryState, string> = { running: "running", done: "done", failed: "failed", cancelled: "cancelled", timedOut: "timed out", notSent: "not sent", stopped: "stopped early", offline: "offline" };
  for (const [state, word] of Object.entries(words) as [QueryState, string][]) assert.equal(stateWord(state), word);
  assert.equal(tabLabel(tab("timedOut"), 0), "stg_orders · timed out");
  assert.equal(tabLabel(tab("done", { statements: 1 }), 0), "stg_orders · done", "one statement is no run of statements");
});

test("a tab's tooltip, its spoken name and its close button never rely on the seconds that tick or on a colour", () => {
  assert.equal(tabTooltip(tab("running")), "stg_orders: running");
  assert.equal(tabTooltip(tab("running", { keepAlive: true })), "stg_orders: running, kept alive");
  assert.equal(stateText(tab("done", { keepAlive: true })), "done", "kept alive only matters to a query that runs");
  assert.equal(tabSpoken(1, 3, tab("failed", { title: "orders" })), "Query 2 of 3, orders: failed");
  assert.equal(tabSpoken(0, 2, tab("done", { unseen: true })), "Query 1 of 2, stg_orders: done, not looked at since it ended");
  assert.equal(closeLabel(tab("done")), "Close stg_orders");
  assert.equal(closeLabel(tab("running")), "Cancel and close stg_orders", "closing a query that runs cancels it, and the name says so");
});

test("tabs of one name are told apart by a number", () => {
  assert.deepEqual(uniqueTitles(["checks.sql", "stg_orders", "checks.sql", "checks.sql"]), ["checks.sql", "stg_orders", "checks.sql (2)", "checks.sql (3)"]);
  assert.deepEqual(uniqueTitles([]), []);
});

test("the quick pick lists the tabs, with how each stands", () => {
  const items = queryPickItems([tab("running", { id: "q1" }), tab("done", { id: "q2", title: "checks.sql", statements: 2 }), tab("running", { id: "q3", keepAlive: true })], 1_012_000);
  assert.deepEqual(items, [
    { label: "stg_orders · 12 s", description: "running", id: "q1" },
    { label: "checks.sql · 2 statements · done", description: "done", id: "q2" },
    { label: "stg_orders · 12 s", description: "running, kept alive", id: "q3" },
  ]);
  assert.deepEqual(queryPickItems([], 0), []);
});

test("a query ends as its outcome says, and a run of statements as its worst statement", () => {
  const outcomes: Record<PreviewOutcome, QueryState> = {
    rows: "done",
    notSent: "notSent",
    notRun: "stopped",
    tableMissing: "notSent",
    rejected: "failed",
    cancelled: "cancelled",
    timedOut: "timedOut",
    connectionLost: "failed",
  };
  for (const [outcome, state] of Object.entries(outcomes) as [PreviewOutcome, QueryState][]) assert.equal(queryStateOf(outcome), state, outcome);
  const result = (outcome: PreviewOutcome) => ({ kind: "result", result: { outcome } as PreviewResult }) as ResultsView;
  assert.equal(endStateOf(result("timedOut")), "timedOut");
  const run = (...states: RunEntry["state"][]): ResultsView => ({
    kind: "run",
    run: { file: "a.sql", target: "t", entries: states.map((state) => ({ state, line: 1, excerpt: "", rows: undefined, startedAt: undefined })), open: 0, elapsedMs: 1, shown: null },
  });
  assert.equal(endStateOf(run("rows", "rows")), "done");
  assert.equal(endStateOf(run("rows", "notSent", "rows")), "notSent");
  assert.equal(endStateOf(run("rows", "cancelled", "notRun")), "cancelled");
  assert.equal(endStateOf(run("rows", "failed", "notSent", "cancelled")), "failed");
  assert.equal(endStateOf(run("rows", "notRun")), "stopped");
  assert.equal(endStateOf({ kind: "error", message: "x" }), "failed");
  assert.equal(endStateOf({ kind: "offline", message: "x" }), "offline");
  assert.equal(endStateOf({ kind: "running", what: "x", startedAt: 0 }), "running");
});

test("Keep alive says the real limit, and the running line says when the limit stops the query", () => {
  assert.equal(keepAliveTitle(60), "Not stopped at the time limit (60 s). It runs until it ends, you cancel it, or dbt S2 goes offline.");
  assert.equal(keepAliveTitle(600), "Not stopped at the time limit (600 s). It runs until it ends, you cancel it, or dbt S2 goes offline.");
  const view = (keepAlive: boolean, stopsAt: number | null) => ({ keepAlive, stopsAt });
  assert.equal(runningText(false, 12_000, limitNote(view(false, 1_060_000), 1_000_000)), "Running · 12 s · stops at 60 s");
  assert.equal(runningText(false, 65_000, limitNote(view(true, null), 1_000_000)), "Running · 1 min 05 s · kept alive");
  // Switched off at 41 s of a run: the limit counts from the switch, so the line shows 101 s, not 60 s.
  assert.equal(runningText(false, 41_000, limitNote(view(false, 1_000_000 + 41_000 + 60_000), 1_000_000)), "Running · 41 s · stops at 101 s");
  assert.equal(runningText(false, 3_400, limitNote(view(false, null), 1_000_000)), "Running · 3.4 s", "no limit known: nothing is claimed");
  assert.equal(runningText(true, 12_000, limitNote(view(true, null), 0)), "Cancelling… · 12 s", "a query that is cancelled has no limit to speak of");
  // A statement that starts later in a run counts from its own start.
  assert.equal(runningText(false, 2_000, limitNote(view(false, 5_000_000 + 60_000), 5_000_000)), "Running · 2.0 s · stops at 60 s");
});

test("the host works out when the limit stops a query from when it was last set, not from the start of the run", () => {
  const query = { running: true, keepAlive: false, limitSetAt: 1_000_000, statementSince: undefined, timeoutSeconds: 60 };
  assert.equal(stopsAtOf(query), 1_060_000);
  assert.equal(stopsAtOf({ ...query, timeoutSeconds: 600 }), 1_600_000);
  assert.equal(stopsAtOf({ ...query, keepAlive: true }), null, "kept alive: no limit");
  assert.equal(stopsAtOf({ ...query, running: false }), null, "it does not run");
  // Switched off 41 s into the run: the limit counts from the switch.
  assert.equal(stopsAtOf({ ...query, limitSetAt: 1_041_000 }), 1_101_000);
  // The statement of a run that was sent after the limit was set counts from its own start; one sent before it, from the switch.
  assert.equal(stopsAtOf({ ...query, statementSince: 1_030_000 }), 1_090_000);
  assert.equal(stopsAtOf({ ...query, limitSetAt: 1_050_000, statementSince: 1_030_000 }), 1_110_000);
});

test("a run of statements knows which statement it is at and when the one that runs was sent", () => {
  const run = new ScratchRun("a.sql", "t", [1, 2, 3].map((n) => ({ range: { start: { line: n, character: 0 }, end: { line: n, character: 4 } }, excerpt: `select ${n}` })));
  assert.equal(run.runningSince, undefined);
  run.apply({ kind: "running", index: 0 }, 5_000);
  assert.equal(run.runningSince, 5_000);
  run.apply({ kind: "running", index: 1 }, 7_000);
  assert.equal(run.runningSince, 5_000, "the first that runs; a run sends one statement at a time");
  const entries: Pick<RunEntry, "state">[] = [{ state: "rows" }, { state: "rows" }, { state: "waiting" }];
  assert.equal(statementAt(entries), 3);
  assert.equal(statementAt([{ state: "rows" }, { state: "running" }, { state: "waiting" }]), 2);
  assert.equal(statementAt([{ state: "waiting" }, { state: "waiting" }]), 1);
  assert.equal(statementAt([{ state: "rows" }, { state: "rows" }]), 2, "never past the last");
});

const queriesView = (tabs: QueryTab[], selected: string | null): QueriesView => ({ ...NO_QUERIES, tabs, selected });

test("the row of tabs is not drawn for one query, and is for two", () => {
  const draw = (tabs: QueryTab[], selected: string | null) => renderToStaticMarkup(createElement(QueryTabs, { queries: queriesView(tabs, selected), now: 1_012_000, onSelect: () => undefined, onClose: () => undefined }));
  assert.equal(draw([], null), "");
  assert.equal(draw([tab("running")], "q1"), "", "with one query the panel looks as it did");
  const two = draw([tab("running", { id: "q1" }), tab("failed", { id: "q2", title: "orders" })], "q2");
  assert.match(two, /role="tablist"[^>]*aria-label="Queries"/);
  const labels = [...two.matchAll(/<button[^>]*role="tab"[^>]*>(?:<span[^>]*><\/span>)?<span class="qtab-label">([^<]*)<\/span><\/button>/g)].map((match) => match[1]);
  assert.deepEqual(labels, ["stg_orders · 12 s", "orders · failed"]);
  assert.equal([...two.matchAll(/aria-selected="true"/g)].length, 1);
  assert.match(two, /id="query-q2"[^>]*aria-selected="true"/);
  assert.equal([...two.matchAll(/tabindex="0"/g)].length, 2, "the open tab and its close button are the tab stops of the row");
  assert.equal([...two.matchAll(/class="spin"/g)].length, 1, "a ring for the one that runs, none for the one that failed");
  assert.match(two, /aria-label="Cancel and close stg_orders"/);
  assert.match(two, /aria-label="Close orders"/);
  assert.match(two, /aria-label="Query 2 of 2, orders: failed"/);
});

test("eight tabs are eight tabs and eight close buttons, in one row", () => {
  const tabs = Array.from({ length: 8 }, (_, index) => tab(index % 2 ? "done" : "failed", { id: `q${index + 1}`, title: `model_${index + 1}` }));
  const markup = renderToStaticMarkup(createElement(QueryTabs, { queries: queriesView(tabs, "q8"), now: 0, onSelect: () => undefined, onClose: () => undefined }));
  assert.equal([...markup.matchAll(/role="tab"/g)].length, 8);
  assert.equal([...markup.matchAll(/class="qtab-close"/g)].length, 8);
  assert.equal([...markup.matchAll(/role="tablist"/g)].length, 1);
});

test("Keep alive is a switch: it says on or off, carries the real limit in its title, and flips what it is told", () => {
  const draw = (on: boolean, seconds = 60) => renderToStaticMarkup(createElement(KeepAliveSwitch, { on, timeoutSeconds: seconds, onToggle: () => undefined }));
  const off = draw(false);
  assert.match(off, /<button[^>]*role="switch"[^>]*aria-checked="false"/);
  assert.match(off, /type="button"/);
  assert.match(off, /title="Not stopped at the time limit \(60 s\)\. It runs until it ends, you cancel it, or dbt S2 goes offline\."/);
  assert.match(off, /<span>Keep alive<\/span>/);
  assert.match(draw(true), /aria-checked="true"/);
  assert.match(draw(true, 120), /\(120 s\)/);
  assert.equal(draw(true).includes("disabled"), false);
});
