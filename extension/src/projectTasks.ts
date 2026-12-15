// Clean Project, Generate dbt Docs, Open dbt Docs and Clean Up Warehouse: the commands of dbt that build nothing.
// The server composes each command line; dbt's own docs server is shown in an editor tab, and the cleanup's macro
// is offered as a new file of the project when it has none.

import * as fs from "node:fs";
import * as http from "node:http";
import * as path from "node:path";
import * as vscode from "vscode";
import type { DbtRuns } from "./dbtRun";
import {
  CREATE_MACRO_BUTTON,
  DocsServers,
  GENERATE_DOCS_BUTTON,
  OPEN_ANYWAY_BUTTON,
  OPEN_DOCS_BUTTON,
  PROJECT_TASKS,
  addressTaken,
  cleanupEnded,
  docsGenerated,
  docsNotAnswering,
  docsServerEnded,
  macroAlreadyThere,
  macroWritten,
  noDocsYet,
  waitUntil,
} from "./dbtText";
import type { NewMacroFile } from "./generated/NewMacroFile";
import type { ProjectTaskKind } from "./generated/ProjectTaskKind";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";
import { writeNewFile } from "./rulesText";

const READY_TRIES = 50;
const READY_PAUSE_MS = 300;
const PROBE_TIMEOUT_MS = 1000;

/** Whether anything answers a request at the address, whatever it answers. */
function answers(url: string): Promise<boolean> {
  return new Promise((resolve) => {
    const request = http.get(url, { timeout: PROBE_TIMEOUT_MS }, (response) => {
      response.resume();
      resolve(true);
    });
    request.on("timeout", () => request.destroy());
    request.on("error", () => resolve(false));
  });
}

const pause = () => new Promise<void>((resolve) => setTimeout(resolve, READY_PAUSE_MS));

export class ProjectTasks implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  /** The docs server of each project folder that this window started and that still runs, with the address it was started on. */
  private readonly serving = new DocsServers<vscode.TaskExecution>();

  constructor(
    private readonly projects: Projects,
    private readonly runs: DbtRuns,
  ) {
    for (const entry of PROJECT_TASKS) {
      this.disposables.push(vscode.commands.registerCommand(entry.id, () => this.guard((server) => this.start(server, entry.task))));
    }
    this.disposables.push(vscode.tasks.onDidEndTask((event) => this.forget(event.execution)));
  }

  private async guard(run: (server: ProjectServer) => Promise<void>): Promise<void> {
    try {
      const server = await this.projects.choose();
      if (server) await run(server);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async start(server: ProjectServer, task: ProjectTaskKind): Promise<void> {
    if (task === "openDocs") return this.openDocs(server);
    if (task === "cleanUpWarehouse") return this.cleanUp(server);
    const exitCode = await this.runs.runTask(server, task);
    if (task !== "generateDocs" || exitCode !== 0) return;
    const answer = await vscode.window.showInformationMessage(docsGenerated(server.name), OPEN_DOCS_BUTTON);
    if (answer === OPEN_DOCS_BUTTON) await this.openDocs(server);
  }

  /** Shows the site of the project's docs server, started first when this window has none running. */
  private async openDocs(server: ProjectServer): Promise<void> {
    const line = await this.runs.composeTask(server, "openDocs");
    const url = line.url;
    if (url === null) return;
    // The address the server was started on, not the one the settings give now: nothing listens there if the port changed.
    const running = this.serving.urlOf(server.projectDir);
    if (running !== undefined) return this.show(running);
    if (!line.docsGenerated && !(await this.generateFirst(server, line.project))) return;
    if (await answers(url)) {
      const answer = await vscode.window.showWarningMessage(addressTaken(url), OPEN_ANYWAY_BUTTON);
      if (answer === OPEN_ANYWAY_BUTTON) await this.show(url);
      return;
    }
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const serve = this.runs.prepareTask(server, "openDocs", { arguments: line.arguments, title: line.title, model: null }, config);
    serve.isBackground = true;
    serve.presentationOptions = { reveal: vscode.TaskRevealKind.Silent, panel: vscode.TaskPanelKind.Dedicated, clear: true };
    this.serving.add(server.projectDir, await vscode.tasks.executeTask(serve), url);
    const ready = await waitUntil(() => answers(url), { tries: READY_TRIES, pause, stopped: () => !this.serving.has(server.projectDir) });
    if (ready) return this.show(url);
    const stillRuns = this.serving.has(server.projectDir);
    void vscode.window.showErrorMessage(stillRuns ? docsNotAnswering(url, (READY_TRIES * READY_PAUSE_MS) / 1000) : docsServerEnded(url));
  }

  /**
   * Runs the project's cleanup macro with dbt, after the question that names it, the target and the days. A project
   * without the macro is offered dbt S2's, as a new file that is opened for reading: nothing runs then.
   */
  private async cleanUp(server: ProjectServer): Promise<void> {
    const line = await this.runs.composeTask(server, "cleanUpWarehouse");
    if (line.newMacro !== null) return this.offerMacro(line.newMacro);
    const exitCode = await this.runs.runTask(server, "cleanUpWarehouse", line);
    if (exitCode === 0) void vscode.window.showInformationMessage(cleanupEnded(line.arguments[1] ?? "the macro"));
  }

  /** Writes the macro where the server says, never over a file, and opens it. */
  private async offerMacro(offer: NewMacroFile): Promise<void> {
    const answer = await vscode.window.showInformationMessage(offer.question, { modal: true, detail: offer.detail }, CREATE_MACRO_BUTTON);
    if (answer !== CREATE_MACRO_BUTTON) return;
    await fs.promises.mkdir(path.dirname(offer.path), { recursive: true });
    const written = await writeNewFile(offer.path, offer.text);
    await vscode.window.showTextDocument(vscode.Uri.file(offer.path), { preview: false });
    void vscode.window.showInformationMessage(written ? macroWritten(offer.shown) : macroAlreadyThere(offer.shown));
  }

  /** True once the docs are generated; false when the user declined or the run failed. */
  private async generateFirst(server: ProjectServer, project: string): Promise<boolean> {
    const answer = await vscode.window.showInformationMessage(noDocsYet(project), GENERATE_DOCS_BUTTON);
    if (answer !== GENERATE_DOCS_BUTTON) return false;
    return (await this.runs.runTask(server, "generateDocs")) === 0;
  }

  /** In an editor tab; through `asExternalUri`, so that a dev container or a remote forwards the port. */
  private async show(url: string): Promise<void> {
    const external = await vscode.env.asExternalUri(vscode.Uri.parse(url));
    try {
      await vscode.commands.executeCommand("simpleBrowser.api.open", external, { viewColumn: vscode.ViewColumn.Beside });
    } catch {
      // The built-in Simple Browser can be turned off: the system's browser shows the same address.
      await vscode.env.openExternal(external);
    }
  }

  private forget(execution: vscode.TaskExecution): void {
    this.serving.end(execution);
  }

  dispose(): void {
    for (const serving of this.serving.handles()) serving.terminate();
    for (const disposable of this.disposables) disposable.dispose();
  }
}
