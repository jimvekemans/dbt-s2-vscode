// Live mode commands: go live (after consent), go offline, sync the warehouse columns.

import * as os from "node:os";
import * as vscode from "vscode";
import { downloadError, type Binaries } from "./binaries";
import { DRIVER_PROGRESS_TITLE, downloadPercent, driverDownloadProblem } from "./binaryText";
import type { ConnectionTarget } from "./generated/ConnectionTarget";
import type { GoLiveResult } from "./generated/GoLiveResult";
import { CONNECTION_TARGET, GO_LIVE, GO_OFFLINE, SYNC_CATALOG } from "./generated/methods";
import type { SyncCatalogResult } from "./generated/SyncCatalogResult";
import {
  consentPrompt,
  goLiveParams,
  isConsented,
  NOT_LIVE,
  refusalText,
  resumeDecision,
  syncNotice,
  syncReportTitle,
  withConsent,
} from "./liveText";
import type { ProjectServer, Projects } from "./projects";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { expandPath } from "./serverPath";

/** Global state only: a workspace cannot carry a consent. */
const CONSENTS = "dbtS2.live.consents";

type Ready = Extract<ConnectionTarget, { kind: "ready" }>;

/** Whether the columns a connection read are shown (a report tab and a notice) or only logged. */
enum Report {
  Show,
  Quiet,
}

function messageOf(error: unknown): string {
  return (error as Error)?.message ?? String(error);
}

export class LiveMode implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  private readonly busy = new Set<ProjectServer>();

  constructor(
    private readonly projects: Projects,
    private readonly reports: ReportDocuments,
    private readonly globalState: vscode.Memento,
    private readonly binaries: Binaries,
  ) {
    this.disposables.push(
      vscode.commands.registerCommand("dbtS2.goLive", () => this.withServer((s) => this.goLive(s))),
      // Not held back by a live action that goes on: the server goes offline after a go-live it is still answering.
      vscode.commands.registerCommand("dbtS2.goOffline", async () => {
        const server = await this.projects.choose();
        if (server) await this.goOffline(server);
      }),
      vscode.commands.registerCommand("dbtS2.syncCatalog", () => this.withServer((s) => this.syncCatalog(s))),
      projects.onDidRestart(({ server, restart }) => void this.resumeLive(server, restart)),
    );
  }

  private async withServer(run: (server: ProjectServer) => Promise<void>): Promise<void> {
    const server = await this.projects.choose();
    if (server) await this.once(server, () => run(server));
  }

  /** One live action per project at a time; notifications are not awaited inside it. */
  private async once(server: ProjectServer, run: () => Promise<void>): Promise<void> {
    if (this.busy.has(server)) return;
    this.busy.add(server);
    try {
      await run();
    } finally {
      this.busy.delete(server);
    }
  }

  /** Goes live for a preview; true when live afterwards. */
  async goLiveFor(server: ProjectServer): Promise<boolean> {
    await this.once(server, () => this.goLive(server));
    return server.status?.connection.phase === "live";
  }

  private async goLive(server: ProjectServer): Promise<void> {
    this.projects.userActedOnConnection(server);
    let target: ConnectionTarget;
    try {
      target = await server.request<ConnectionTarget>(CONNECTION_TARGET);
    } catch (error) {
      return this.fail(server, messageOf(error), () => this.goLive(server));
    }
    if (target.kind !== "ready") {
      const refusal = refusalText(target) ?? "";
      this.log(server, refusal);
      void vscode.window.showErrorMessage(refusal);
      return;
    }
    if (!(await this.consentTo(target, consentPrompt(target)))) return;
    await this.connect(server, target, Report.Show);
  }

  /**
   * A project that was live when dbt S2 restarted its server (`restart`) is live again on the same target where the user
   * said yes to; nothing else comes live.
   */
  private async resumeLive(server: ProjectServer, restart: number): Promise<void> {
    // No live action is held while the project is read: the user's Go live, Go offline or Sync go ahead, and the first two cancel this.
    if (!(await this.waitUntilRead(server))) {
      if (this.projects.takeLiveBeforeRestart(server, restart)) this.log(server, "stays offline after the restart: the project was not read.");
      return;
    }
    await this.once(server, async () => {
      try {
        if (server.status?.connection.phase === "live") return;
        const target = await server.request<ConnectionTarget>(CONNECTION_TARGET);
        // Taken after the last wait, just before connecting: the user's choice until here wins.
        const owed = this.projects.takeLiveBeforeRestart(server, restart);
        if (!owed) return;
        const decision = resumeDecision(this.globalState.get<string[]>(CONSENTS, []), target, server.name, owed.liveOn, server.status?.connection.target ?? null);
        if (decision.kind === "other-target") return;
        if (decision.kind === "stay-offline") {
          this.log(server, decision.message);
          void vscode.window.showWarningMessage(decision.message);
          return;
        }
        if (target.kind === "ready") await this.connect(server, target, Report.Quiet);
      } catch (error) {
        this.log(server, `stays offline after the restart: ${messageOf(error)}`);
      }
    });
    // Busy, or it stopped early: nothing is owed to this restart any more.
    this.projects.takeLiveBeforeRestart(server, restart);
  }

  /** True once the server has read the project; false when it could not, or not in five minutes. */
  private waitUntilRead(server: ProjectServer): Promise<boolean> {
    return new Promise((resolve) => {
      const finish = (read: boolean) => {
        listener.dispose();
        clearTimeout(timer);
        resolve(read);
      };
      const check = () => {
        if (server.status?.phase === "ready") finish(true);
        else if (server.status?.phase === "error" || server.state.kind === "failed" || server.state.kind === "missing") finish(false);
      };
      const listener = server.onDidChange(check);
      const timer = setTimeout(() => finish(false), 5 * 60_000);
      check();
    });
  }

  /** The driver, the connection and what it read; `report`: whether the sync opens its report and a notice. */
  private async connect(server: ProjectServer, target: Ready, report: Report): Promise<void> {
    const driver = await this.driverFile(server);
    if (!driver) return;
    const params = goLiveParams(target, driver.path);
    let result: GoLiveResult;
    try {
      result = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Window, title: `dbt S2: going live on ${target.host}:${target.port}` },
        () => server.request<GoLiveResult>(GO_LIVE, params),
      );
    } catch (error) {
      return this.fail(server, messageOf(error), () => this.goLive(server));
    }
    if (result.connection.phase === "failed") {
      return this.fail(server, result.connection.message ?? "dbt S2 could not go live.", () => this.goLive(server));
    }
    if (result.connection.message) this.log(server, result.connection.message);
    if (result.sync && report === Report.Quiet) this.log(server, syncNotice(result.sync));
    else if (result.sync) await this.showSync(server, result.sync);
    else if (result.syncError) this.fail(server, result.syncError, () => this.syncCatalog(server));
  }

  /**
   * True once the user said yes to connecting to this host, port and user, now or before: going live and running
   * a statement on another target share the answer.
   */
  async consentTo(target: Ready, prompt: { message: string; detail: string; button: string }): Promise<boolean> {
    const accepted = this.globalState.get<string[]>(CONSENTS, []);
    if (isConsented(accepted, target)) return true;
    const answer = await vscode.window.showInformationMessage(prompt.message, { modal: true, detail: prompt.detail }, prompt.button);
    if (answer !== prompt.button) return false;
    await this.globalState.update(CONSENTS, withConsent(accepted, target));
    return true;
  }

  /** The driver file to name to the server (none: it finds one itself), after fetching it if needed; undefined to stop. */
  private async driverFile(server: ProjectServer): Promise<{ path?: string } | undefined> {
    const setting = vscode.workspace.getConfiguration("dbtS2").get<string>("live.driverPath")?.trim();
    const choice = this.binaries.driverFor(setting?.startsWith("~") ? expandPath(setting, os.homedir(), os.homedir()) : setting, server.serverPath);
    switch (choice.kind) {
      case "given":
        return { path: choice.path };
      case "found":
      case "none":
        return {};
      case "off":
        this.log(server, choice.problem);
        void vscode.window.showErrorMessage(choice.problem);
        return undefined;
      case "managed":
        return choice.download ? this.downloadDriver(server) : { path: choice.path };
    }
  }

  private async downloadDriver(server: ProjectServer): Promise<{ path: string } | undefined> {
    this.log(server, "downloading the SingleStore driver.");
    try {
      const path = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title: DRIVER_PROGRESS_TITLE, cancellable: true },
        (progress, token) => {
          const controller = new AbortController();
          token.onCancellationRequested(() => controller.abort());
          return this.binaries.ensureDriver(controller.signal, (p) => {
            const percent = downloadPercent(p.received, p.total);
            if (percent !== undefined) progress.report({ message: `${percent}%` });
          });
        },
      );
      return { path };
    } catch (error) {
      const failure = downloadError(error);
      if (failure.kind === "cancelled") this.log(server, "the download of the driver was cancelled.");
      else this.fail(server, driverDownloadProblem(failure), () => this.goLive(server));
      return undefined;
    }
  }

  private async goOffline(server: ProjectServer): Promise<void> {
    this.projects.userActedOnConnection(server);
    // While dbt S2 restarts it, a server holds no connection: going offline is done.
    if (!server.running) return this.log(server, "offline.");
    try {
      await server.request(GO_OFFLINE);
      this.log(server, "offline.");
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async syncCatalog(server: ProjectServer): Promise<void> {
    if (server.status?.connection.phase !== "live") {
      const goLive = "Go Live";
      void vscode.window.showInformationMessage(NOT_LIVE, goLive).then((answer) => {
        if (answer === goLive) void this.once(server, () => this.goLive(server));
      });
      return;
    }
    let sync: SyncCatalogResult;
    try {
      sync = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Window, title: "dbt S2: reading warehouse columns" },
        () => server.request<SyncCatalogResult>(SYNC_CATALOG),
      );
    } catch (error) {
      return this.fail(server, messageOf(error), () => this.syncCatalog(server));
    }
    await this.showSync(server, sync);
  }

  private async showSync(server: ProjectServer, sync: SyncCatalogResult): Promise<void> {
    const show = () => this.reports.show(syncReportTitle(server.name), sync.markdown, server.projectDir);
    const notice = syncNotice(sync);
    this.log(server, notice);
    await show();
    const button = "Show report";
    void vscode.window.showInformationMessage(notice, button).then((answer) => (answer === button ? show() : undefined));
  }

  private fail(server: ProjectServer, message: string, retry: () => Promise<void>): void {
    this.log(server, message);
    const showLog = "Show Log";
    const again = "Retry";
    void vscode.window.showErrorMessage(message, showLog, again).then((answer) => {
      if (answer === showLog) this.projects.output.show(true);
      if (answer === again) void this.once(server, retry);
    });
  }

  private log(server: ProjectServer, message: string): void {
    this.projects.output.appendLine(`[dbt S2] ${server.name}: ${message}`);
  }

  dispose(): void {
    for (const d of this.disposables) d.dispose();
  }
}
