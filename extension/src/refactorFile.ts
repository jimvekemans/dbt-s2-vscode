// dbt S2: Refactor File: the model in the house style, previewed by VS Code before anything is written.

import * as vscode from "vscode";
import type { RefactorFileParams } from "./generated/RefactorFileParams";
import type { RefactorFileResult } from "./generated/RefactorFileResult";
import { REFACTOR_FILE, REFACTOR_FILE_COMMAND } from "./generated/methods";
import type { Projects } from "./projects";
import { NOT_A_MODEL, PREVIEW_NOTE, reportName, SHOW_REPORT } from "./refactorFileText";
import { errorText, type ReportDocuments } from "./reportDocuments";

function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}

export class FileRefactorings implements vscode.Disposable {
  /** For the end-to-end tests: the last message shown, and the report that goes with it. */
  lastMessage: string | undefined;
  lastReport: string | undefined;
  private readonly command: vscode.Disposable;

  constructor(
    private readonly projects: Projects,
    private readonly reports: ReportDocuments,
  ) {
    this.command = vscode.commands.registerCommand(REFACTOR_FILE_COMMAND, async (arg: unknown) => {
      try {
        await this.refactor(arg);
      } catch (error) {
        void vscode.window.showErrorMessage(errorText(error));
      }
    });
  }

  async refactor(arg: unknown): Promise<void> {
    const uri = uriOf(arg);
    const server = uri?.scheme === "file" ? this.projects.forUri(uri) : undefined;
    if (!uri || !server) return this.say(NOT_A_MODEL, "");
    const params: RefactorFileParams = { uri: uri.toString() };
    const result = await server.request<RefactorFileResult>(REFACTOR_FILE, params);
    this.projects.output.appendLine(`[dbt S2] ${server.name}: Refactor File ${uri.fsPath}: ${result.outcome}, ${result.places} places by ${result.rules} rules`);
    if (result.outcome !== "changes") return this.say(result.message, result.outcome === "nothingProven" ? result.report : "", result.outcome === "notCompiling");
    const edit = await server.toPreviewEdit(result.edit as Parameters<typeof server.toPreviewEdit>[0], PREVIEW_NOTE);
    if (!edit) return;
    // Resolves once the preview is applied; false when it is discarded.
    const applied = await vscode.workspace.applyEdit(edit, { isRefactoring: true });
    this.projects.output.appendLine(`[dbt S2] ${server.name}: the preview was ${applied ? "applied" : "discarded"}`);
    if (applied) this.say(result.message, result.report);
  }

  /** The message, with *Show Report* when there is a report. */
  private say(message: string, report: string, warning = false): void {
    this.lastMessage = message;
    this.lastReport = report;
    const show = warning ? vscode.window.showWarningMessage : vscode.window.showInformationMessage;
    const buttons = report === "" ? [] : [SHOW_REPORT];
    void show(message, ...buttons).then((answer) => {
      if (answer === SHOW_REPORT) void this.showReport(report);
    });
  }

  async showReport(report: string): Promise<void> {
    await this.reports.showText(reportName(report), report);
  }

  dispose(): void {
    this.command.dispose();
  }
}
