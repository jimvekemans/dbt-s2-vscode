// dbt S2: Show Rules and dbt S2: Create dbt_s2.yml.

import * as path from "node:path";
import * as vscode from "vscode";
import {
  CREATE_PROJECT_FILE_COMMAND,
  PROJECT_FILE_STARTER,
  SHOW_RULES,
  SHOW_RULES_COMMAND,
  TURN_OFF_RULE,
  TURN_OFF_RULE_COMMAND,
} from "./generated/methods";
import type { ProjectFileStarter } from "./generated/ProjectFileStarter";
import type { ShowRulesResult } from "./generated/ShowRulesResult";
import type { TurnOffRuleParams } from "./generated/TurnOffRuleParams";
import type { TurnOffRuleResult } from "./generated/TurnOffRuleResult";
import type { Projects } from "./projects";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { createProjectFile, describeTurnOffBlock, readTurnOffPlace, withRuleOff, writeNewFile, type OpenFile } from "./rulesText";

export function registerRules(projects: Projects, reports: ReportDocuments): vscode.Disposable {
  async function showRules(projectDir?: unknown): Promise<void> {
    const server = typeof projectDir === "string" ? projects.all().find((found) => found.projectDir === projectDir) : await projects.choose();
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

  /**
   * The light bulb's *Turn off <rule> …*: the project's file gets one line, or the workspace's settings do. `fileUri`
   * is the file whose finding was clicked: its project is the one changed.
   */
  async function turnOffRule(rule: unknown, place: unknown, fileUri?: unknown): Promise<void> {
    const where = readTurnOffPlace(place);
    if (typeof rule !== "string" || where === undefined) return;
    const of = typeof fileUri === "string" ? vscode.Uri.parse(fileUri) : vscode.window.activeTextEditor?.document.uri;
    const server = projects.forUri(of) ?? (await projects.choose());
    if (!server) return;
    if (where === "workspace") {
      const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
      await config.update("rules", withRuleOff(config.inspect("rules")?.workspaceValue, rule), vscode.ConfigurationTarget.Workspace);
      return;
    }
    const openFiles = (): Map<string, OpenFile> =>
      new Map(vscode.workspace.textDocuments.map((found) => [found.uri.toString(), { isDirty: found.isDirty, version: found.version }]));
    const askedWith = openFiles();
    const params: TurnOffRuleParams = { rule };
    const turned = await server.request<TurnOffRuleResult>(TURN_OFF_RULE, params);
    const uri = vscode.Uri.parse(turned.edit.uri);
    // The edit is measured on the saved file: not on a file with another text on screen, now or since it was asked for.
    const blocked = describeTurnOffBlock(path.basename(uri.fsPath), askedWith.get(uri.toString()), openFiles().get(uri.toString()));
    if (blocked !== undefined) throw new Error(`dbt S2: ${blocked}`);
    const edit = new vscode.WorkspaceEdit();
    if (turned.createsTheFile) edit.createFile(uri, { ignoreIfExists: true });
    const { start, end } = turned.edit.range;
    edit.replace(uri, new vscode.Range(start.line, start.character, end.line, end.character), turned.edit.newText);
    if (!(await vscode.workspace.applyEdit(edit))) throw new Error(`dbt S2: the edit of ${path.basename(uri.fsPath)} was not made.`);
    // The server reads the file as it is saved.
    await (await vscode.workspace.openTextDocument(uri)).save();
  }

  const guarded = (run: (...args: unknown[]) => Promise<void>) => async (...args: unknown[]) => {
    try {
      await run(...args);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  };
  return vscode.Disposable.from(
    vscode.commands.registerCommand(SHOW_RULES_COMMAND, guarded(showRules)),
    vscode.commands.registerCommand(CREATE_PROJECT_FILE_COMMAND, guarded(createFile)),
    vscode.commands.registerCommand(TURN_OFF_RULE_COMMAND, guarded(turnOffRule)),
  );
}
