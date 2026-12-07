// The seven commands that run dbt as a VS Code task, the message at the end of a run,
// and Show Runs. The server composes the command line and reads what the run left.

import * as os from "node:os";
import * as vscode from "vscode";
import type { DbtCommandKind } from "./generated/DbtCommandKind";
import type { DbtCommandLine } from "./generated/DbtCommandLine";
import type { DbtCommandParams } from "./generated/DbtCommandParams";
import type { DbtRunEnded } from "./generated/DbtRunEnded";
import type { DbtRunEndedParams } from "./generated/DbtRunEndedParams";
import type { DbtRunRow } from "./generated/DbtRunRow";
import type { DbtRuns as RunList } from "./generated/DbtRuns";
import { DBT_COMMAND, DBT_RUN_ENDED, DBT_RUNS, SHOW_RUNS_COMMAND } from "./generated/methods";
import {
  BUILD_PROJECT_BUTTON,
  DBT_COMMANDS,
  NOT_A_MODEL,
  RUN_AGAIN,
  RunLock,
  SHOW_PROBLEMS,
  SHOW_RUNS_BUTTON,
  chooseDbtProgram,
  exitCodeOf,
  readBuildArgs,
  runPickItems,
  targetQuestion,
  targetToConfirm,
  withTargetAnswer,
} from "./dbtText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

const TASK_TYPE = "dbtS2";

/** Workspace state only: a repository cannot carry an answer. */
const ACCEPTED_TARGETS = "dbtS2.dbt.acceptedTargets";

/** What a run needs once its task ends. */
interface StartedRun {
  server: ProjectServer;
  kind: DbtCommandKind;
  line: DbtCommandLine;
  started: Date;
}

/** The model the command is for, or the project. */
type Subject = { uri: vscode.Uri } | { model: string } | { project: true };

export class DbtRuns implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  private readonly lock = new RunLock();
  private readonly started = new Map<vscode.TaskExecution, StartedRun>();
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
    const uri = uriOf(arg);
    const server = uri?.scheme === "file" ? this.projects.forUri(uri) : undefined;
    if (!uri || !server) {
      void vscode.window.showInformationMessage(NOT_A_MODEL);
      return;
    }
    await this.start(server, kind, { uri });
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
  async start(server: ProjectServer, kind: DbtCommandKind, subject: Subject): Promise<vscode.TaskExecution | undefined> {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    if (!(await this.confirmTarget(server, config))) return undefined;
    const params: DbtCommandParams = { command: kind, buildArgs: readBuildArgs(config.get("dbt.buildArgs")) };
    if ("uri" in subject) params.uri = subject.uri.toString();
    if ("model" in subject) params.model = subject.model;
    const line = await server.request<DbtCommandLine>(DBT_COMMAND, params);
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
      this.started.set(execution, { server, kind, line, started });
      return execution;
    } catch (error) {
      this.lock.release(server.projectDir);
      throw error;
    }
  }

  private prepareTask(
    server: ProjectServer,
    kind: DbtCommandKind,
    line: DbtCommandLine,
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

  private async finish(execution: vscode.TaskExecution, exitCode: number | undefined): Promise<void> {
    const run = this.started.get(execution);
    if (!run) return;
    this.started.delete(execution);
    this.lock.release(run.server.projectDir);
    const params: DbtRunEndedParams = {
      command: run.kind,
      targetPath: run.line.targetPath,
      started: run.started.toISOString(),
      ended: new Date().toISOString(),
      exitCode: exitCodeOf(exitCode),
    };
    if (run.line.model !== null) params.model = run.line.model;
    let ended: DbtRunEnded;
    try {
      ended = await run.server.request<DbtRunEnded>(DBT_RUN_ENDED, params);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
      return;
    }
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
    const action = await vscode.window.showQuickPick([RUN_AGAIN, SHOW_PROBLEMS], { title: picked.label });
    if (action === SHOW_PROBLEMS) await vscode.commands.executeCommand("workbench.actions.view.problems");
    if (action === RUN_AGAIN) {
      const subject: Subject = picked.row.model !== null ? { model: picked.row.model } : { project: true };
      await this.start(server, picked.row.command, subject);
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
