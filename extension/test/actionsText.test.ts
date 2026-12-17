// Runs as out/test/actionsText.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  EXPLAIN_ROW,
  NEEDS_LIVE,
  NO_FILE,
  THIS_FILE,
  TRACE_ROW,
  actionGroups,
  commandRows,
  locate,
  modelName,
  planCommandRows,
  type ActionGroup,
  type ActionRow,
  type ActionsSnapshot,
} from "../src/actionsText";

const model: ActionsSnapshot = { connection: "live", target: "dev", editor: "model", file: "stg_orders.sql", packagesMissing: false, queriesRunning: 0, mac: false };
const scratch: ActionsSnapshot = { ...model, editor: "scratch", file: "checks.sql" };
const neither: ActionsSnapshot = { ...model, editor: "other", file: "" };

const group = (groups: ActionGroup[], name: "connection" | "file" | "project" | "warehouse" | "help") => groups.find((g) => g.id === `dbtS2.actions.${name}`)!;
const labels = (rows: ActionRow[]) => rows.map((r) => r.label);
const find = (rows: ActionRow[], label: string) => {
  const found = rows.find((r) => r.label === label);
  assert.ok(found, `a row ${label}: ${labels(rows).join(", ")}`);
  return found;
};

test("the view has five groups with stable ids, in the same order for every editor and connection", () => {
  const ids = ["dbtS2.actions.connection", "dbtS2.actions.file", "dbtS2.actions.project", "dbtS2.actions.warehouse", "dbtS2.actions.help"];
  for (const snapshot of [model, scratch, neither, { ...model, connection: "offline" as const }, { ...model, connection: "none" as const }, { ...model, packagesMissing: true }]) {
    assert.deepEqual(actionGroups(snapshot).map((g) => g.id), ids);
  }
});

test("Connection and This file start open, the others closed", () => {
  assert.deepEqual(actionGroups(model).map((g) => g.expanded), [true, true, false, false, false]);
  assert.deepEqual(actionGroups(neither).map((g) => g.expanded), [true, true, false, false, false]);
});

test("a model gets the rows of a model, and its group is named after it", () => {
  const file = group(actionGroups(model), "file");
  assert.equal(file.label, "stg_orders");
  assert.equal(file.description, "model");
  assert.deepEqual(labels(file.rows), [
    "Preview Model",
    "Preview CTE at Cursor",
    "Open Compiled SQL",
    "Show Lineage",
    "Trace Column",
    "Show Column Impact",
    "Explain Model",
    "Check Against Warehouse",
    "Build",
    "Run Model",
    "Test Model",
    "Refactor File",
    "Show Documentation",
    "Copy Model Name",
    "Convert to dbt Model",
  ]);
  assert.equal(modelName("stg_orders.sql"), "stg_orders");
  assert.equal(modelName("Orders.SQL"), "Orders");
});

test("Build opens to the five build commands, closed, and is no command itself", () => {
  const build = find(group(actionGroups(model), "file").rows, "Build");
  assert.equal(build.command, undefined);
  assert.deepEqual(build.children?.map((r) => r.command), ["dbtS2.buildModel", "dbtS2.buildWithUpstream", "dbtS2.buildWithDownstream", "dbtS2.buildWithBoth", "dbtS2.buildWithOptions"]);
  assert.deepEqual(labels(build.children ?? []), ["Build Model", "Build with Upstream", "Build with Downstream", "Build with Both", "Build with Options…"]);
  assert.ok((build.children ?? []).every((r) => r.withFile), "each build is of the model in the editor");
});

test("scratch SQL gets the rows of a scratch file, and its group is named after the file", () => {
  const file = group(actionGroups(scratch), "file");
  assert.equal(file.label, "checks.sql");
  assert.equal(file.description, "scratch SQL");
  assert.deepEqual(labels(file.rows), ["Run Statement at Cursor", "Run Selection or File", "Run Statement on Target…", "Choose Target for This SQL File", "Explain", "Convert to dbt Model"]);
  assert.equal(group(actionGroups({ ...scratch, file: "Untitled-1" }), "file").label, "Untitled-1");
});

test("with neither a model nor scratch SQL the group holds one muted row that runs nothing", () => {
  const file = group(actionGroups(neither), "file");
  assert.equal(file.label, THIS_FILE);
  assert.equal(file.rows.length, 1);
  assert.equal(file.rows[0].label, NO_FILE);
  assert.equal(NO_FILE, "Open a model or a .sql file");
  assert.equal(file.rows[0].muted, true);
  assert.equal(file.rows[0].command, undefined);
  assert.equal(commandRows(actionGroups(neither)).some((r) => r.muted), false);
});

test("a row that needs the warehouse says Go Live offline, and shows its key or nothing while live", () => {
  const live = group(actionGroups(model), "file").rows;
  const offline = group(actionGroups({ ...model, connection: "offline" }), "file").rows;
  assert.deepEqual(["Preview Model", "Preview CTE at Cursor", "Explain Model", "Check Against Warehouse"].map((l) => find(live, l).description), ["Alt+Enter", "Alt+Shift+Enter", "", ""]);
  for (const label of ["Preview Model", "Preview CTE at Cursor", "Explain Model", "Check Against Warehouse"]) assert.equal(find(offline, label).description, NEEDS_LIVE, label);
  // They stay rows, and a click still runs the command, which explains itself.
  for (const label of ["Preview Model", "Check Against Warehouse"]) assert.ok(find(offline, label).command, label);
  for (const label of ["Show Lineage", "Trace Column", "Show Column Impact", "Refactor File", "Run Model", "Convert to dbt Model"]) {
    assert.equal(find(offline, label).description, "", `${label} needs no warehouse`);
  }
  const scratchLive = group(actionGroups(scratch), "file").rows;
  const scratchOffline = group(actionGroups({ ...scratch, connection: "offline" }), "file").rows;
  assert.deepEqual(["Run Statement at Cursor", "Run Selection or File", "Run Statement on Target…", "Explain"].map((l) => find(scratchLive, l).description), ["Alt+Enter", "Shift+Enter", "", ""]);
  for (const label of ["Run Statement at Cursor", "Run Selection or File", "Run Statement on Target…", "Explain"]) assert.equal(find(scratchOffline, label).description, NEEDS_LIVE, label);
  assert.equal(find(scratchOffline, "Choose Target for This SQL File").description, "");
  assert.equal(find(scratchOffline, "Convert to dbt Model").description, "");
});

test("Open Compiled SQL shows its key, Ctrl+' or Cmd+' on a Mac, live or not", () => {
  for (const connection of ["live", "offline", "failed"] as const) {
    assert.equal(find(group(actionGroups({ ...model, connection }), "file").rows, "Open Compiled SQL").description, "Ctrl+'");
    assert.equal(find(group(actionGroups({ ...model, connection, mac: true }), "file").rows, "Open Compiled SQL").description, "Cmd+'");
  }
});

test("every phase of the connection has its label and its way to change it", () => {
  const rows = (connection: ActionsSnapshot["connection"], target = "dev") => {
    const connectionGroup = group(actionGroups({ ...model, connection, target }), "connection");
    return { label: connectionGroup.label, rows: connectionGroup.rows };
  };
  const live = rows("live");
  assert.equal(live.label, "Live on dev");
  assert.deepEqual(labels(live.rows), ["Go Offline", "Choose Target", "Sync Catalog", "Show Statement Log"]);
  assert.equal(rows("live", "").label, "Live", "live before the target is known");
  const offline = rows("offline");
  assert.equal(offline.label, "Offline");
  assert.deepEqual(labels(offline.rows), ["Go Live", "Choose Target", "Sync Catalog", "Show Statement Log"]);
  const connecting = rows("connecting");
  assert.equal(connecting.label, "Connecting…");
  assert.deepEqual(labels(connecting.rows), ["Go Offline", "Choose Target", "Sync Catalog", "Show Statement Log"]);
  assert.equal(connecting.rows[0].icon, "loading~spin");
  assert.equal(connecting.rows[0].command, "dbtS2.goOffline", "a try that hangs can be stopped");
  const failed = rows("failed");
  assert.equal(failed.label, "Go Live failed");
  assert.deepEqual(labels(failed.rows), ["Go Live", "Go Offline", "Choose Target", "Sync Catalog", "Show Statement Log"]);
  assert.equal(failed.rows[0].description, "last try failed");
  const none = rows("none");
  assert.equal(none.label, "Connection", "no server has said how it stands");
  assert.deepEqual(labels(none.rows), ["Go Live", "Choose Target", "Sync Catalog", "Show Statement Log"]);
  assert.deepEqual(live.rows.map((r) => r.command), ["dbtS2.goOffline", "dbtS2.selectTarget", "dbtS2.syncCatalog", "dbtS2.showStatementLog"]);
  assert.equal(offline.rows[0].command, "dbtS2.goLive");
});

test("Sync Catalog needs Go Live unless live; Choose Target names the target or the profile's default", () => {
  const sync = (connection: ActionsSnapshot["connection"]) => find(group(actionGroups({ ...model, connection }), "connection").rows, "Sync Catalog").description;
  assert.equal(sync("live"), "");
  for (const connection of ["offline", "connecting", "failed", "none"] as const) assert.equal(sync(connection), NEEDS_LIVE, connection);
  const target = (snapshot: ActionsSnapshot) => find(group(actionGroups(snapshot), "connection").rows, "Choose Target").description;
  assert.equal(target({ ...model, target: "prod" }), "prod");
  assert.equal(target({ ...model, connection: "offline", target: undefined }), "profile default");
  assert.equal(target({ ...model, target: "" }), "profile default");
});

test("Install Packages is the first row of Project, and only when packages are missing", () => {
  assert.equal(labels(group(actionGroups(model), "project").rows).includes("Install Packages"), false);
  const missing = group(actionGroups({ ...model, packagesMissing: true }), "project").rows;
  assert.equal(missing[0].label, "Install Packages");
  assert.equal(missing[0].command, "dbtS2.installPackages");
  assert.equal(missing[0].description, "packages missing");
  assert.deepEqual(labels(missing.slice(1)), labels(group(actionGroups(model), "project").rows));
  for (const snapshot of [scratch, neither, { ...model, connection: "offline" as const }]) {
    assert.equal(labels(group(actionGroups({ ...snapshot, packagesMissing: true }), "project").rows)[0], "Install Packages");
  }
});

test("Project, Warehouse and Help hold their rows, whatever the editor", () => {
  for (const snapshot of [model, scratch, neither]) {
    const groups = actionGroups(snapshot);
    assert.deepEqual(labels(group(groups, "project").rows), [
      "Build Project",
      "Run All Modified",
      "Show Runs",
      "Add Missing Sources",
      "Show Rules",
      "Create dbt_s2.yml",
      "Show Coverage Report",
      "Show Chunk Plan",
      "Generate dbt Docs",
      "Open dbt Docs",
      "Clean Project",
    ]);
    assert.deepEqual(labels(group(groups, "warehouse").rows), ["Running Queries", "Cancel Running Query", "Show Bookmarks", "Bookmark Query", "Clean Up Warehouse", "Forget Warehouse Columns"]);
    assert.deepEqual(labels(group(groups, "help").rows), ["Get Started", "Show Log", "Reindex Project", "Restart Server", "Download Server and SingleStore Driver"]);
  }
  assert.equal(group(actionGroups(model), "project").label, "Project");
  assert.equal(group(actionGroups(model), "warehouse").label, "Warehouse");
  assert.equal(group(actionGroups(model), "help").label, "Help and server");
});

test("Cancel Running Query stops the open query, so the count of all that run is not on it", () => {
  const cancel = (queriesRunning: number) => find(group(actionGroups({ ...model, queriesRunning }), "warehouse").rows, "Cancel Running Query");
  // It acts on the one query the panel shows: the row above it says how many run.
  assert.equal(cancel(0).description, "");
  assert.equal(cancel(3).description, "");
  assert.equal(cancel(2).command, "dbtS2.cancelQuery");
  assert.equal(cancel(1).tooltip, "Stops the statement of the query the Results panel shows, on the warehouse.");
});

test("Running Queries is the first row of Warehouse; it says how many run, and nothing when none does", () => {
  const rows = (queriesRunning: number, connection: ActionsSnapshot["connection"] = "live") => group(actionGroups({ ...model, connection, queriesRunning }), "warehouse").rows;
  const queries = (queriesRunning: number) => rows(queriesRunning)[0];
  assert.equal(queries(0).label, "Running Queries");
  assert.equal(queries(0).command, "dbtS2.showQueries");
  assert.equal(queries(0).id, "warehouse.queries");
  assert.equal(queries(0).description, "");
  assert.equal(queries(1).description, "1 running");
  assert.equal(queries(4).description, "4 running");
  assert.equal(queries(2).icon, "pulse");
  assert.match(queries(0).tooltip, /^Lists the queries of the Results panel and shows the one you pick\.$/);
  // It lists what has ended as well, and a query can run offline: it does not need the warehouse.
  assert.equal(rows(0, "offline")[0].description, "");
  assert.equal(rows(3, "offline")[0].description, "3 running");
  assert.equal(queries(0).withFile, undefined, "it does not act on the file");
  assert.equal(rows(2)[1].label, "Cancel Running Query", "Cancel follows it");
});

test("no row of Project, Warehouse or Help claims a warehouse the command does not need", () => {
  for (const connection of ["live", "offline", "failed"] as const) {
    const groups = actionGroups({ ...model, connection });
    for (const name of ["project", "warehouse", "help"] as const) {
      for (const each of group(groups, name).rows) assert.notEqual(each.description, NEEDS_LIVE, each.label);
    }
  }
});

test("every row says what it is: an id of its own, a codicon, one plain sentence, and a command with a click", () => {
  const snapshots: ActionsSnapshot[] = [model, scratch, neither, { ...model, connection: "failed", packagesMissing: true, queriesRunning: 2 }, { ...scratch, connection: "connecting" }];
  for (const snapshot of snapshots) {
    const groups = actionGroups(snapshot);
    const ids: string[] = groups.map((g) => g.id);
    const each = (rows: ActionRow[]) => {
      for (const r of rows) {
        ids.push(r.id);
        assert.match(r.icon, /^[a-z0-9]+(-[a-z0-9]+)*(~spin)?$/, `${r.label}: a codicon name`);
        assert.ok(r.label.length > 0 && r.label.length <= 40, `${r.label}: a short label`);
        assert.doesNotMatch(r.description, /\n/, r.label);
        assert.ok(r.description.length <= 20, `${r.label}: ${r.description} fits beside the label`);
        assert.match(r.tooltip, /^[^\n`*_]+\.$/, `${r.label}: one plain sentence, no markup: ${r.tooltip}`);
        assert.doesNotMatch(r.tooltip, /\.\s/, `${r.label}: one sentence: ${r.tooltip}`);
        assert.ok(!r.withFile || r.command, `${r.label}: a URI for no command`);
        each(r.children ?? []);
      }
    };
    for (const g of groups) {
      assert.ok(g.rows.length > 0, g.id);
      each(g.rows);
    }
    assert.equal(new Set(ids).size, ids.length, `an id repeats: ${ids.join(", ")}`);
  }
});

test("the rows that act on a file are given its URI, and those that read the cursor are not", () => {
  const acts = commandRows(actionGroups(model)).filter((r) => r.withFile).map((r) => r.command);
  assert.deepEqual(acts, [
    "dbtS2.previewModel",
    "dbtS2.openCompiledSql",
    "dbtS2.explain",
    "dbtS2.buildModel",
    "dbtS2.buildWithUpstream",
    "dbtS2.buildWithDownstream",
    "dbtS2.buildWithBoth",
    "dbtS2.buildWithOptions",
    "dbtS2.runModel",
    "dbtS2.testModel",
    "dbtS2.refactorFile",
    "dbtS2.copyModelName",
    "dbtS2.convertToModel",
    "dbtS2.showChunkPlan",
  ]);
  const reads = ["dbtS2.previewCteAtCursor", "dbtS2.showLineage", "dbtS2.traceColumn", "dbtS2.showColumnImpact", "dbtS2.checkModel", "dbtS2.showDocs"];
  const commands = commandRows(actionGroups(model));
  for (const command of reads) assert.equal(commands.find((r) => r.command === command)?.withFile, undefined, command);
  const scratchActs = commandRows(actionGroups(scratch)).filter((r) => r.withFile).map((r) => r.command);
  assert.deepEqual(scratchActs.slice(0, 5), ["dbtS2.runScratch", "dbtS2.runScratchFile", "dbtS2.runScratchOnTarget", "dbtS2.chooseRunTarget", "dbtS2.explain"]);
});

const TRACE_HELD = "paid_amount · customer_orders";
const held = (more: Record<string, string>): Pick<ActionsSnapshot, "held"> => ({ held: more });

test("Trace Column says which column is traced while a trace is held, and runs its command in a model", () => {
  const rows = group(actionGroups({ ...model, ...held({ [TRACE_ROW]: TRACE_HELD }) }), "file").rows;
  const trace = find(rows, "Trace Column");
  assert.equal(trace.id, TRACE_ROW);
  assert.equal(trace.description, TRACE_HELD);
  assert.equal(trace.command, "dbtS2.traceColumn");
  assert.equal(find(group(actionGroups(model), "file").rows, "Trace Column").description, "");
  assert.equal(find(group(actionGroups({ ...model, ...held({ [TRACE_ROW]: "" }) }), "file").rows, "Trace Column").description, "", "held, with nothing to say");
  assert.doesNotMatch(trace.tooltip, /view/i, "no view of its own is left to name");
});

test("Explain Model says what was explained while a plan is held and live, and needs Go Live when it is not", () => {
  const plan = held({ [EXPLAIN_ROW]: "customer_orders.paid" });
  const live = find(group(actionGroups({ ...model, ...plan }), "file").rows, "Explain Model");
  assert.equal(live.description, "customer_orders.paid");
  assert.equal(live.command, "dbtS2.explain");
  assert.equal(live.withFile, true);
  const offline = find(group(actionGroups({ ...model, ...plan, connection: "offline" }), "file").rows, "Explain Model");
  assert.equal(offline.description, NEEDS_LIVE, "what a click will not do comes first");
  const scratchRow = find(group(actionGroups({ ...scratch, ...plan }), "file").rows, "Explain");
  assert.equal(scratchRow.description, "customer_orders.paid");
  assert.equal(scratchRow.command, "dbtS2.explain");
});

test("with neither a model nor scratch SQL, a held trace and a held plan keep their rows below the hint, and click to open only", () => {
  const rows = group(actionGroups({ ...neither, ...held({ [TRACE_ROW]: TRACE_HELD, [EXPLAIN_ROW]: "customer_orders" }) }), "file").rows;
  assert.deepEqual(labels(rows), [NO_FILE, "Trace Column", "Explain"]);
  assert.equal(rows[0].muted, true);
  assert.deepEqual(rows.slice(1).map((r) => r.id), [TRACE_ROW, EXPLAIN_ROW]);
  assert.deepEqual(rows.slice(1).map((r) => r.description), [TRACE_HELD, "customer_orders"]);
  // A click would trace the cursor of an editor that holds no column, which drops what is held; it opens and closes the row only.
  assert.deepEqual(rows.slice(1).map((r) => r.command), [undefined, undefined]);
  assert.deepEqual(labels(group(actionGroups({ ...neither, ...held({ [TRACE_ROW]: "" }) }), "file").rows), [NO_FILE, "Trace Column"]);
  assert.deepEqual(labels(group(actionGroups({ ...neither, ...held({ [EXPLAIN_ROW]: "" }) }), "file").rows), [NO_FILE, "Explain"]);
  assert.deepEqual(labels(group(actionGroups({ ...neither, ...held({}) }), "file").rows), [NO_FILE], "nothing held: the one muted row");
});

test("a scratch file lists a held trace before its Explain row, and nothing is added when none is held", () => {
  const before = labels(group(actionGroups(scratch), "file").rows);
  const rows = group(actionGroups({ ...scratch, ...held({ [TRACE_ROW]: TRACE_HELD }) }), "file").rows;
  assert.deepEqual(labels(rows), ["Run Statement at Cursor", "Run Selection or File", "Run Statement on Target…", "Choose Target for This SQL File", "Trace Column", "Explain", "Convert to dbt Model"]);
  assert.equal(find(rows, "Trace Column").command, undefined, "the command reads a model's column");
  assert.deepEqual(labels(group(actionGroups({ ...scratch, ...held({ [EXPLAIN_ROW]: "x" }) }), "file").rows), before, "its own Explain row holds the plan");
});

test("a held trace or plan changes no group but This file, and in it only the two rows that hold them", () => {
  const plain = actionGroups(model);
  const withHeld = actionGroups({ ...model, ...held({ [TRACE_ROW]: TRACE_HELD, [EXPLAIN_ROW]: "customer_orders" }) });
  for (const name of ["connection", "project", "warehouse", "help"] as const) assert.deepEqual(group(withHeld, name), group(plain, name), name);
  const same = (rows: ActionRow[]) => rows.filter((r) => r.id !== TRACE_ROW && r.id !== EXPLAIN_ROW);
  assert.deepEqual(same(group(withHeld, "file").rows), same(group(plain, "file").rows));
});

test("every row that holds a result says what it is: an id of its own, a codicon, one plain sentence", () => {
  const all = { ...held({ [TRACE_ROW]: TRACE_HELD, [EXPLAIN_ROW]: "customer_orders.paid" }) };
  for (const snapshot of [{ ...model, ...all }, { ...scratch, ...all }, { ...neither, ...all }]) {
    const ids: string[] = [];
    for (const g of actionGroups(snapshot)) {
      ids.push(g.id);
      for (const r of g.rows) {
        ids.push(r.id, ...(r.children ?? []).map((c) => c.id));
        assert.match(r.tooltip, /^[^\n`*_]+\.$/, `${r.label}: ${r.tooltip}`);
        assert.doesNotMatch(r.tooltip, /\.\s/, r.label);
      }
    }
    assert.equal(new Set(ids).size, ids.length, `an id repeats: ${ids.join(", ")}`);
  }
});

test("the plan's three commands are rows of the pure text: label, icon, command and one sentence each, with ids the groups do not use", () => {
  const rows = planCommandRows();
  assert.deepEqual(labels(rows), ["Show Query Plan Diagram", "Profile", "Open Raw Plan"]);
  assert.deepEqual(rows.map((r) => r.command), ["dbtS2.showPlanDiagram", "dbtS2.profile", "dbtS2.openRawPlan"]);
  assert.deepEqual(rows.map((r) => r.icon), ["type-hierarchy", "dashboard", "json"]);
  for (const r of rows) {
    assert.match(r.tooltip, /^[^\n`*_]+\.$/, r.label);
    assert.doesNotMatch(r.tooltip, /\.\s/, r.label);
    assert.equal(r.withFile, undefined, `${r.label} acts on the plan, not on a file`);
    assert.equal(r.muted, undefined, r.label);
  }
  const used = new Set(actionGroups({ ...model, ...held({ [TRACE_ROW]: "", [EXPLAIN_ROW]: "" }) }).flatMap((g) => [g.id, ...g.rows.flatMap((r) => [r.id, ...(r.children ?? []).map((c) => c.id)])]));
  for (const r of rows) assert.equal(used.has(r.id), false, `${r.id} is also the id of a row of the groups`);
  assert.equal(new Set(rows.map((r) => r.id)).size, 3);
  assert.equal(commandRows(actionGroups(model)).some((r) => rows.some((p) => p.command === r.command)), false, "the groups do not list them: the plan's branch does");
});

test("locate finds a group, a row with its group, and a nested row with the rows above it", () => {
  const groups = actionGroups(model);
  assert.equal(locate(groups, "dbtS2.actions.file")?.group.id, "dbtS2.actions.file");
  assert.deepEqual(locate(groups, "dbtS2.actions.file")?.trail, []);
  const trace = locate(groups, TRACE_ROW);
  assert.equal(trace?.group.id, "dbtS2.actions.file");
  assert.deepEqual(trace?.trail.map((r) => r.id), [TRACE_ROW]);
  const nested = locate(groups, "file.build.upstream");
  assert.equal(nested?.group.id, "dbtS2.actions.file");
  assert.deepEqual(nested?.trail.map((r) => r.id), ["file.build", "file.build.upstream"]);
  assert.equal(locate(groups, "no.such.row"), undefined);
  assert.equal(locate(actionGroups(neither), TRACE_ROW), undefined, "a model's row is not listed for another editor");
  assert.equal(locate(actionGroups({ ...neither, ...held({ [TRACE_ROW]: "" }) }), TRACE_ROW)?.group.id, "dbtS2.actions.file", "unless it holds something");
});
