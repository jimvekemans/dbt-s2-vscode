// Check: SingleStore's verdict on a model's SQL, on demand and after each save while live.

import * as vscode from "vscode";
import type { CheckParams } from "./generated/CheckParams";
import type { CheckResult } from "./generated/CheckResult";
import { CHECK_MODEL } from "./generated/methods";
import { checkNotice, NOT_LIVE } from "./liveText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

export class Checks implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];

  constructor(private readonly projects: Projects) {
    this.disposables.push(
      vscode.commands.registerCommand("dbtS2.checkModel", () => this.checkActive()),
      vscode.workspace.onDidSaveTextDocument((document) => this.onSave(document)),
    );
  }

  private onSave(document: vscode.TextDocument): void {
    const route = this.projects.routeFor(document);
    if (!route || route.scratch || !document.uri.fsPath.endsWith(".sql")) return;
    const { server } = route;
    if (server.status?.connection.phase !== "live") return;
    if (!vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<boolean>("live.checkOnSave", true)) return;
    void this.check(server, document.uri).catch(() => undefined);
  }

  private async checkActive(): Promise<void> {
    const uri = vscode.window.activeTextEditor?.document.uri;
    const server = this.projects.forUri(uri);
    if (!uri || !server || !uri.fsPath.endsWith(".sql")) {
      void vscode.window.showInformationMessage("dbt S2 checks a model: open a model's .sql file of a dbt project first.");
      return;
    }
    if (server.status?.connection.phase !== "live") {
      void vscode.window.showInformationMessage(NOT_LIVE);
      return;
    }
    try {
      const result = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Window, title: "dbt S2: asking SingleStore" },
        () => this.check(server, uri),
      );
      void vscode.window.showInformationMessage(checkNotice(result));
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  /** The problems it finds are published on the template by the server. */
  private check(server: ProjectServer, uri: vscode.Uri): Promise<CheckResult> {
    const params: CheckParams = { textDocument: { uri: uri.toString() } };
    const fallbackTarget = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("live.fallbackTarget")?.trim();
    if (fallbackTarget) params.fallbackTarget = fallbackTarget;
    return server.request<CheckResult>(CHECK_MODEL, params);
  }

  dispose(): void {
    for (const d of this.disposables) d.dispose();
  }
}
