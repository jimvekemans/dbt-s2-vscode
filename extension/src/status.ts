// The status bar item and its quick pick.

import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import * as vscode from "vscode";
import { DOWNLOADING_TOOLTIP, downloadingStatus } from "./binaryText";
import { COVERAGE, REINDEX } from "./generated/methods";
import type { CoverageSummary } from "./generated/CoverageSummary";
import { powerUserNote } from "./jinjaSql";
import { listTargets, profileName } from "./profiles";
import type { ProjectServer, Projects } from "./projects";
import { coverageMarkdown } from "./reports";
import { describeStatus, percent } from "./liveText";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { scratchLine } from "./scratch";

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
      projects.onDidChangeLine(() => this.render()),
      vscode.extensions.onDidChange(() => this.render()),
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
    const server = await this.projects.choose();
    if (!server) return;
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
    } else if (state.kind === "downloading") {
      this.item.text = downloadingStatus(state.percent);
      tooltip.appendText(DOWNLOADING_TOOLTIP);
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
      const view = describeStatus(status);
      this.item.text = view.text;
      if (view.background) this.item.backgroundColor = new vscode.ThemeColor(`statusBarItem.${view.background}Background`);
      if (status.placeholders.length > 0 && status.phase !== "error" && status.phase !== "packagesMissing") {
        this.item.text += " $(warning)";
      }
      view.paragraphs.forEach((paragraph, i) => {
        if (i > 0) tooltip.appendMarkdown("\n\n");
        tooltip.appendText(paragraph);
      });
      if (status.placeholders.length > 0) {
        tooltip.appendMarkdown("\n\n$(warning) **Missing environment variables**, given a stand-in value:\n");
        for (const p of status.placeholders) tooltip.appendMarkdown(`\n- \`${p.name}\`, needed by ${p.neededBy}`);
        tooltip.appendMarkdown("\n\nSet them in `.env` or the `dbtS2.env` setting.");
      }
      if (status.staleFiles.length > 0) {
        tooltip.appendMarkdown("\n\n**Lineage older than the last save:**\n");
        for (const file of status.staleFiles.slice(0, 5)) tooltip.appendMarkdown(`\n- ${file}`);
        if (status.staleFiles.length > 5) tooltip.appendMarkdown(`\n- and ${status.staleFiles.length - 5} more`);
      }
    }
    const doc = vscode.window.activeTextEditor?.document;
    const route = this.projects.routeFor(doc);
    const formatNote = doc ? this.projects.formatNote(doc.uri.toString()) : undefined;
    if (formatNote && !this.item.text.endsWith("$(warning)")) this.item.text += " $(warning)";
    const lines = [
      route?.scratch && route.server === server ? scratchLine(server.name) : undefined,
      doc ? this.projects.analysed.line(doc.uri.toString()) : undefined,
      formatNote,
    ];
    for (const line of lines.filter((l) => l !== undefined)) {
      tooltip.appendMarkdown("\n\n");
      tooltip.appendText(line);
    }
    const note = powerUserNote(vscode.extensions.all.map((extension) => extension.id));
    if (note) {
      tooltip.appendMarkdown("\n\n");
      tooltip.appendText(note);
    }
    tooltip.appendMarkdown("\n\n---\nClick for live mode, target, reindex, coverage and log.");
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
    switch (server.status?.connection.phase) {
      case "offline":
      case "failed":
        items.push({
          label: "$(plug) Go live",
          detail: "Reads source columns from the warehouse. Asks first where it connects.",
          run: () => vscode.commands.executeCommand("dbtS2.goLive"),
        });
        if (server.status.connection.phase === "failed") {
          items.push({ label: "$(debug-disconnect) Go offline", run: () => vscode.commands.executeCommand("dbtS2.goOffline") });
        }
        break;
      case "live":
        items.push(
          { label: "$(cloud-download) Sync catalog from warehouse", run: () => vscode.commands.executeCommand("dbtS2.syncCatalog") },
          { label: "$(debug-disconnect) Go offline", run: () => vscode.commands.executeCommand("dbtS2.goOffline") },
        );
        break;
    }
    if (server.status?.connection.phase === "live" || server.status?.connection.columnsReadAt) {
      items.push({ label: "$(list-flat) Show statement log", run: () => vscode.commands.executeCommand("dbtS2.showStatementLog") });
    }
    if (server.state.kind === "missing") {
      items.push({
        label: "$(cloud-download) Download server and driver",
        detail: "Downloads the dbt S2 server and the SingleStore driver.",
        run: () => vscode.commands.executeCommand("dbtS2.downloadBinaries"),
      });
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
    await this.reports.show(`Coverage ${server.name}`, coverageMarkdown(server.name, summary), server.projectDir);
  }

  dispose(): void {
    this.item.dispose();
    for (const d of this.disposables) d.dispose();
  }
}
