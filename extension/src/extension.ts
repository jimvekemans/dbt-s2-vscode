import * as vscode from "vscode";
import { ActionsTree } from "./actions";
import { Binaries } from "./binaries";
import { Bookmarks } from "./bookmarks";
import { ChangePlaces } from "./changes";
import { CompiledSqlViews } from "./compiled";
import { Converts } from "./convert";
import { DbtRuns } from "./dbtRun";
import { DocsPanel } from "./docsPanel";
import { registerGettingStarted } from "./gettingStarted";
import { registerTour } from "./tour";
import { registerImpact } from "./impact";
import { JinjaSqlLanguage } from "./language";
import { LineagePanel } from "./lineagePanel";
import { registerLint } from "./lint";
import { LiveMode } from "./live";
import { registerModelName } from "./modelName";
import { ModifiedPanel } from "./modifiedPanel";
import { Projects } from "./projects";
import { ProjectTasks } from "./projectTasks";
import { ReportDocuments } from "./reportDocuments";
import { Checks } from "./check";
import { QueryPlan } from "./plan";
import { FileRefactorings } from "./refactorFile";
import { registerRules } from "./rules";
import { ResultsPanel } from "./resultsPanel";
import { RunTargets } from "./runTarget";
import { Sources } from "./sources";
import { StatusBar } from "./status";
import { ColumnTrace } from "./trace";

let projects: Projects | undefined;

/** What `activate` returns, for other extensions and the end-to-end tests. */
export interface DbtS2Api {
  projects: Projects;
  changes: ChangePlaces;
  runs: DbtRuns;
  refactors: FileRefactorings;
}

export async function activate(context: vscode.ExtensionContext): Promise<DbtS2Api> {
  const output = vscode.window.createOutputChannel("dbt S2");
  const binaries = new Binaries(context.extensionUri.fsPath, context.globalStorageUri.fsPath, output);
  projects = new Projects(output, context.extensionUri.fsPath, binaries);
  binaries.register(projects);
  const reports = new ReportDocuments(context.globalStorageUri.fsPath);
  const live = new LiveMode(projects, reports, context.globalState, binaries);
  const trace = new ColumnTrace(projects);
  const changes = new ChangePlaces(projects);
  const runs = new DbtRuns(projects, context.workspaceState);
  const refactors = new FileRefactorings(projects, reports);
  const runTargets = new RunTargets(projects, context.workspaceState, live);
  const results = new ResultsPanel(context.extensionUri, projects, live, trace, runTargets);
  const actions = new ActionsTree(projects, () => results.queriesRunning());
  const plan = new QueryPlan(context.extensionUri, projects);
  // The trace and the plan are drawn under two rows of the Actions tree.
  actions.add(trace);
  actions.add(plan);
  // Each needs the other: the sources offer to convert the models that read them, and a conversion offers to declare its tables.
  const converts: Converts = new Converts(projects, (server, tables) => sources.declareTables(server, tables));
  const sources: Sources = new Sources(context.extensionUri, projects, (server, uris) => converts.convertModels(server, uris));
  context.subscriptions.push(
    binaries,
    changes,
    runs,
    refactors,
    new ProjectTasks(projects, runs),
    output,
    projects,
    new JinjaSqlLanguage(projects),
    reports,
    new StatusBar(projects, reports),
    live,
    actions,
    results.onDidChangeQueries(() => actions.refresh()),
    trace,
    new Checks(projects),
    plan,
    runTargets,
    results,
    new Bookmarks(projects, context.workspaceState, () => results.shownResult()),
    converts,
    sources,
    new LineagePanel(context.extensionUri, projects),
    new ModifiedPanel(context.extensionUri, projects, runs, context.workspaceState),
    new DocsPanel(context.extensionUri, projects),
    new CompiledSqlViews(projects),
    registerImpact(projects, reports),
    registerLint(context.extension, projects, reports),
    registerRules(projects, reports),
    registerGettingStarted(context),
    registerTour(projects),
    registerModelName(projects),
  );
  await projects.discover();
  return { projects, changes, runs, refactors };
}

export async function deactivate(): Promise<void> {
  await Promise.all((projects?.all() ?? []).map((server) => server.stop()));
}
