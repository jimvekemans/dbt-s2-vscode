// The Actions tree of the side bar: the rows it shows for the active editor and the connection, in words. No `vscode` import: unit-tested.
// Two rows, Trace Column and Explain, open to rows of a branch (the trace, the plan); what the branches say is theirs, what the rows say is here.

import type { ConnectionPhase } from "./generated/ConnectionPhase";

/** What the rows depend on, as the view reads it from the editor and the project's server. */
export interface ActionsSnapshot {
  /** Where live mode stands; `none` when no server has said (none runs yet, or no project is in sight). */
  connection: ConnectionPhase | "none";
  /** The target of the project: the setting, else the one the profile resolves to; undefined until known. */
  target: string | undefined;
  /** The active editor: a file of a project, scratch SQL, or neither. */
  editor: "model" | "scratch" | "other";
  /** The name of its file as the tab shows it (`stg_orders.sql`, `Untitled-1`); empty when `editor` is `other`. */
  file: string;
  packagesMissing: boolean;
  queriesRunning: number;
  /** Where the keys read `Cmd` for `Ctrl`. */
  mac: boolean;
  /**
   * What each branch of the tree holds, by the id of the row it hangs under: what that row says beside its label,
   * empty when it says nothing. A branch that holds nothing has no key. A row that holds something is listed
   * whatever the editor is, so that the result does not vanish when the user goes to another file.
   */
  held?: Readonly<Record<string, string>>;
}

export interface ActionRow {
  /** Stable and unique in the tree: VS Code keeps what the user opened or closed by it. */
  id: string;
  label: string;
  /** The key, the state or the target; empty when the row has none. */
  description: string;
  /** A codicon name without `$()`; the command's own icon when it has one. */
  icon: string;
  /** One plain sentence on what the row does. */
  tooltip: string;
  /** What a click runs; none for a row that only says something. */
  command?: string;
  /** The command takes the active document's URI, as the menus pass it. */
  withFile?: boolean;
  /** Shown dimmed: it says something and does nothing. */
  muted?: boolean;
  /** A row that opens to more rows. */
  children?: ActionRow[];
}

export interface ActionGroup {
  /** Stable, whatever the label says. */
  id: string;
  label: string;
  description: string;
  /** Open when the view first shows it; what the user does with it afterwards is kept. */
  expanded: boolean;
  rows: ActionRow[];
}

/** Where a row stands in the groups: its group, and the rows from the top of the group down to it (none for the group itself). */
export interface Located {
  group: ActionGroup;
  trail: ActionRow[];
}

export const NEEDS_LIVE = "needs Go Live";
export const NO_FILE = "Open a model or a .sql file";
export const THIS_FILE = "This file";
export const PROFILE_DEFAULT = "profile default";
/** The rows that open to a branch: the ids the branches hang under. */
export const TRACE_ROW = "file.trace";
export const EXPLAIN_ROW = "file.explain";

/** The keys of package.json, as the rows show them. */
const KEY = { preview: "Alt+Enter", previewCte: "Alt+Shift+Enter", runFile: "Shift+Enter" } as const;

/** `Ctrl+'`, which reads `Cmd+'` on a Mac. */
const compiledKey = (mac: boolean) => `${mac ? "Cmd" : "Ctrl"}+'`;

interface Details {
  description?: string;
  command?: string;
  withFile?: boolean;
  children?: ActionRow[];
}

function row(id: string, label: string, icon: string, tooltip: string, details: Details = {}): ActionRow {
  const { description = "", ...rest } = details;
  return { id, label, description, icon, tooltip, ...rest };
}

/** A row that runs a command; `withFile` gives it the URI of the active document. */
function action(id: string, label: string, icon: string, command: string, tooltip: string, details: Omit<Details, "command"> = {}): ActionRow {
  return row(id, label, icon, tooltip, { ...details, command });
}

/** What a row that needs the warehouse says: its key while live, else why a click will not do. */
function whileLive(snapshot: ActionsSnapshot, key = ""): string {
  return snapshot.connection === "live" ? key : NEEDS_LIVE;
}

function connectionLabel(snapshot: ActionsSnapshot): string {
  switch (snapshot.connection) {
    case "live":
      return snapshot.target ? `Live on ${snapshot.target}` : "Live";
    case "connecting":
      return "Connecting…";
    case "failed":
      return "Go Live failed";
    case "offline":
      return "Offline";
    case "none":
      return "Connection";
  }
}

const goLive = (description = ""): ActionRow =>
  action("connection.goLive", "Go Live", "plug", "dbtS2.goLive", "Switches live mode on, after asking where it connects.", { description });
const goOffline = (icon = "debug-disconnect", description = ""): ActionRow =>
  action("connection.goOffline", "Go Offline", icon, "dbtS2.goOffline", "Switches live mode off: no warehouse connection is used.", { description });

function connectionGroup(snapshot: ActionsSnapshot): ActionGroup {
  const rows: ActionRow[] = [];
  switch (snapshot.connection) {
    case "live":
      rows.push(goOffline());
      break;
    case "connecting":
      rows.push(goOffline("loading~spin", "stops connecting"));
      break;
    case "failed":
      rows.push(goLive("last try failed"), goOffline());
      break;
    case "offline":
    case "none":
      rows.push(goLive());
      break;
  }
  rows.push(
    action("connection.target", "Choose Target", "target", "dbtS2.selectTarget", "Picks the target of profiles.yml to compile with.", { description: snapshot.target || PROFILE_DEFAULT }),
    action("connection.sync", "Sync Catalog", "cloud-download", "dbtS2.syncCatalog", "Reads the real columns of the sources.", { description: whileLive(snapshot) }),
    action("connection.log", "Show Statement Log", "list-flat", "dbtS2.showStatementLog", "Opens everything dbt S2 sent to the warehouse, as SQL."),
  );
  return { id: "dbtS2.actions.connection", label: connectionLabel(snapshot), description: "", expanded: true, rows };
}

const RUN_MODEL = "Run your dbt on the model, as the name says.";

/** `stg_orders.sql` is the model `stg_orders`. */
export function modelName(file: string): string {
  return file.replace(/\.sql$/i, "");
}

const convertRow = (): ActionRow =>
  action("file.convert", "Convert to dbt Model", "new-file", "dbtS2.convertToModel", "Writes hand-written tables as ref() and source(), proven first; scratch SQL becomes a new model.", { withFile: true });

/** `run`: the row runs its command; `keep`: it only holds what an earlier run found, for an editor the command would not suit. */
type RowMode = "run" | "keep";

/** Trace Column; while a trace is held it says which column. */
function traceRow(snapshot: ActionsSnapshot, mode: RowMode): ActionRow {
  const description = snapshot.held?.[TRACE_ROW] ?? "";
  if (mode === "keep") return row(TRACE_ROW, "Trace Column", "list-tree", "The last trace; open a model to trace another column.", { description });
  return action(TRACE_ROW, "Trace Column", "list-tree", "dbtS2.traceColumn", "Walks the column under the cursor up to its sources and down to its uses, listed under this row.", { description });
}

/** Explain; while a plan is held and the warehouse is live it says what was explained. */
function explainRow(snapshot: ActionsSnapshot, label: string, mode: RowMode): ActionRow {
  const held = snapshot.held?.[EXPLAIN_ROW];
  if (mode === "keep") return row(EXPLAIN_ROW, label, "type-hierarchy-sub", "The last plan; open a model or a scratch SQL file to explain another.", { description: held ?? "" });
  return action(EXPLAIN_ROW, label, "type-hierarchy-sub", "dbtS2.explain", "Draws SingleStore's plan and lists its steps under this row.", { description: whileLive(snapshot, held), withFile: true });
}

/** The trace row of an editor that has none of its own, while a trace is held. */
const heldTrace = (snapshot: ActionsSnapshot): ActionRow[] => (snapshot.held?.[TRACE_ROW] === undefined ? [] : [traceRow(snapshot, "keep")]);

/** The plan row of an editor that has none of its own, while a plan is held. */
const heldPlan = (snapshot: ActionsSnapshot): ActionRow[] => (snapshot.held?.[EXPLAIN_ROW] === undefined ? [] : [explainRow(snapshot, "Explain", "keep")]);

/** The three commands the plan's branch draws under the Explain row, before the outline, while a plan is held. */
export function planCommandRows(): ActionRow[] {
  return [
    action("file.explain.diagram", "Show Query Plan Diagram", "type-hierarchy", "dbtS2.showPlanDiagram", "Brings the diagram tab of the plan back."),
    action("file.explain.profile", "Profile", "dashboard", "dbtS2.profile", "Runs the query once, after asking, and adds the rows and times to the plan."),
    action("file.explain.raw", "Open Raw Plan", "json", "dbtS2.openRawPlan", "Shows SingleStore's own plan."),
  ];
}

function modelRows(snapshot: ActionsSnapshot): ActionRow[] {
  return [
    action("file.preview", "Preview Model", "table", "dbtS2.previewModel", "The first rows of the model.", { description: whileLive(snapshot, KEY.preview), withFile: true }),
    action("file.previewCte", "Preview CTE at Cursor", "layers", "dbtS2.previewCteAtCursor", "The first rows of the CTE the cursor is in.", { description: whileLive(snapshot, KEY.previewCte) }),
    action("file.compiled", "Open Compiled SQL", "file-code", "dbtS2.openCompiledSql", "Shows what the model compiles to, beside it.", { description: compiledKey(snapshot.mac), withFile: true }),
    action("file.lineage", "Show Lineage", "type-hierarchy", "dbtS2.showLineage", "Opens the Lineage tab of the panel on the active model."),
    traceRow(snapshot, "run"),
    action("file.impact", "Show Column Impact", "references", "dbtS2.showColumnImpact", "Writes the report of everything downstream of a column."),
    explainRow(snapshot, "Explain Model", "run"),
    action("file.check", "Check Against Warehouse", "check", "dbtS2.checkModel", "Asks SingleStore whether it accepts the model's SQL.", { description: whileLive(snapshot) }),
    row("file.build", "Build", "tools", "Builds the model with dbt: alone, with what feeds it, with what it feeds, or with what you tick.", {
      children: [
        action("file.build.model", "Build Model", "play", "dbtS2.buildModel", RUN_MODEL, { withFile: true }),
        action("file.build.upstream", "Build with Upstream", "run-above", "dbtS2.buildWithUpstream", RUN_MODEL, { withFile: true }),
        action("file.build.downstream", "Build with Downstream", "run-below", "dbtS2.buildWithDownstream", RUN_MODEL, { withFile: true }),
        action("file.build.both", "Build with Both", "run-all", "dbtS2.buildWithBoth", RUN_MODEL, { withFile: true }),
        action("file.build.options", "Build with Options…", "checklist", "dbtS2.buildWithOptions", "Builds the model with what you tick: upstream, downstream, a full refresh.", { withFile: true }),
      ],
    }),
    action("file.run", "Run Model", "play-circle", "dbtS2.runModel", RUN_MODEL, { withFile: true }),
    action("file.test", "Test Model", "beaker", "dbtS2.testModel", RUN_MODEL, { withFile: true }),
    action("file.refactor", "Refactor File", "wand", "dbtS2.refactorFile", "Writes the model in the house style, proven first.", { withFile: true }),
    action("file.docs", "Show Documentation", "book", "dbtS2.showDocs", "Opens the Documentation tab of the panel on the model in the editor."),
    action("file.copyName", "Copy Model Name", "copy", "dbtS2.copyModelName", "Puts the name ref() takes on the clipboard.", { withFile: true }),
    convertRow(),
  ];
}

function scratchRows(snapshot: ActionsSnapshot): ActionRow[] {
  return [
    action("file.runStatement", "Run Statement at Cursor", "play", "dbtS2.runScratch", "Runs the statement in a scratch SQL file.", { description: whileLive(snapshot, KEY.preview), withFile: true }),
    action("file.runFile", "Run Selection or File", "run-all", "dbtS2.runScratchFile", "Runs the selection, or the whole file, one statement after another.", { description: whileLive(snapshot, KEY.runFile), withFile: true }),
    action("file.runOnTarget", "Run Statement on Target…", "database", "dbtS2.runScratchOnTarget", "Asks for a target, then runs the statement on it.", { description: whileLive(snapshot), withFile: true }),
    action("file.runTarget", "Choose Target for This SQL File", "target", "dbtS2.chooseRunTarget", "Picks the target a scratch file runs on.", { withFile: true }),
    ...heldTrace(snapshot),
    explainRow(snapshot, "Explain", "run"),
    convertRow(),
  ];
}

const noFileRow = (): ActionRow => ({ ...row("file.none", NO_FILE, "info", "A model of the project or a scratch SQL file has its own actions here."), muted: true });

/** The file in the editor: what can be done to a model, to scratch SQL, or a hint to open one. */
function fileGroup(snapshot: ActionsSnapshot): ActionGroup {
  const id = "dbtS2.actions.file";
  switch (snapshot.editor) {
    case "model":
      return { id, label: modelName(snapshot.file), description: "model", expanded: true, rows: modelRows(snapshot) };
    case "scratch":
      return { id, label: snapshot.file, description: "scratch SQL", expanded: true, rows: scratchRows(snapshot) };
    case "other":
      return { id, label: THIS_FILE, description: "", expanded: true, rows: [noFileRow(), ...heldTrace(snapshot), ...heldPlan(snapshot)] };
  }
}

function projectGroup(snapshot: ActionsSnapshot): ActionGroup {
  const rows: ActionRow[] = [];
  if (snapshot.packagesMissing) {
    rows.push(action("project.packages", "Install Packages", "package", "dbtS2.installPackages", "Installs the packages the project declares, as dbt deps does.", { description: "packages missing" }));
  }
  rows.push(
    action("project.build", "Build Project", "rocket", "dbtS2.buildProject", "dbt build of the whole project, after asking."),
    action("project.modified", "Run All Modified", "git-compare", "dbtS2.runAllModified", "Runs the buildable rows of the Modified tab with its mode and verb."),
    action("project.runs", "Show Runs", "history", "dbtS2.showRuns", "The last 20 runs, with Run Again."),
    action("project.sources", "Add Missing Sources", "add", "dbtS2.addMissingSources", "Opens the Sources tab: the sources and hand-written tables no YAML declares, and the YAML that declares the ones you tick."),
    action("project.rules", "Show Rules", "law", "dbtS2.showRules", "Every rule with its state and the place that named it, the values, the packs and the problems."),
    action("project.file", "Create dbt_s2.yml", "gear", "dbtS2.createProjectFile", "Writes the project file with everything as it is in force now."),
    action("project.coverage", "Show Coverage Report", "graph", "dbtS2.showCoverage", "The report of how well the project's columns were traced."),
    action("project.chunks", "Show Chunk Plan", "split-horizontal", "dbtS2.showChunkPlan", "What each chunk of a chunked rebuild reads.", { withFile: true }),
    action("project.docsGenerate", "Generate dbt Docs", "notebook", "dbtS2.generateDocs", "dbt docs generate."),
    action("project.docsOpen", "Open dbt Docs", "globe", "dbtS2.openDocs", "Starts dbt docs serve on this machine and shows dbt's site in an editor tab."),
    action("project.clean", "Clean Project", "clear-all", "dbtS2.cleanProject", "dbt clean, after a question that names the folders."),
  );
  return { id: "dbtS2.actions.project", label: "Project", description: "", expanded: false, rows };
}

function warehouseGroup(snapshot: ActionsSnapshot): ActionGroup {
  const running = snapshot.queriesRunning > 0 ? `${snapshot.queriesRunning} running` : "";
  const rows = [
    action("warehouse.queries", "Running Queries", "pulse", "dbtS2.showQueries", "Lists the queries of the Results panel and shows the one you pick.", { description: running }),
    action("warehouse.cancel", "Cancel Running Query", "stop-circle", "dbtS2.cancelQuery", "Stops the statement of the query the Results panel shows, on the warehouse."),
    action("warehouse.bookmarks", "Show Bookmarks", "list-unordered", "dbtS2.showBookmarks", "Lists the bookmarked queries of the project: Open, Copy SQL, Rename, Delete."),
    action("warehouse.bookmark", "Bookmark Query", "bookmark", "dbtS2.bookmarkQuery", "Keeps the statement the Results panel shows, under a name."),
    action("warehouse.cleanUp", "Clean Up Warehouse", "trash", "dbtS2.cleanUpWarehouse", "Runs the project's cleanup macro with dbt, after asking: it drops the tables and views you built and keeps those of the grace period."),
    action("warehouse.forget", "Forget Warehouse Columns", "discard", "dbtS2.forgetWarehouseColumns", "Removes the columns that sync kept."),
  ];
  return { id: "dbtS2.actions.warehouse", label: "Warehouse", description: "", expanded: false, rows };
}

function helpGroup(): ActionGroup {
  const rows = [
    action("help.start", "Get Started", "mortar-board", "dbtS2.openGettingStarted", "Opens the getting-started tour."),
    action("help.log", "Show Log", "output", "dbtS2.showLog", "Opens the output channel."),
    action("help.reindex", "Reindex Project", "refresh", "dbtS2.reindex", "Reads the project again in full."),
    action("help.restart", "Restart Server", "debug-restart", "dbtS2.restartServer", "Restarts the language server of the project."),
    action("help.download", "Download Server and SingleStore Driver", "cloud-download", "dbtS2.downloadBinaries", "Downloads the dbt S2 server and the SingleStore driver, at any time."),
  ];
  return { id: "dbtS2.actions.help", label: "Help and server", description: "", expanded: false, rows };
}

/** The groups of the view, in the order they are shown. */
export function actionGroups(snapshot: ActionsSnapshot): ActionGroup[] {
  return [connectionGroup(snapshot), fileGroup(snapshot), projectGroup(snapshot), warehouseGroup(snapshot), helpGroup()];
}

/** The group of an id, or the row of it with its group and the rows above it; undefined when the tree has none. */
export function locate(groups: readonly ActionGroup[], id: string): Located | undefined {
  for (const group of groups) {
    if (group.id === id) return { group, trail: [] };
    const trail = trailTo(group.rows, id);
    if (trail) return { group, trail };
  }
  return undefined;
}

function trailTo(rows: readonly ActionRow[], id: string): ActionRow[] | undefined {
  for (const each of rows) {
    if (each.id === id) return [each];
    const deeper = trailTo(each.children ?? [], id);
    if (deeper) return [each, ...deeper];
  }
  return undefined;
}

/** The rows that run a command, children included. */
export function commandRows(groups: readonly ActionGroup[]): ActionRow[] {
  const found: ActionRow[] = [];
  const walk = (rows: readonly ActionRow[]) => {
    for (const each of rows) {
      if (each.command) found.push(each);
      walk(each.children ?? []);
    }
  };
  for (const group of groups) walk(group.rows);
  return found;
}
