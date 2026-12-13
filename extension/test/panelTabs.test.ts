import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { PANEL_VIEW_KEYS, PanelTabs } from "../src/panelTabs";

// Runs as out/test/panelTabs.test.mjs.
const PACKAGE_JSON = fileURLToPath(new URL("../../package.json", import.meta.url));

/** The tabs with a `setContext` that writes down what it was asked, after `delayMs`. */
function recorded(delayMs = 0) {
  const calls: string[] = [];
  const tabs = new PanelTabs(async (key, value) => {
    if (delayMs > 0) await new Promise((resolve) => setTimeout(resolve, delayMs));
    calls.push(`${key}=${value}`);
  });
  return { calls, tabs };
}

test("the views are offered together, and only when that changes", async () => {
  const { calls, tabs } = recorded();
  await tabs.offer(true);
  await tabs.offer(true);
  assert.deepEqual(calls, ["dbtS2.lineageView=true", "dbtS2.resultsView=true", "dbtS2.modifiedView=true", "dbtS2.docsView=true"]);
  await tabs.offer(false);
  assert.deepEqual(calls.slice(4), ["dbtS2.lineageView=false", "dbtS2.resultsView=false", "dbtS2.modifiedView=false", "dbtS2.docsView=false"]);
});

test("the first view to open offers the others again; a view that is open is never taken away", async () => {
  const { calls, tabs } = recorded();
  await tabs.offer(true);
  calls.length = 0;
  await tabs.viewOpened("results");
  assert.deepEqual(calls, [
    "dbtS2.lineageView=false",
    "dbtS2.lineageView=true",
    "dbtS2.modifiedView=false",
    "dbtS2.modifiedView=true",
    "dbtS2.docsView=false",
    "dbtS2.docsView=true",
  ]);
  calls.length = 0;
  await tabs.viewOpened("lineage");
  assert.deepEqual(calls, ["dbtS2.modifiedView=false", "dbtS2.modifiedView=true", "dbtS2.docsView=false", "dbtS2.docsView=true"], "Results is open: offering it again would close it");
  calls.length = 0;
  await tabs.viewOpened("modified");
  assert.deepEqual(calls, ["dbtS2.docsView=false", "dbtS2.docsView=true"], "the other three are open, but the Documentation tab is not");
  calls.length = 0;
  await tabs.viewOpened("docs");
  assert.deepEqual(calls, [], "all four are open");
});

test("Lineage opening first offers Results, Modified and Documentation again", async () => {
  const { calls, tabs } = recorded();
  await tabs.offer(true);
  calls.length = 0;
  await tabs.viewOpened("lineage");
  assert.deepEqual(calls, [
    "dbtS2.resultsView=false",
    "dbtS2.resultsView=true",
    "dbtS2.modifiedView=false",
    "dbtS2.modifiedView=true",
    "dbtS2.docsView=false",
    "dbtS2.docsView=true",
  ]);
});

test("the Documentation tab opening first offers the three others again", async () => {
  const { calls, tabs } = recorded();
  await tabs.offer(true);
  calls.length = 0;
  await tabs.viewOpened("docs");
  assert.deepEqual(calls, [
    "dbtS2.lineageView=false",
    "dbtS2.lineageView=true",
    "dbtS2.resultsView=false",
    "dbtS2.resultsView=true",
    "dbtS2.modifiedView=false",
    "dbtS2.modifiedView=true",
  ]);
});

test("a view that closed counts as not open", async () => {
  const { calls, tabs } = recorded();
  await tabs.offer(true);
  await tabs.viewOpened("results");
  await tabs.viewOpened("lineage");
  await tabs.viewOpened("modified");
  await tabs.viewOpened("docs");
  tabs.viewClosed("lineage");
  tabs.viewClosed("results");
  tabs.viewClosed("modified");
  calls.length = 0;
  await tabs.viewOpened("modified");
  assert.deepEqual(calls, ["dbtS2.lineageView=false", "dbtS2.lineageView=true", "dbtS2.resultsView=false", "dbtS2.resultsView=true"], "Documentation is still open: it is left alone");
});

test("the last project going wins over a view that just opened", async () => {
  const { calls, tabs } = recorded(2);
  await tabs.offer(true);
  const opened = tabs.viewOpened("results");
  const gone = tabs.offer(false);
  await Promise.all([opened, gone]);
  assert.deepEqual(calls.slice(-5), ["dbtS2.docsView=true", "dbtS2.lineageView=false", "dbtS2.resultsView=false", "dbtS2.modifiedView=false", "dbtS2.docsView=false"]);
  calls.length = 0;
  await tabs.viewOpened("lineage");
  assert.deepEqual(calls, [], "nothing is offered without a project");
});

test("settled waits until VS Code has been told everything asked so far", async () => {
  const { calls, tabs } = recorded(5);
  void tabs.offer(true);
  void tabs.viewOpened("results");
  await tabs.settled();
  assert.deepEqual(calls, [
    "dbtS2.lineageView=true",
    "dbtS2.resultsView=true",
    "dbtS2.modifiedView=true",
    "dbtS2.docsView=true",
    "dbtS2.lineageView=false",
    "dbtS2.lineageView=true",
    "dbtS2.modifiedView=false",
    "dbtS2.modifiedView=true",
    "dbtS2.docsView=false",
    "dbtS2.docsView=true",
  ]);
});

test("the keys are the ones the views of package.json wait for", () => {
  const manifest = JSON.parse(fs.readFileSync(PACKAGE_JSON, "utf8")) as { contributes: { views: Record<string, { id: string; when?: string }[]> } };
  const whens = new Map(Object.values(manifest.contributes.views).flat().map((view) => [view.id, view.when]));
  assert.equal(whens.get("dbtS2.lineage"), PANEL_VIEW_KEYS.lineage);
  assert.equal(whens.get("dbtS2.results"), PANEL_VIEW_KEYS.results);
  assert.equal(whens.get("dbtS2.modified"), PANEL_VIEW_KEYS.modified);
  assert.equal(whens.get("dbtS2.docs"), PANEL_VIEW_KEYS.docs);
});
