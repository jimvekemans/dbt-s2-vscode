// The status bar item and its quick pick.

import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import * as vscode from "vscode";
import { COVERAGE, REINDEX } from "./generated/methods";
import type { CoverageSummary } from "./generated/CoverageSummary";
import { listTargets, profileName } from "./profiles";
import type { ProjectServer, Projects } from "./projects";
import { coverageMarkdown } from "./reports";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { plural } from "./words";

function percent(share: number): string {
  return `${(Math.floor(share * 1000) / 10).toFixed(1)}%`;
}

export class StatusBar implements vscode.Disposable {
  private readonly item = vscode.window.createStatusBarItem("dbtS2.status", vscode.StatusBarAlignment.Left, 10);
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly projects: Projects,
    private readonly reports: ReportDocuments,
  ) {
    this.item.name = "dbt S2";
    this.item.command = "dbtS2.statusMenu";
    this.disposables.push(
      projects.onDidChange(() => this.render()),
      vscode.commands.registerCommand("dbtS2.statusMenu", () => this.menu()),
      vscode.commands.registerCommand("dbtS2.reindex", () => this.withServer((s) => s.request(REINDEX))),
      vscode.commands.registerCommand("dbtS2.installPackages", () => this.withServer((s) => s.installPackages())),
      vscode.commands.registerCommand("dbtS2.showCoverage", () => this.withServer((s) => this.showCoverage(s))),
      vscode.commands.registerCommand("dbtS2.selectTarget", () => this.withServer((s) => this.selectTarget(s))),
      vscode.commands.registerCommand("dbtS2.showLog", () => projects.output.show(true)),
      vscode.commands.registerCommand("dbtS2.restartServer", () => this.withServer((s) => projects.restart(s))),
    );
    this.render();
  }

  private async withServer(run: (server: ProjectServer) => Promise<unknown>): Promise<void> {
    let server = this.projects.active();
    if (!server) {
      const all = this.projects.all();
      if (all.length === 0) {
        void vscode.window.showInformationMessage("dbt S2 found no dbt_project.yml in this workspace.");
        return;
      }
      const picked = await vscode.window.showQuickPick(
        all.map((s) => ({ label: s.name, description: vscode.workspace.asRelativePath(s.projectDir), server: s })),
        { title: "dbt S2: which project?" },
      );
      if (!picked) return;
      server = picked.server;
    }
    try {
      await run(server);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private render(): void {
    const server = this.projects.active();
    if (!server) {
      this.item.hide();
      return;
    }
    const tooltip = new vscode.MarkdownString(undefined, true);
    tooltip.supportThemeIcons = true;
    tooltip.appendMarkdown(`**dbt S2** · ${server.name}\n\n`);
    this.item.backgroundColor = undefined;
    const state = server.state;
    const status = server.status;
    if (!this.projects.isStarted(server)) {
      this.item.text = "$(circle-outline) dbt S2";
      tooltip.appendMarkdown("Starts when you open a file of this project.");
    } else if (state.kind === "missing") {
      this.item.text = "$(error) dbt S2 · server not found";
      this.item.backgroundColor = new vscode.ThemeColor("statusBarItem.errorBackground");
      tooltip.appendText(state.problem);
    } else if (state.kind === "failed") {
      this.item.text = "$(error) dbt S2 · stopped";
      this.item.backgroundColor = new vscode.ThemeColor("statusBarItem.errorBackground");
      tooltip.appendText(state.message);
    } else if (!status) {
      this.item.text = "$(loading~spin) dbt S2 · starting";
      tooltip.appendMarkdown("Starting the server.");
    } else {
      const offline = status.offline ? " · offline" : "";
      switch (status.phase) {
        case "indexing":
          this.item.text = `$(sync~spin) dbt S2 · reading${status.models > 0 ? ` ${status.models.toLocaleString("en-US")} models` : ""}`;
          break;
        case "ready":
          this.item.text = `$(check) dbt S2 · ${plural(status.models, "model")} · ${percent(status.tracedShare)} traced${offline}`;
          break;
        case "stale":
          this.item.text = `$(history) dbt S2 · ${plural(status.models, "model")} · updating${offline}`;
          break;
        case "packagesMissing":
          this.item.text = "$(package) dbt S2 · packages missing";
          this.item.backgroundColor = new vscode.ThemeColor("statusBarItem.warningBackground");
          break;
        case "error":
          this.item.text = "$(error) dbt S2 · error";
          this.item.backgroundColor = new vscode.ThemeColor("statusBarItem.errorBackground");
          break;
      }
      if (status.placeholders.length > 0 && status.phase !== "error" && status.phase !== "packagesMissing") {
        this.item.text += " $(warning)";
      }
      tooltip.appendText(status.message);
      if (status.offline) tooltip.appendMarkdown("\n\nOffline: no warehouse connection is used.");
      if (status.placeholders.length > 0) {
        tooltip.appendMarkdown("\n\n$(warning) **Missing environment variables**, given a stand-in value:\n");
        for (const p of status.placeholders) tooltip.appendMarkdown(`\n- \`${p.name}\`, needed by ${vscode.workspace.asRelativePath(p.neededBy)}`);
        tooltip.appendMarkdown("\n\nSet them in `.env` or the `dbtS2.env` setting.");
      }
      if (status.staleFiles.length > 0) {
        tooltip.appendMarkdown("\n\n**Lineage older than the last save:**\n");
        for (const file of status.staleFiles.slice(0, 5)) tooltip.appendMarkdown(`\n- ${file}`);
        if (status.staleFiles.length > 5) tooltip.appendMarkdown(`\n- and ${status.staleFiles.length - 5} more`);
      }
    }
    tooltip.appendMarkdown("\n\n---\nClick for target, reindex, coverage and log.");
    this.item.tooltip = tooltip;
    this.item.accessibilityInformation = { label: this.item.text.replace(/\$\([^)]+\)\s?/g, ""), role: "button" };
    this.item.show();
  }

  private async menu(): Promise<void> {
    const server = this.projects.active();
    if (!server) return;
    const target = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("target") || "profile default";
    type Item = vscode.QuickPickItem & { run: () => unknown };
    const items: Item[] = [];
    if (server.status?.phase === "packagesMissing") {
      items.push({ label: "$(package) Install packages", detail: "Downloads the packages in packages.yml into dbt_packages.", run: () => server.installPackages() });
    }
    items.push(
      { label: "$(target) Choose target", description: target, run: () => this.selectTarget(server) },
      { label: "$(refresh) Reindex project", run: () => server.request(REINDEX) },
      {
        label: "$(checklist) Show coverage report",
        description: server.status ? `${percent(server.status.tracedShare)} traced` : undefined,
        run: () => this.showCoverage(server),
      },
      { label: "$(output) Show log", run: () => this.projects.output.show(true) },
      { label: "$(debug-restart) Restart server", run: () => this.projects.restart(server) },
    );
    const picked = await vscode.window.showQuickPick(items, { title: `dbt S2 · ${server.name}` });
    if (!picked) return;
    try {
      await picked.run();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async selectTarget(server: ProjectServer): Promise<void> {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const current = config.get<string>("target") ?? "";
    const found = this.readTargets(server);
    type Item = vscode.QuickPickItem & { value: string | undefined };
    const items: Item[] = [
      {
        label: "Profile default",
        description: found.defaultTarget,
        picked: current === "",
        value: "",
      },
      ...found.targets.map((t) => ({ label: t, description: t === current ? "current" : undefined, value: t })),
      { label: "$(edit) Other target…", value: undefined },
    ];
    const picked = await vscode.window.showQuickPick(items, { title: "dbt S2: target to compile with" });
    if (!picked) return;
    let value = picked.value;
    if (value === undefined) {
      value = await vscode.window.showInputBox({ title: "dbt S2: target name", value: current });
      if (value === undefined) return;
    }
    await config.update("target", value.trim(), vscode.ConfigurationTarget.WorkspaceFolder);
  }

  private readTargets(server: ProjectServer): { targets: string[]; defaultTarget?: string } {
    try {
      const profile = profileName(fs.readFileSync(path.join(server.projectDir, "dbt_project.yml"), "utf8"));
      if (!profile) return { targets: [] };
      const setting = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("profilesDir")?.trim();
      const dirs = [setting ? setting.replace(/^~(?=\/|$)/, os.homedir()) : server.projectDir, path.join(os.homedir(), ".dbt")];
      for (const dir of dirs) {
        const file = path.resolve(server.folder.uri.fsPath, dir, "profiles.yml");
        if (fs.existsSync(file)) return listTargets(fs.readFileSync(file, "utf8"), profile);
      }
    } catch {
      // Fall through to typing a target name.
    }
    return { targets: [] };
  }

  private async showCoverage(server: ProjectServer): Promise<void> {
    const summary = await vscode.window.withProgress(
      { location: vscode.ProgressLocation.Window, title: "dbt S2: measuring coverage" },
      () => server.request<CoverageSummary>(COVERAGE),
    );
    await this.reports.show(`Coverage ${server.name}`, coverageMarkdown(server.name, summary));
  }

  dispose(): void {
    this.item.dispose();
    for (const d of this.disposables) d.dispose();
  }
}
