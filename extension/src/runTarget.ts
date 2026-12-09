// The dbt target each scratch SQL file runs on: chosen per file, shown in the status bar while the file is in
// front, and asked about before the first run on a host, port and user. The editor's own target does not change.

import * as os from "node:os";
import * as path from "node:path";
import * as vscode from "vscode";
import type { AcceptedTarget } from "./generated/AcceptedTarget";
import type { ConnectionTarget } from "./generated/ConnectionTarget";
import { RUN_TARGET } from "./generated/methods";
import type { RunTargetParams } from "./generated/RunTargetParams";
import type { LiveMode } from "./live";
import { readProfileTargets } from "./profiles";
import type { ProjectServer, Projects } from "./projects";
import { otherRunTarget, readingTarget, runConsentPrompt, runTargetItems, runTargetRefusal, runTargetText, runTargetTooltip } from "./runTargetText";

/** Workspace state: by file URI, the target chosen for it. Untitled files keep theirs while open. */
const CHOSEN = "dbtS2.runTargets";

export const CHOOSE_RUN_TARGET = "dbtS2.chooseRunTarget";

/** A menu or code lens passes a URI; the palette passes nothing. */
function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}

export class RunTargets implements vscode.Disposable {
  private readonly item = vscode.window.createStatusBarItem("dbtS2.runTarget", vscode.StatusBarAlignment.Left, 9);
  private readonly untitled = new Map<string, string>();
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly projects: Projects,
    private readonly workspaceState: vscode.Memento,
    private readonly live: LiveMode,
  ) {
    this.item.name = "dbt S2 SQL target";
    this.item.command = CHOOSE_RUN_TARGET;
    this.disposables.push(
      projects.onDidChange(() => this.render()),
      projects.onDidChangeLine(() => this.render()),
      vscode.window.onDidChangeActiveTextEditor(() => this.render()),
      vscode.workspace.onDidCloseTextDocument((doc) => this.untitled.delete(doc.uri.toString())),
      vscode.commands.registerCommand(CHOOSE_RUN_TARGET, (arg?: unknown) => this.choose(uriOf(arg))),
    );
    this.render();
  }

  /** The target chosen for the file; undefined: the editor's. */
  chosen(uri: vscode.Uri): string | undefined {
    const key = uri.toString();
    if (uri.scheme !== "file") return this.untitled.get(key);
    return this.workspaceState.get<Record<string, string>>(CHOSEN, {})[key];
  }

  private async remember(uri: vscode.Uri, target: string): Promise<void> {
    const key = uri.toString();
    if (uri.scheme !== "file") {
      if (target) this.untitled.set(key, target);
      else this.untitled.delete(key);
      return;
    }
    const all = { ...this.workspaceState.get<Record<string, string>>(CHOSEN, {}) };
    if (target) all[key] = target;
    else delete all[key];
    await this.workspaceState.update(CHOSEN, all);
  }

  /** The target the editor compiles with, as the server resolved it; else as the settings name it. */
  editorTarget(server: ProjectServer): string | undefined {
    const resolved = server.status?.connection.target;
    if (resolved) return resolved;
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const setting = config.get<string>("target")?.trim();
    return setting || readProfileTargets(server.projectDir, config.get<string>("profilesDir"), server.folder.uri.fsPath, os.homedir()).defaultTarget;
  }

  /** The target a run of the file asks for, when it is not the editor's. */
  otherTarget(server: ProjectServer, uri: vscode.Uri): string | undefined {
    return otherRunTarget(this.chosen(uri), this.editorTarget(server));
  }

  /**
   * Where a run on `target` connects, once the user said yes to that host, port and user (now or before);
   * undefined when they said no. Throws with the reason when it cannot run there.
   */
  async accept(server: ProjectServer, target: string, token: vscode.CancellationToken): Promise<AcceptedTarget | undefined> {
    const params: RunTargetParams = { target };
    const described = await vscode.window.withProgress(
      { location: vscode.ProgressLocation.Window, title: readingTarget(target) },
      () => server.request<ConnectionTarget>(RUN_TARGET, params, token),
    );
    if (token.isCancellationRequested) throw new vscode.CancellationError();
    if (described.kind !== "ready") throw new Error(runTargetRefusal(target, described) ?? `Cannot run on target ${target}.`);
    if (!(await this.live.consentTo(described, runConsentPrompt(described)))) return undefined;
    return { host: described.host, port: described.port, user: described.user };
  }

  /** Asks which target the file runs on; true once one was chosen. */
  async choose(uri: vscode.Uri | undefined): Promise<boolean> {
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === uri?.toString());
    const route = this.projects.routeFor(document);
    if (!uri || !route?.scratch) {
      void vscode.window.showInformationMessage("dbt S2 chooses a target for scratch SQL: open a .sql file that is no model of a dbt project first.");
      return false;
    }
    const server = route.server;
    const editorTarget = this.editorTarget(server);
    const chosen = this.chosen(uri);
    const profilesDir = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("profilesDir");
    const { targets } = readProfileTargets(server.projectDir, profilesDir, server.folder.uri.fsPath, os.homedir());
    const name = uri.scheme === "file" ? path.basename(uri.fsPath) : uri.path;
    const picked = await vscode.window.showQuickPick(runTargetItems(targets, editorTarget, chosen), {
      title: `dbt S2: run ${name} on target`,
      placeHolder: "Statements of this file run on this target. The editor's own target stays as it is.",
    });
    if (!picked) return false;
    let value = picked.value;
    if (value === undefined) {
      value = await vscode.window.showInputBox({ title: "dbt S2: target name", value: chosen ?? "" });
      if (value === undefined) return false;
    }
    await this.remember(uri, otherRunTarget(value, editorTarget) ?? "");
    this.render();
    return true;
  }

  private render(): void {
    const document = vscode.window.activeTextEditor?.document;
    const route = this.projects.routeFor(document);
    if (!document || !route?.scratch) {
      this.item.hide();
      return;
    }
    const chosen = this.chosen(document.uri);
    const editorTarget = this.editorTarget(route.server);
    this.item.text = runTargetText(chosen, editorTarget);
    this.item.tooltip = runTargetTooltip(chosen, editorTarget);
    this.item.accessibilityInformation = { label: `dbt S2 SQL target: ${this.item.text.replace(/\$\([^)]+\)\s?/g, "")}`, role: "button" };
    this.item.show();
  }

  dispose(): void {
    this.item.dispose();
    for (const d of this.disposables) d.dispose();
  }
}
