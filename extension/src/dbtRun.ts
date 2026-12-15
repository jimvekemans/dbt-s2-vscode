// The seven commands that run dbt as a VS Code task, Build with Options, the message at the
// end of a run, and Show Runs. The server composes the command line and reads what the run left.

import * as os from "node:os";
import * as vscode from "vscode";
import type { DbtCommandKind } from "./generated/DbtCommandKind";
import type { DbtCommandLine } from "./generated/DbtCommandLine";
import type { DbtCommandParams } from "./generated/DbtCommandParams";
import type { DbtRefresh } from "./generated/DbtRefresh";
import type { DbtRunEnded } from "./generated/DbtRunEnded";
import type { DbtRunEndedParams } from "./generated/DbtRunEndedParams";
import type { DbtRunRow } from "./generated/DbtRunRow";
import type { ModifiedCommandResult } from "./generated/ModifiedCommandResult";
import type { ModifiedStepLine } from "./generated/ModifiedStepLine";
import type { ProjectTaskKind } from "./generated/ProjectTaskKind";
import type { ProjectTaskLine } from "./generated/ProjectTaskLine";
import type { ProjectTaskParams } from "./generated/ProjectTaskParams";
import type { DbtRuns as RunList } from "./generated/DbtRuns";
import { DBT_COMMAND, DBT_RUN_ENDED, DBT_RUNS, PROJECT_TASK, SHOW_RUNS_COMMAND } from "./generated/methods";
import {
  BUILD_OPTIONS_KEY,
  BUILD_OPTION_ROWS,
  BUILD_PROJECT_BUTTON,
  BUILD_WITH_OPTIONS_COMMAND,
  type BuildOption,
  type BuildOptions,
  DBT_COMMANDS,
  NOT_A_MODEL,
  RUN_AGAIN,
  RunLock,
  SHOW_PROBLEMS,
  SHOW_RUNS_BUTTON,
  buildKindOf,
  chooseDbtProgram,
  exitCodeOf,
  optionsOf,
  readBuildArgs,
  readBuildOptions,
  readCleanupMacro,
  readDocsPort,
  readGraceDays,
  refreshOf,
  runActions,
  runPickItems,
  runSteps,
  targetQuestion,
  targetToConfirm,
  taskButton,
  taskFailed,
  withTargetAnswer,
} from "./dbtText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

const TASK_TYPE = "dbtS2";

/** Workspace state only: a repository cannot carry an answer. */
const ACCEPTED_TARGETS = "dbtS2.dbt.acceptedTargets";

/** The part of a command line a task and the end of its run need: of a model's command, or of a step of the modified nodes. */
type RunLine = Pick<DbtCommandLine, "arguments" | "title" | "targetPath"> & { model: string | null };

/** What a run needs once its task ends. */
interface StartedRun {
  server: ProjectServer;
  kind: DbtCommandKind;
  line: RunLine;
  refresh: DbtRefresh;
  started: Date;
  /** What a step of the modified nodes selected, for the list of runs. */
  selection?: string;
  /** A step of several: the lock is the plan's, and the plan is told how the step ended. */
  afterwards?: (exitCode: number) => void;
}

/** A project task that started: it leaves no results to read, so its end is its exit code alone. */
interface StartedTask {
  server: ProjectServer;
  title: string;
  ended: (exitCode: number) => void;
}

/** The model the command is for, or the project. */
type Subject = { uri: vscode.Uri } | { model: string } | { project: true };

type OptionItem = vscode.QuickPickItem & { option: BuildOption };

export class DbtRuns implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  private readonly lock = new RunLock();
  private readonly started = new Map<vscode.TaskExecution, StartedRun>();
  private readonly startedTasks = new Map<vscode.TaskExecution, StartedTask>();
  /** Tasks of ours that ended before `executeTask` told us which task it started: their exit codes wait here. */
  private readonly endedEarly = new Map<vscode.TaskExecution, number | undefined>();
  private readonly ended = new vscode.EventEmitter<DbtRunEnded>();
  /** After the server read a run's end, for the end-to-end tests. */
  readonly onDidEndRun = this.ended.event;

  constructor(
    private readonly projects: Projects,
    private readonly workspaceState: vscode.Memento,
  ) {
    for (const entry of DBT_COMMANDS) {
      this.disposables.push(
        vscode.commands.registerCommand(entry.id, (arg: unknown) => this.guard(() => this.runFor(entry.kind, arg))),
      );
    }
    this.disposables.push(
      vscode.commands.registerCommand(BUILD_WITH_OPTIONS_COMMAND, (arg: unknown) => this.guard(() => this.buildWithOptions(arg))),
      vscode.commands.registerCommand(SHOW_RUNS_COMMAND, () => this.guard(() => this.showRuns())),
      vscode.tasks.onDidEndTaskProcess((event) => void this.finish(event.execution, event.exitCode)),
      this.ended,
    );
  }

  private async guard(run: () => Promise<void>): Promise<void> {
    try {
      await run();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async runFor(kind: DbtCommandKind, arg: unknown): Promise<void> {
    if (kind === "buildProject") {
      const server = await this.projects.choose();
      if (server) await this.start(server, kind, { project: true });
      return;
    }
    const model = this.modelFile(arg);
    if (model) await this.start(model.server, kind, { uri: model.uri });
  }

  /** The file of the command's argument, else of the active editor, with its project; undefined (and said) when there is none. */
  private modelFile(arg: unknown): { uri: vscode.Uri; server: ProjectServer } | undefined {
    const uri = uriOf(arg);
    const server = uri?.scheme === "file" ? this.projects.forUri(uri) : undefined;
    if (uri && server) return { uri, server };
    void vscode.window.showInformationMessage(NOT_A_MODEL);
    return undefined;
  }

  /** Asks for the neighbours and a full refresh, keeps the answer for the workspace, then builds. */
  private async buildWithOptions(arg: unknown): Promise<void> {
    const model = this.modelFile(arg);
    if (!model) return;
    const options = await this.pickBuildOptions(model.server, model.uri);
    if (!options) return;
    await this.workspaceState.update(BUILD_OPTIONS_KEY, options);
    await this.start(model.server, buildKindOf(options), { uri: model.uri }, refreshOf(options));
  }

  /** The boxes ticked last time, ticked again; the title and the placeholder say the build and its command line as they change. */
  private pickBuildOptions(server: ProjectServer, uri: vscode.Uri): Promise<BuildOptions | undefined> {
    const kept = readBuildOptions(this.workspaceState.get(BUILD_OPTIONS_KEY));
    const pick = vscode.window.createQuickPick<OptionItem>();
    pick.title = "dbt S2: Build with Options";
    pick.canSelectMany = true;
    pick.matchOnDescription = true;
    pick.items = BUILD_OPTION_ROWS.map((row) => ({ ...row }));
    pick.selectedItems = pick.items.filter((item) => kept[item.option]);
    let asked = 0;
    const describe = async (options: BuildOptions) => {
      const ticket = ++asked;
      pick.busy = true;
      try {
        const line = await server.request<DbtCommandLine>(DBT_COMMAND, this.commandParams(server, buildKindOf(options), { uri }, refreshOf(options)));
        if (ticket === asked) [pick.title, pick.placeholder] = [line.title, line.commandLine];
      } catch (error) {
        if (ticket === asked) pick.placeholder = errorText(error);
      } finally {
        if (ticket === asked) pick.busy = false;
      }
    };
    return new Promise((resolve) => {
      let chosen: BuildOptions | undefined;
      pick.onDidChangeSelection((items) => void describe(optionsOf(items.map((item) => item.option))));
      pick.onDidAccept(() => {
        chosen = optionsOf(pick.selectedItems.map((item) => item.option));
        pick.hide();
      });
      pick.onDidHide(() => {
        pick.dispose();
        resolve(chosen);
      });
      pick.show();
      void describe(kept);
    });
  }

  private commandParams(server: ProjectServer, kind: DbtCommandKind, subject: Subject, refresh: DbtRefresh): DbtCommandParams {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const params: DbtCommandParams = { command: kind, buildArgs: readBuildArgs(config.get("dbt.buildArgs")), refresh };
    if ("uri" in subject) params.uri = subject.uri.toString();
    if ("model" in subject) params.model = subject.model;
    return params;
  }

  /** A target that the workspace's settings add to every run is asked about once, before anything runs. */
  private async confirmTarget(server: ProjectServer, config: vscode.WorkspaceConfiguration): Promise<boolean> {
    const accepted = this.workspaceState.get<string[]>(ACCEPTED_TARGETS, []);
    const folder = server.folder.uri.toString();
    const target = targetToConfirm(config.inspect("dbt.buildArgs"), accepted, folder);
    if (target === undefined) return true;
    const question = targetQuestion(target);
    const answer = await vscode.window.showWarningMessage(question.message, { modal: true }, question.button);
    if (answer !== question.button) return false;
    await this.workspaceState.update(ACCEPTED_TARGETS, withTargetAnswer(accepted, folder, target));
    return true;
  }

  /** Asks about a workspace's target, composes the command line on the server, asks before Build Project, runs the task. */
  async start(
    server: ProjectServer,
    kind: DbtCommandKind,
    subject: Subject,
    refresh: DbtRefresh = "normal",
  ): Promise<vscode.TaskExecution | undefined> {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    if (!(await this.confirmTarget(server, config))) return undefined;
    const line = await server.request<DbtCommandLine>(DBT_COMMAND, this.commandParams(server, kind, subject, refresh));
    if (line.question !== null) {
      const answer = await vscode.window.showWarningMessage(line.question, { modal: true }, BUILD_PROJECT_BUTTON);
      if (answer !== BUILD_PROJECT_BUTTON) return undefined;
    }
    const started = new Date();
    const refusal = this.lock.claim(line.project, server.projectDir, { title: line.title, since: started });
    if (refusal !== undefined) {
      void vscode.window.showWarningMessage(refusal);
      return undefined;
    }
    try {
      const execution = await vscode.tasks.executeTask(this.prepareTask(server, kind, line, config));
      this.track(execution, { server, kind, line, refresh, started });
      return execution;
    } catch (error) {
      this.lock.release(server.projectDir);
      throw error;
    }
  }

  /** The command line of a command of dbt that builds nothing, as the settings of the project's folder make it. */
  async composeTask(server: ProjectServer, task: ProjectTaskKind): Promise<ProjectTaskLine> {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const params: ProjectTaskParams = {
      task,
      docsPort: readDocsPort(config.get("docs.port")),
      cleanupMacro: readCleanupMacro(config.get("cleanup.macro")),
      graceDays: readGraceDays(config.get("cleanup.graceDays")),
    };
    return server.request<ProjectTaskLine>(PROJECT_TASK, params);
  }

  /**
   * Runs a project task in a terminal, one run of a project at a time, after its question when it has one.
   * Resolves with its exit code; `undefined` when it was declined, refused, or another run holds the project.
   * `composed` is the line when the caller asked the server for it already.
   */
  async runTask(server: ProjectServer, task: ProjectTaskKind, composed?: ProjectTaskLine): Promise<number | undefined> {
    const line = composed ?? (await this.composeTask(server, task));
    if (line.refusal !== null) {
      void vscode.window.showWarningMessage(line.refusal);
      return undefined;
    }
    if (line.question !== null) {
      const button = taskButton(task);
      const answer = await vscode.window.showWarningMessage(line.question, { modal: true, detail: line.detail ?? undefined }, button);
      if (answer !== button) return undefined;
    }
    const started = new Date();
    const refusal = this.lock.claim(line.project, server.projectDir, { title: line.title, since: started });
    if (refusal !== undefined) {
      void vscode.window.showWarningMessage(refusal);
      return undefined;
    }
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const runLine = { arguments: line.arguments, title: line.title, model: null };
    return new Promise((resolve, reject) => {
      vscode.tasks.executeTask(this.prepareTask(server, task, runLine, config)).then(
        (execution) => this.trackTask(execution, { server, title: line.title, ended: resolve }),
        (error) => {
          this.lock.release(server.projectDir);
          reject(error);
        },
      );
    });
  }

  /**
   * The runs of dbt for the modified nodes, one after the other: the clone first when there is one,
   * and the build only when it exited 0. One lock holds all of them.
   */
  async startSteps(server: ProjectServer, plan: ModifiedCommandResult): Promise<void> {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    if (!(await this.confirmTarget(server, config))) return;
    const last = plan.steps[plan.steps.length - 1];
    if (!last) return;
    const refusal = this.lock.claim(plan.project, server.projectDir, { title: last.title, since: new Date() });
    if (refusal !== undefined) {
      void vscode.window.showWarningMessage(refusal);
      return;
    }
    try {
      await runSteps(plan.steps, (step) => this.runStep(server, step, config));
    } finally {
      this.lock.release(server.projectDir);
    }
  }

  /** Resolves with the exit code once the task ended and the server read what it left. */
  private runStep(server: ProjectServer, step: ModifiedStepLine, config: vscode.WorkspaceConfiguration): Promise<number> {
    const line: RunLine = { ...step, model: null };
    const started = new Date();
    return new Promise((resolve, reject) => {
      vscode.tasks.executeTask(this.prepareTask(server, step.command, line, config)).then((execution) => {
        this.track(execution, { server, kind: step.command, line, refresh: "normal", started, selection: step.selection, afterwards: resolve });
      }, reject);
    });
  }

  private trackTask(execution: vscode.TaskExecution, task: StartedTask): void {
    this.startedTasks.set(execution, task);
    this.finishIfEnded(execution);
  }

  /** Remembers a task that started; one that already ended is finished at once. */
  private track(execution: vscode.TaskExecution, run: StartedRun): void {
    this.started.set(execution, run);
    this.finishIfEnded(execution);
  }

  private finishIfEnded(execution: vscode.TaskExecution): void {
    if (!this.endedEarly.has(execution)) return;
    const exitCode = this.endedEarly.get(execution);
    this.endedEarly.delete(execution);
    void this.finish(execution, exitCode);
  }

  /** The task that runs `dbt` with the line's arguments, in the project's folder and environment. */
  prepareTask(
    server: ProjectServer,
    kind: DbtCommandKind | ProjectTaskKind,
    line: Pick<RunLine, "arguments" | "title" | "model">,
    config: vscode.WorkspaceConfiguration,
  ): vscode.Task {
    const program = chooseDbtProgram(config.get<string>("dbt.path"), server.folder.uri.fsPath, os.homedir());
    const strong = (value: string) => ({ value, quoting: vscode.ShellQuoting.Strong });
    const execution = new vscode.ShellExecution(strong(program), line.arguments.map(strong), {
      cwd: server.projectDir,
      env: server.buildEnv(),
    });
    const definition = { type: TASK_TYPE, command: kind, model: line.model ?? "" };
    const task = new vscode.Task(definition, server.folder, line.title, "dbt S2", execution, []);
    task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, panel: vscode.TaskPanelKind.Dedicated, clear: true };
    return task;
  }

  private finishTask(execution: vscode.TaskExecution, task: StartedTask, exitCode: number | undefined): void {
    this.startedTasks.delete(execution);
    this.lock.release(task.server.projectDir);
    const code = exitCodeOf(exitCode);
    if (code !== 0) void vscode.window.showErrorMessage(taskFailed(task.title, code));
    task.ended(code);
  }

  private async finish(execution: vscode.TaskExecution, exitCode: number | undefined): Promise<void> {
    const task = this.startedTasks.get(execution);
    if (task) return this.finishTask(execution, task, exitCode);
    const run = this.started.get(execution);
    if (!run) {
      // A background task (the docs server) is its starter's to follow, not a run to read.
      if (execution.task.definition.type === TASK_TYPE && !execution.task.isBackground) this.endedEarly.set(execution, exitCode);
      return;
    }
    this.started.delete(execution);
    if (run.afterwards === undefined) this.lock.release(run.server.projectDir);
    const params: DbtRunEndedParams = {
      command: run.kind,
      targetPath: run.line.targetPath,
      started: run.started.toISOString(),
      ended: new Date().toISOString(),
      exitCode: exitCodeOf(exitCode),
    };
    if (run.line.model !== null) params.model = run.line.model;
    if (run.selection !== undefined) params.selection = run.selection;
    if (run.refresh !== "normal") params.refresh = run.refresh;
    let ended: DbtRunEnded;
    try {
      ended = await run.server.request<DbtRunEnded>(DBT_RUN_ENDED, params);
    } catch (error) {
      run.afterwards?.(params.exitCode);
      void vscode.window.showErrorMessage(errorText(error));
      return;
    }
    run.afterwards?.(params.exitCode);
    this.ended.fire(ended);
    if (ended.message === null) return;
    const buttons = ended.showRuns ? [SHOW_RUNS_BUTTON] : [];
    const show = ended.severity === "warning" ? vscode.window.showWarningMessage : vscode.window.showErrorMessage;
    const answer = await show(ended.message, ...buttons);
    if (answer === SHOW_RUNS_BUTTON) await this.showRuns(run.server);
  }

  async listRuns(server: ProjectServer): Promise<DbtRunRow[]> {
    return (await server.request<RunList>(DBT_RUNS)).runs;
  }

  private async showRuns(chosen?: ProjectServer): Promise<void> {
    const server = chosen ?? (await this.projects.choose());
    if (!server) return;
    const items = runPickItems(await this.listRuns(server));
    const picked = await vscode.window.showQuickPick(items, {
      title: `dbt S2: the last runs of ${server.name}`,
      placeHolder: items.length === 0 ? "No run yet." : undefined,
      matchOnDescription: true,
      matchOnDetail: true,
    });
    if (!picked) return;
    const action = await vscode.window.showQuickPick(runActions(picked.row.command), { title: picked.label });
    if (action === SHOW_PROBLEMS) await vscode.commands.executeCommand("workbench.actions.view.problems");
    if (action === RUN_AGAIN) {
      const subject: Subject = picked.row.model !== null ? { model: picked.row.model } : { project: true };
      await this.start(server, picked.row.command, subject, picked.row.refresh);
    }
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
  }
}

function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}
