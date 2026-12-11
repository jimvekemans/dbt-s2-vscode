// dbt S2: Show Rules and dbt S2: Create dbt_s2.yml.

import * as vscode from "vscode";
import { CREATE_PROJECT_FILE_COMMAND, PROJECT_FILE_STARTER, SHOW_RULES, SHOW_RULES_COMMAND } from "./generated/methods";
import type { ProjectFileStarter } from "./generated/ProjectFileStarter";
import type { ShowRulesResult } from "./generated/ShowRulesResult";
import type { Projects } from "./projects";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { createProjectFile, writeNewFile } from "./rulesText";

export function registerRules(projects: Projects, reports: ReportDocuments): vscode.Disposable {
  async function showRules(): Promise<void> {
    const server = await projects.choose();
    if (!server) return;
    const shown = await server.request<ShowRulesResult>(SHOW_RULES);
    await reports.show(shown.title, shown.markdown, server.projectDir, { openLinks: false });
  }

  async function createFile(): Promise<void> {
    const server = await projects.choose();
    if (!server) return;
    const starter = await server.request<ProjectFileStarter>(PROJECT_FILE_STARTER);
    const outcome = await createProjectFile(starter, writeNewFile);
    const document = await vscode.workspace.openTextDocument(vscode.Uri.file(outcome.open));
    await vscode.window.showTextDocument(document, { preview: false });
    void vscode.window.showInformationMessage(outcome.message);
  }

  const guarded = (run: () => Promise<void>) => async () => {
    try {
      await run();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  };
  return vscode.Disposable.from(
    vscode.commands.registerCommand(SHOW_RULES_COMMAND, guarded(showRules)),
    vscode.commands.registerCommand(CREATE_PROJECT_FILE_COMMAND, guarded(createFile)),
  );
}
