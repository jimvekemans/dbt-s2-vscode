// The server and the SingleStore driver that the extension downloads: where they go, when they
// are fetched, and the command that fetches them.

import * as fs from "node:fs";
import * as vscode from "vscode";
import { BinaryManager, DownloadError, loadManifest, type Progress } from "./binaryManager";
import {
  DOWNLOADED,
  DOWNLOAD_PROGRESS_TITLE,
  NOTHING_TO_DOWNLOAD,
  downloadPercent,
  driverDownloadProblem,
  serverDownloadProblem,
} from "./binaryText";
import type { Projects } from "./projects";
import { chooseDriver, type DriverChoice, type Managed } from "./serverPath";

const SYSTEM_DRIVER_DIR = "/usr/local/lib/dbt";

export function downloadError(error: unknown): DownloadError {
  return error instanceof DownloadError ? error : new DownloadError("network", (error as Error)?.message ?? String(error));
}

function isFile(file: string): boolean {
  try {
    return fs.statSync(file).isFile();
  } catch {
    return false;
  }
}

export class Binaries implements vscode.Disposable {
  private readonly manager: BinaryManager | undefined;
  /** Set when the extension's `binaries.json` could not be used. */
  readonly damaged: DownloadError | undefined;
  private readonly listeners = new Set<(progress: Progress) => void>();
  private readonly disposables: vscode.Disposable[] = [];

  constructor(extensionDir: string, storageDir: string, output: vscode.OutputChannel) {
    let manager: BinaryManager | undefined;
    let damaged: DownloadError | undefined;
    try {
      const manifest = loadManifest(extensionDir);
      const target = `${process.platform}-${process.arch}`;
      if (manifest?.targets[target]) {
        manager = new BinaryManager({
          storageDir,
          manifest,
          target,
          baseUrl: () => vscode.workspace.getConfiguration("dbtS2").get<string>("server.downloadBaseUrl"),
          onProgress: (progress) => this.listeners.forEach((listener) => listener(progress)),
        });
      }
    } catch (error) {
      damaged = downloadError(error);
      output.appendLine(`[dbt S2] ${damaged.message}`);
    }
    this.manager = manager;
    this.damaged = damaged;
  }

  private autoDownload(): boolean {
    return vscode.workspace.getConfiguration("dbtS2").get<boolean>("server.autoDownload") ?? true;
  }

  /** Where the downloaded server is, or would be; undefined when this extension downloads none. */
  managedServer(): Managed | undefined {
    return this.manager && { path: this.manager.paths.server, autoDownload: this.autoDownload() };
  }

  /** The driver file to name when going live; see `chooseDriver`. */
  driverFor(setting: string | undefined, serverPath: string | undefined): DriverChoice {
    return chooseDriver({
      setting,
      serverPath,
      systemDir: SYSTEM_DRIVER_DIR,
      managed: this.manager && { path: this.manager.paths.driver, autoDownload: this.autoDownload() },
      isFile,
    });
  }

  private async download(part: "server" | "driver", signal: AbortSignal | undefined, onProgress: ((progress: Progress) => void) | undefined): Promise<string> {
    if (!this.manager) throw this.damaged ?? new DownloadError("manifest", "this extension has no list of downloads");
    if (onProgress) this.listeners.add(onProgress);
    try {
      return await this.manager.ensure(part, signal);
    } catch (error) {
      throw downloadError(error);
    } finally {
      if (onProgress) this.listeners.delete(onProgress);
    }
  }

  ensureServer(signal?: AbortSignal, onProgress?: (progress: Progress) => void): Promise<string> {
    return this.download("server", signal, onProgress);
  }

  ensureDriver(signal?: AbortSignal, onProgress?: (progress: Progress) => void): Promise<string> {
    return this.download("driver", signal, onProgress);
  }

  /** Registers `dbtS2.downloadBinaries`, which restarts the servers that were missing. */
  register(projects: Projects): void {
    this.disposables.push(vscode.commands.registerCommand("dbtS2.downloadBinaries", () => this.downloadAll(projects)));
  }

  private async downloadAll(projects: Projects): Promise<void> {
    if (!this.manager) {
      void (this.damaged ? vscode.window.showErrorMessage(serverDownloadProblem(this.damaged)) : vscode.window.showInformationMessage(NOTHING_TO_DOWNLOAD));
      return;
    }
    let part: "server" | "driver" = "server";
    try {
      await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title: DOWNLOAD_PROGRESS_TITLE, cancellable: true },
        async (progress, token) => {
          const controller = new AbortController();
          token.onCancellationRequested(() => controller.abort());
          const report = (p: Progress) => {
            const percent = downloadPercent(p.received, p.total);
            if (percent !== undefined) progress.report({ message: `${percent}%` });
          };
          await this.ensureServer(controller.signal, report);
          part = "driver";
          await this.ensureDriver(controller.signal, report);
        },
      );
    } catch (error) {
      const failure = downloadError(error);
      if (failure.kind !== "cancelled") {
        void vscode.window.showErrorMessage(part === "server" ? serverDownloadProblem(failure) : driverDownloadProblem(failure));
      }
      return;
    }
    void vscode.window.showInformationMessage(DOWNLOADED);
    for (const server of projects.all()) {
      if (server.state.kind === "missing") await projects.restart(server);
    }
  }

  dispose(): void {
    for (const d of this.disposables) d.dispose();
  }
}
