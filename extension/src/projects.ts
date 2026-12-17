// One language server per dbt project root.

import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import * as vscode from "vscode";
import {
  CloseAction,
  DidChangeWatchedFilesNotification,
  ErrorAction,
  FileChangeType,
  type ErrorHandler,
  LanguageClient,
  type LanguageClientOptions,
  LSPErrorCodes,
  RenameRequest,
  ResponseError,
  RevealOutputChannelOn,
  type ServerOptions,
  type WorkspaceEdit,
  State,
  TransportKind,
} from "vscode-languageclient/node";
import { AnalysedTexts } from "./analysed";
import { downloadError, type Binaries } from "./binaries";
import { downloadPercent, serverDownloadProblem } from "./binaryText";
import type { TextAnalysedParams } from "./generated/TextAnalysedParams";
import { CARD_COMMANDS } from "./cardCommands";
import { appliedNames, assembleEnv, envFileCandidates, ignoredNote, readEnvFiles, withoutShellOnly, type Env } from "./env";
import type { RulesOptions } from "./generated/RulesOptions";
import type { EditorOptions } from "./generated/EditorOptions";
import type { FormatDocumentParams } from "./generated/FormatDocumentParams";
import type { FormatDocumentResult } from "./generated/FormatDocumentResult";
import type { ChangePlacesParams } from "./generated/ChangePlacesParams";
import { CHANGE_PLACES, EDITOR_OPTIONS, FORMAT_DOCUMENT, INSTALL_PACKAGES, RULES_OPTIONS, SCRATCH_RUN_PROGRESS, SETTING_CHANGES_NOTHING, SHOW_RULES_COMMAND, STATUS, TEXT_ANALYSED } from "./generated/methods";
import type { SettingChangesNothing } from "./generated/SettingChangesNothing";
import type { ScratchRunProgress } from "./generated/ScratchRunProgress";
import type { StatusParams } from "./generated/StatusParams";
import { formatReaction, SaveWindow } from "./format";
import { EDITOR_SETTINGS, editorOptions, initializationOptions } from "./initOptions";
import { RULE_SETTINGS, rulesOptions, sayThatNothingChanges } from "./rulesText";
import { PanelTabs } from "./panelTabs";
import {
  PROJECT_YAML_TO_SERVER,
  regionFolders,
  routeOf,
  statementLogsFolder,
  syncFilters,
  type DocumentPlace,
  type ProjectPlace,
  type Route,
  type RouteRules,
  type SyncFilter,
} from "./scratch";
import { prepareVsCodePreview } from "./renamePreview";
import { LiveBeforeRestart, RunsInProgress } from "./restarts";
import { chooseServerPath } from "./serverPath";
import { isProjectFolderEvent } from "./watch";

export type ServerState =
  | { kind: "starting" }
  /** Fetching the server for the first time; `percent` is unknown until the length is. */
  | { kind: "downloading"; percent: number | undefined }
  | { kind: "running" }
  /** `unsupported`: no build of the server runs on this machine. */
  | { kind: "missing"; problem: string; unsupported?: boolean }
  | { kind: "failed"; message: string };

/** What a server needs from all the projects to answer formatting. */
export interface FormatHooks {
  isSaving(uri: string): boolean;
  /** The file's note in the status bar: a message, or `null` to clear it. */
  setNote(uri: string, note: string | null): void;
}

/** The code of a request the server could not answer yet (LSP `RequestFailed`): it is still indexing. */
export const REQUEST_FAILED = -32803;

export class NotRunning extends Error {
  constructor(readonly server: ProjectServer) {
    super("The dbt S2 server is not running.");
  }
}

/** What follows the folder in the pattern of a file filter. */
const GLOBS = { sql: "**/*.sql", yaml: "**/*.{yml,yaml}", sqlDirectly: "*.sql" } as const;

/** What a server's selector gained and lost since it was started, for the log. */
function selectorChange(startedWith: string, now: SyncFilter[]): string {
  const was = (JSON.parse(startedWith) as SyncFilter[]).map((filter) => JSON.stringify(filter));
  const is = now.map((filter) => JSON.stringify(filter));
  return `gained ${JSON.stringify(is.filter((filter) => !was.includes(filter)))} and lost ${JSON.stringify(was.filter((filter) => !is.includes(filter)))}.`;
}

/** The folders directly in `dir`, by path; none when it cannot be read. */
function readSubfolders(dir: string): string[] {
  try {
    return fs
      .readdirSync(dir, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => path.join(dir, entry.name))
      .sort();
  } catch {
    return [];
  }
}

function escapeGlob(text: string): string {
  return text.replace(/[[\]{}*?!]/g, "[$&]");
}

function isExecutable(file: string): boolean {
  try {
    fs.accessSync(file, fs.constants.X_OK);
    return fs.statSync(file).isFile();
  } catch {
    return false;
  }
}

export class ProjectServer implements vscode.Disposable {
  readonly name: string;
  state: ServerState = { kind: "starting" };
  status: StatusParams | undefined;
  private client: LanguageClient | undefined;
  private packagesPrompted = false;
  private readonly changed = new vscode.EventEmitter<ProjectServer>();
  readonly onDidChange = this.changed.event;
  private readonly analysed = new vscode.EventEmitter<TextAnalysedParams>();
  readonly onDidAnalyse = this.analysed.event;
  private readonly progressed = new vscode.EventEmitter<ScratchRunProgress>();
  /** A statement of a run of a selection or a file started or ended. */
  readonly onDidProgressRun = this.progressed.event;
  private readonly planned = new vscode.EventEmitter<ChangePlacesParams>();
  /** A rename the server answered leaves places to the user. */
  readonly onDidPlanChange = this.planned.event;
  /** What the newest rename leaves to the user, for its preview. */
  private plannedPlaces: ChangePlacesParams | undefined;
  /** The document selector the running client was started with. */
  filterKey: string | undefined;
  private generation = 0;
  /** Live across the client's own restarts after a crash; disposed by `stop`. */
  private watchers: vscode.Disposable[] = [];
  /** Stops a download of the server that this one waits for. */
  private downloading: AbortController | undefined;
  /** The server that was started; going live looks for the driver beside it. */
  serverPath: string | undefined;
  /** Where the server keeps its statement log, from the environment it was started with. */
  statementLogs: string | undefined;

  constructor(
    readonly projectDir: string,
    readonly folder: vscode.WorkspaceFolder,
    private readonly output: vscode.OutputChannel,
    private readonly extensionDir: string,
    private readonly binaries: Binaries,
    private readonly filters: () => SyncFilter[],
    private readonly formatting: FormatHooks,
  ) {
    this.name = path.basename(projectDir);
  }

  owns(uri: vscode.Uri): boolean {
    return uri.scheme === "file" && (uri.fsPath === this.projectDir || uri.fsPath.startsWith(this.projectDir + path.sep));
  }

  get running(): boolean {
    return this.client !== undefined && this.client.state === State.Running;
  }

  /** With a token, cancelling sends `$/cancelRequest` and the server's answer still arrives. */
  async request<R>(method: string, params?: unknown, token?: vscode.CancellationToken): Promise<R> {
    if (!this.client || !this.running) throw new NotRunning(this);
    if (token) return this.client.sendRequest<R>(method, params ?? null, token);
    return params === undefined ? this.client.sendRequest<R>(method) : this.client.sendRequest<R>(method, params);
  }

  /** A notification to the server, which answers none: not sent while the server does not run, and a failure is only logged. */
  notify(method: string, params?: unknown): void {
    if (!this.client || !this.running) return;
    this.client.sendNotification(method, params).catch((error: unknown) => {
      this.output.appendLine(`[dbt S2] ${this.name}: ${method} was not sent: ${(error as Error).message ?? String(error)}`);
    });
  }

  /** What each scope of the settings names of the rules and values, sent without a restart when one changes. */
  rulesOptions(): RulesOptions {
    const config = vscode.workspace.getConfiguration(undefined, this.folder.uri);
    return rulesOptions((setting) => config.inspect(setting), vscode.workspace.workspaceFile !== undefined);
  }

  /** The editor options of the settings, sent without a restart when they change. */
  editorOptions(): EditorOptions {
    const config = vscode.workspace.getConfiguration("dbtS2", this.folder.uri);
    return editorOptions(
      {
        modelsAsRef: config.get<boolean>("completion.modelsAsRef"),
        sqlfmtPath: config.get<string>("format.sqlfmtPath"),
        sqlfmtArgs: config.get<string[]>("format.sqlfmtArgs"),
        starColumns: config.get<boolean>("inlayHints.starColumns"),
        styleEnabled: config.get<boolean>("style.enabled"),
      },
      this.folder.uri.fsPath,
      os.homedir(),
    );
  }

  async sendEditorOptions(): Promise<void> {
    if (!this.client || !this.running) return;
    await this.client.sendNotification(EDITOR_OPTIONS, this.editorOptions());
  }

  /** Format Document and format on save: the server's verdict, shown where the user expects it. */
  private async format(document: vscode.TextDocument, token: vscode.CancellationToken): Promise<vscode.TextEdit[]> {
    const uri = document.uri.toString();
    const onSave = this.formatting.isSaving(uri);
    let result: FormatDocumentResult | undefined;
    try {
      const params: FormatDocumentParams = { uri, onSave };
      result = await this.request<FormatDocumentResult>(FORMAT_DOCUMENT, params, token);
    } catch (error) {
      // Saving goes on with the text as typed.
      this.output.appendLine(`[dbt S2] ${this.name}: formatting ${document.uri.fsPath} failed: ${(error as Error).message ?? String(error)}`);
    }
    const reaction = formatReaction(result, onSave);
    if (reaction.note !== undefined) this.formatting.setNote(uri, reaction.note);
    if (reaction.notify) void vscode.window.showWarningMessage(reaction.notify);
    if (!reaction.apply || result?.outcome !== "formatted" || !this.client) return [];
    return this.client.protocol2CodeConverter.asTextEdits(result.edits);
  }

  async sendRulesOptions(): Promise<void> {
    if (!this.client || !this.running) return;
    await this.client.sendNotification(RULES_OPTIONS, this.rulesOptions());
  }

  /** Env files this server reads, for the restart watcher. */
  envFiles(): string[] {
    const extra = vscode.workspace.getConfiguration("dbtS2", this.folder.uri).get<string>("envFile");
    return envFileCandidates(this.folder.uri.fsPath, this.projectDir, extra);
  }

  /** The environment the server reads the project with; dbt runs in it too. */
  buildEnv(): Env {
    return this.readEnv().env;
  }

  /** The environment, and the names the env files and the setting gave it. */
  private readEnv(): { env: Env; names: string[] } {
    const texts: { file: string; text: string }[] = [];
    for (const file of this.envFiles()) {
      try {
        texts.push({ file, text: fs.readFileSync(file, "utf8") });
      } catch {
        continue;
      }
    }
    const read = readEnvFiles(texts, process.env as Env);
    for (const { file, vars, ignored } of read) {
      this.output.appendLine(`[dbt S2] ${this.name}: read ${Object.keys(vars).length} variables from ${file}`);
      if (ignored.length > 0) this.output.appendLine(`[dbt S2] ${this.name}: ${ignoredNote(ignored, file)}`);
    }
    const settings = vscode.workspace.getConfiguration("dbtS2", this.folder.uri).get<Env>("env") ?? {};
    const ignored = withoutShellOnly(settings).ignored;
    if (ignored.length > 0) this.output.appendLine(`[dbt S2] ${this.name}: ${ignoredNote(ignored, "the setting dbtS2.env")}`);
    const layers = { process: process.env, files: read.map((file) => file.vars), settings };
    return { env: assembleEnv(layers), names: appliedNames(layers) };
  }

  async start(): Promise<void> {
    const generation = ++this.generation;
    this.state = { kind: "starting" };
    this.status = undefined;
    this.packagesPrompted = false;
    this.changed.fire(this);

    const config = vscode.workspace.getConfiguration("dbtS2", this.folder.uri);
    const { env, names } = this.readEnv();
    this.statementLogs = statementLogsFolder(env, os.tmpdir());
    const choice = chooseServerPath({
      setting: config.get<string>("server.path"),
      extensionDir: this.extensionDir,
      workspaceDir: this.folder.uri.fsPath,
      home: os.homedir(),
      pathVar: env.PATH,
      isExecutable,
      managed: this.binaries.managedServer(),
      unsupported: this.binaries.unsupported,
    });
    if (!choice.ok) {
      const problem = this.binaries.damaged ? serverDownloadProblem(this.binaries.damaged) : choice.problem;
      const unsupported = !this.binaries.damaged && choice.unsupported === true;
      this.state = { kind: "missing", problem, unsupported };
      this.output.appendLine(`[dbt S2] ${problem}`);
      if (unsupported) this.binaries.tellUnsupported();
      this.changed.fire(this);
      return;
    }
    this.serverPath = choice.path;
    if (choice.from === "managed" && choice.download) {
      const problem = await this.download(generation);
      if (generation !== this.generation) return;
      if (problem !== undefined) {
        this.state = { kind: "missing", problem };
        this.output.appendLine(`[dbt S2] ${this.name}: ${problem}`);
        this.changed.fire(this);
        return;
      }
      this.state = { kind: "starting" };
      this.changed.fire(this);
    }

    const options = initializationOptions(
      this.projectDir,
      this.rulesOptions(),
      {
        profilesDir: config.get<string>("profilesDir"),
        target: config.get<string>("target"),
        vars: config.get<string>("vars"),
        asYouType: config.get<boolean>("diagnostics.asYouType"),
        environmentNames: names,
      },
      this.editorOptions(),
      this.folder.uri.fsPath,
      os.homedir(),
    );
    const filters = this.filters();
    this.filterKey = JSON.stringify(filters);

    const serverOptions: ServerOptions = {
      command: choice.path,
      args: ["lsp"],
      transport: TransportKind.pipe,
      options: { env, cwd: this.projectDir },
    };
    const watcher = vscode.workspace.createFileSystemWatcher(
      new vscode.RelativePattern(this.projectDir, "**/*.{sql,yml,yaml,csv}"),
    );
    const folders = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(this.projectDir, "**"), false, true, false);
    const forwardFolder = (type: FileChangeType) => (uri: vscode.Uri) => {
      if (!isProjectFolderEvent(this.projectDir, uri.fsPath) || !client?.isRunning()) return;
      void client.sendNotification(DidChangeWatchedFilesNotification.type, { changes: [{ uri: uri.toString(), type }] });
    };
    this.watchers = [watcher, folders, folders.onDidCreate(forwardFolder(FileChangeType.Created)), folders.onDidDelete(forwardFolder(FileChangeType.Deleted))];
    let client: LanguageClient | undefined;
    // The client restarts a server that dies; say so once, instead of nothing.
    let fallback: ErrorHandler | undefined;
    const defaults = () => (fallback ??= client!.createDefaultErrorHandler());
    const errorHandler: ErrorHandler = {
      // A read error (no count) comes with the process dying: leave it to `closed`, which
      // restarts; the default would shut the client down for good.
      error: (error, message, count) =>
        count === undefined ? { action: ErrorAction.Continue, handled: true } : defaults().error(error, message, count),
      closed: async () => {
        const result = await defaults().closed();
        if (result.action === CloseAction.Restart && generation === this.generation) {
          this.output.appendLine(`[dbt S2] ${this.name}: the server stopped unexpectedly; restarting it.`);
          void this.notifyRestarted();
          return { ...result, handled: true };
        }
        return result;
      },
    };
    const clientOptions: LanguageClientOptions = {
      errorHandler,
      // Files by path, so `sql` and `jinja-sql` language ids both work.
      documentSelector: filters.map((f) =>
        f.scheme === "file" ? { scheme: "file", pattern: `${escapeGlob(f.under)}/${GLOBS[f.files]}` } : { scheme: "untitled", language: f.language },
      ),
      workspaceFolder: this.folder,
      outputChannel: this.output,
      revealOutputChannelOn: RevealOutputChannelOn.Never,
      initializationOptions: options,
      markdown: { isTrusted: { enabledCommands: CARD_COMMANDS } },
      middleware: {
        provideDocumentFormattingEdits: (document, _options, token) => this.format(document, token),
        provideRenameEdits: (document, position, newName, token) => this.rename(document, position, newName, token),
      },
      synchronize: { fileEvents: watcher },
      initializationFailedHandler: (error) => {
        this.output.appendLine(`[dbt S2] ${this.name}: the server failed to start: ${String(error)}`);
        return false;
      },
    };
    this.output.appendLine(`[dbt S2] ${this.name}: starting ${choice.path} (${choice.from}) for ${this.projectDir}`);
    client = new LanguageClient("dbtS2", `dbt S2 (${this.name})`, serverOptions, clientOptions);
    this.client = client;
    client.onNotification(STATUS, (status: StatusParams) => {
      if (generation !== this.generation) return;
      this.status = status;
      this.changed.fire(this);
      if (status.phase === "packagesMissing") void this.promptPackages();
    });
    client.onNotification(TEXT_ANALYSED, (params: TextAnalysedParams) => {
      if (generation === this.generation) this.analysed.fire(params);
    });
    client.onNotification(SCRATCH_RUN_PROGRESS, (params: ScratchRunProgress) => {
      if (generation === this.generation) this.progressed.fire(params);
    });
    client.onNotification(SETTING_CHANGES_NOTHING, (params: SettingChangesNothing) => {
      if (generation !== this.generation) return;
      this.output.appendLine(`[dbt S2] ${this.name}: ${params.message}`);
      const show = (message: string, ...buttons: string[]) => vscode.window.showInformationMessage(message, ...buttons);
      void sayThatNothingChanges(params.message, show, () => vscode.commands.executeCommand(SHOW_RULES_COMMAND, this.projectDir));
    });
    client.onNotification(CHANGE_PLACES, (params: ChangePlacesParams) => {
      if (generation !== this.generation) return;
      this.plannedPlaces = params;
      this.planned.fire(params);
    });
    client.onDidChangeState((event) => {
      if (generation !== this.generation) return;
      if (event.newState === State.Running) this.state = { kind: "running" };
      else if (event.newState === State.Stopped && this.state.kind !== "missing")
        this.state = { kind: "failed", message: "The dbt S2 server stopped. Show the log to see why, then run dbt S2: Restart Server." };
      this.changed.fire(this);
    });
    try {
      await client.start();
    } catch (error) {
      if (generation !== this.generation) return;
      this.disposeWatchers();
      this.state = { kind: "failed", message: `The dbt S2 server could not start: ${(error as Error).message ?? String(error)}` };
      this.changed.fire(this);
      return;
    }
  }

  /** Fetches the server; the problem to show when it could not be, else undefined. */
  private async download(generation: number): Promise<string | undefined> {
    const controller = new AbortController();
    this.downloading = controller;
    this.state = { kind: "downloading", percent: undefined };
    this.changed.fire(this);
    this.output.appendLine(`[dbt S2] ${this.name}: downloading the server`);
    try {
      await this.binaries.ensureServer(controller.signal, (progress) => {
        const percent = downloadPercent(progress.received, progress.total);
        if (generation !== this.generation || this.state.kind !== "downloading" || this.state.percent === percent) return;
        this.state = { kind: "downloading", percent };
        this.changed.fire(this);
      });
      return undefined;
    } catch (error) {
      const failure = downloadError(error);
      this.output.appendLine(`[dbt S2] ${this.name}: ${failure.message}`);
      return serverDownloadProblem(failure);
    } finally {
      if (this.downloading === controller) this.downloading = undefined;
    }
  }

  /** An edit the server planned, as VS Code previews it: its group checked, nothing written until Apply. */
  async toPreviewEdit(edit: WorkspaceEdit, note: string): Promise<vscode.WorkspaceEdit | undefined> {
    return this.client?.protocol2CodeConverter.asWorkspaceEdit(prepareVsCodePreview(edit, undefined, note));
  }

  /** An edit the server planned, as VS Code makes it at once: nothing is previewed. */
  async toWorkspaceEdit(edit: WorkspaceEdit): Promise<vscode.WorkspaceEdit | undefined> {
    return this.client?.protocol2CodeConverter.asWorkspaceEdit(edit);
  }

  /** The server's rename, previewed as VS Code shows it; a refusal is shown in place. */
  private async rename(
    document: vscode.TextDocument,
    position: vscode.Position,
    newName: string,
    token: vscode.CancellationToken,
  ): Promise<vscode.WorkspaceEdit | null> {
    const client = this.client;
    if (!client) return null;
    this.plannedPlaces = undefined;
    const params = {
      textDocument: client.code2ProtocolConverter.asTextDocumentIdentifier(document),
      position: client.code2ProtocolConverter.asPosition(position),
      newName,
    };
    let edit;
    try {
      edit = await client.sendRequest(RenameRequest.type, params, token);
    } catch (error) {
      if (error instanceof ResponseError && error.code === LSPErrorCodes.RequestCancelled) return null;
      throw new Error(error instanceof Error ? error.message : String(error));
    }
    if (!edit || token.isCancellationRequested) return null;
    return client.protocol2CodeConverter.asWorkspaceEdit(prepareVsCodePreview(edit, this.plannedPlaces), token);
  }

  private disposeWatchers(): void {
    for (const watcher of this.watchers) watcher.dispose();
    this.watchers = [];
  }

  private async notifyRestarted(): Promise<void> {
    const showLog = "Show Log";
    const answer = await vscode.window.showWarningMessage(
      `dbt S2 (${this.name}): the server stopped unexpectedly and was restarted.`,
      showLog,
    );
    if (answer === showLog) this.output.show(true);
  }

  private async promptPackages(): Promise<void> {
    if (this.packagesPrompted) return;
    this.packagesPrompted = true;
    const install = "Install packages";
    const answer = await vscode.window.showInformationMessage(
      `dbt S2 needs the packages of ${this.name} to trace its lineage. Install them now? This downloads the packages in packages.yml into dbt_packages, as dbt deps does.`,
      install,
      "Not now",
    );
    if (answer === install) await this.installPackages();
  }

  async installPackages(): Promise<void> {
    try {
      await this.request(INSTALL_PACKAGES);
    } catch (error) {
      void vscode.window.showErrorMessage(`dbt S2 could not install packages: ${(error as Error).message}`);
    }
  }

  async stop(): Promise<void> {
    this.generation++;
    this.downloading?.abort();
    this.disposeWatchers();
    const client = this.client;
    this.client = undefined;
    if (client) {
      try {
        await client.stop(5000);
      } catch {
        // Already stopped or never started.
      }
    }
  }

  async restart(): Promise<void> {
    await this.stop();
    await this.start();
  }

  dispose(): void {
    void this.stop();
    this.changed.dispose();
    this.analysed.dispose();
    this.progressed.dispose();
  }
}

/** The settings a server is started with; live and panel settings are read when used. */
const SERVER_SETTINGS = ["target", "profilesDir", "vars", "env", "envFile", "server.path", "diagnostics.asYouType"];

/** A server that is missing starts again when one of these changes. */
const DOWNLOAD_SETTINGS = ["server.autoDownload", "server.downloadBaseUrl"];

function affectsServer(event: vscode.ConfigurationChangeEvent, scope: vscode.Uri): boolean {
  return SERVER_SETTINGS.some((key) => event.affectsConfiguration(`dbtS2.${key}`, scope));
}

const IGNORED_DIRS = "**/{dbt_packages,dbt_internal_packages,node_modules,target,.venv,venv,logs}/**";

export class Projects implements vscode.Disposable {
  private readonly servers = new Map<string, ProjectServer>();
  private readonly changed = new vscode.EventEmitter<ProjectServer | undefined>();
  readonly onDidChange = this.changed.event;
  /** For the end-to-end tests: whether YAML completion can be asked for. */
  readonly sendsYaml = PROJECT_YAML_TO_SERVER;
  readonly panelTabs = new PanelTabs((key, value) => vscode.commands.executeCommand("setContext", key, value));
  /** The newest outcome per open document, from every server. */
  readonly analysed = new AnalysedTexts();
  private readonly analysedEvent = new vscode.EventEmitter<TextAnalysedParams>();
  readonly onDidAnalyse = this.analysedEvent.event;
  private readonly plannedEvent = new vscode.EventEmitter<ChangePlacesParams>();
  /** A rename leaves places to the user, from any server. */
  readonly onDidPlanChange = this.plannedEvent.event;
  /** Per file: why its last format on save wrote nothing. */
  private readonly formatNotes = new Map<string, string>();
  private readonly saves = new SaveWindow();
  /** A file's tooltip line came or went. */
  private readonly lineEvent = new vscode.EventEmitter<string>();
  readonly onDidChangeLine = this.lineEvent.event;
  private readonly disposables: vscode.Disposable[] = [];
  private envWatchers: vscode.Disposable[] = [];
  private restartTimers = new Map<string, NodeJS.Timeout>();
  /** Folders a loose `.sql` file was opened in during this window: the servers' selectors name those that were not there to read. */
  private readonly openedDirs = new Set<string>();
  /** The sub-folders of the folders `regionFolders` names, read when the projects were found. */
  private subfolders = new Map<string, string[]>();
  /** Every restart dbt S2 itself made, with its reason: for the end-to-end tests and the log. */
  readonly restarts: { project: string; why: string; detail?: string }[] = [];
  /** Projects whose pending restart is for their selector: it is dropped when the selector is as it was started with. */
  private readonly selectorPending = new Set<string>();
  private readonly liveBeforeRestart = new LiveBeforeRestart();
  /** What the Results panel runs on each project. */
  readonly runs = new RunsInProgress();
  /** `restart`: the number its resume takes the "was live" note with. */
  private readonly restartedEvent = new vscode.EventEmitter<{ server: ProjectServer; restart: number }>();
  /** dbt S2 restarted the server of a live project by itself (not the user's Restart Server, not a crash); it is started again. */
  readonly onDidRestart = this.restartedEvent.event;

  constructor(
    readonly output: vscode.OutputChannel,
    private readonly extensionDir: string,
    private readonly binaries: Binaries,
  ) {
    this.disposables.push(
      vscode.workspace.onDidChangeConfiguration((event) => {
        for (const server of this.servers.values()) {
          if (server.state.kind === "missing" && DOWNLOAD_SETTINGS.some((key) => event.affectsConfiguration(`dbtS2.${key}`))) {
            this.scheduleRestart(server, "the download settings changed");
          }
          if (affectsServer(event, server.folder.uri)) this.scheduleRestart(server, "settings changed");
          else if (RULE_SETTINGS.some((key) => event.affectsConfiguration(key, server.folder.uri))) void server.sendRulesOptions();
          if (EDITOR_SETTINGS.some((key) => event.affectsConfiguration(`dbtS2.${key}`, server.folder.uri))) void server.sendEditorOptions();
        }
      }),
      vscode.window.onDidChangeActiveTextEditor((editor) => {
        if (editor) void this.ensureFor(editor.document);
        this.updateEditorContext();
        this.changed.fire(undefined);
      }),
      vscode.workspace.onDidOpenTextDocument((doc) => void this.ensureFor(doc)),
      vscode.workspace.onDidCloseTextDocument((doc) => {
        const uri = doc.uri.toString();
        const hadNote = this.formatNotes.delete(uri);
        if (this.analysed.closed(uri) || hadNote) this.lineEvent.fire(uri);
      }),
      vscode.workspace.onWillSaveTextDocument((event) => this.saves.willSave(event.document.uri.toString(), Date.now())),
      vscode.workspace.onDidSaveTextDocument((doc) => this.saves.didSave(doc.uri.toString())),
      vscode.workspace.onDidChangeWorkspaceFolders(() => void this.discover()),
    );
    const projectFiles = vscode.workspace.createFileSystemWatcher("**/dbt_project.yml");
    projectFiles.onDidCreate(() => void this.discover());
    projectFiles.onDidDelete(() => void this.discover());
    this.disposables.push(projectFiles);
  }

  all(): ProjectServer[] {
    return [...this.servers.values()];
  }

  /** The deepest project that holds the file. */
  forUri(uri: vscode.Uri | undefined): ProjectServer | undefined {
    if (!uri) return undefined;
    let best: ProjectServer | undefined;
    for (const server of this.servers.values()) {
      if (server.owns(uri) && (!best || server.projectDir.length > best.projectDir.length)) best = server;
    }
    return best;
  }

  /** Why the last format on save of a file wrote nothing, until it formats or closes. */
  formatNote(uri: string): string | undefined {
    return this.formatNotes.get(uri);
  }

  private setFormatNote(uri: string, note: string | null): void {
    if ((this.formatNotes.get(uri) ?? null) === note) return;
    if (note === null) this.formatNotes.delete(uri);
    else this.formatNotes.set(uri, note);
    this.lineEvent.fire(uri);
  }

  private places(): ProjectPlace[] {
    return this.all().map((s) => ({ projectDir: s.projectDir, folderDir: s.folder.uri.fsPath, folderIndex: s.folder.index }));
  }

  private folderDirs(): string[] {
    return (vscode.workspace.workspaceFolders ?? []).map((f) => f.uri.fsPath);
  }

  private filtersOf(server: ProjectServer): SyncFilter[] {
    return syncFilters(server.projectDir, this.places(), this.folderDirs(), PROJECT_YAML_TO_SERVER, [...this.openedDirs], (dir) => this.subfolders.get(dir) ?? []);
  }

  /** The statement logs are where this window's environment and each server's put them. */
  private routeRules(): RouteRules {
    const folders = [statementLogsFolder(process.env, os.tmpdir()), ...this.all().map((s) => s.statementLogs)];
    return { statementLogsIn: folders.filter((folder) => folder !== undefined) };
  }

  /** The folder of a loose file; no other file names a folder. */
  private noteOpened(doc: vscode.TextDocument): void {
    if (doc.uri.scheme !== "file") return;
    const place: DocumentPlace = { scheme: "file", file: doc.uri.fsPath, languageId: doc.languageId };
    if (doc.uri.fsPath.endsWith(".sql") && routeOf(place, this.places(), this.routeRules())?.scratch) this.openedDirs.add(path.dirname(doc.uri.fsPath));
  }

  /** A server restarts when its selector changed: the projects of the window, or a loose file opened in a new folder. */
  private restartWhereSelectorChanged(why: string): void {
    for (const server of this.servers.values()) {
      const now = this.filtersOf(server);
      if (server.filterKey === undefined) continue;
      if (server.filterKey !== JSON.stringify(now)) this.scheduleRestart(server, why, selectorChange(server.filterKey, now));
      // The window changes in steps (a folder is added, then its projects are found): what looked changed in between is not.
      else if (this.selectorPending.delete(server.projectDir)) clearTimeout(this.restartTimers.get(server.projectDir));
    }
  }

  /**
   * The one server an open document is sent to, and whether it is scratch SQL there: SQL that is no file of
   * a project, or a file of the project that the server runs statement by statement.
   */
  routeFor(doc: vscode.TextDocument | undefined): { server: ProjectServer; scratch: boolean } | undefined {
    if (!doc) return undefined;
    const place: DocumentPlace = { scheme: doc.uri.scheme, file: doc.uri.scheme === "file" ? doc.uri.fsPath : "", languageId: doc.languageId };
    const route: Route | undefined = routeOf(place, this.places(), this.routeRules());
    const server = route && this.servers.get(route.projectDir);
    return server && route ? { server, scratch: route.scratch || this.analysed.isScratch(doc.uri.toString()) } : undefined;
  }

  /** The project of the active editor (its scratch SQL included), else the only project. */
  active(): ProjectServer | undefined {
    const doc = vscode.window.activeTextEditor?.document;
    const found = this.routeFor(doc)?.server ?? this.forUri(doc?.uri);
    if (found) return found;
    return this.servers.size === 1 ? [...this.servers.values()][0] : undefined;
  }

  async discover(): Promise<void> {
    const files = await vscode.workspace.findFiles("**/dbt_project.yml", IGNORED_DIRS);
    const dirs = new Set(files.map((file) => path.dirname(file.fsPath)));
    for (const [dir, server] of this.servers) {
      if (!dirs.has(dir)) {
        server.dispose();
        this.servers.delete(dir);
      }
    }
    for (const dir of dirs) {
      if (this.servers.has(dir)) continue;
      const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(dir));
      if (!folder) continue;
      const server: ProjectServer = new ProjectServer(dir, folder, this.output, this.extensionDir, this.binaries, () => this.filtersOf(server), {
        isSaving: (uri) => this.saves.isSaving(uri, Date.now()),
        setNote: (uri, note) => this.setFormatNote(uri, note),
      });
      server.onDidChange((s) => this.changed.fire(s));
      server.onDidAnalyse((params) => {
        const wasScratch = this.analysed.isScratch(params.uri);
        const lineChanged = this.analysed.note(params);
        const scratchChanged = this.analysed.isScratch(params.uri) !== wasScratch;
        if (scratchChanged && vscode.window.activeTextEditor?.document.uri.toString() === params.uri) this.updateEditorContext();
        if (lineChanged || scratchChanged) this.lineEvent.fire(params.uri);
        this.analysedEvent.fire(params);
      });
      server.onDidPlanChange((params) => this.plannedEvent.fire(params));
      this.servers.set(dir, server);
    }
    // Which server gets scratch SQL depends on all the projects.
    this.subfolders = new Map(regionFolders(this.places(), this.folderDirs()).map((dir) => [dir, readSubfolders(dir)]));
    for (const doc of vscode.workspace.textDocuments) this.noteOpened(doc);
    this.restartWhereSelectorChanged("the projects of the workspace changed");
    await vscode.commands.executeCommand("setContext", "dbtS2.active", this.servers.size > 0);
    await this.panelTabs.offer(this.servers.size > 0);
    this.updateEditorContext();
    this.watchEnvFiles();
    // A single project starts right away; with several, each starts when one of its files opens.
    if (this.servers.size === 1) await this.ensureStarted([...this.servers.values()][0]);
    for (const editor of vscode.window.visibleTextEditors) await this.ensureFor(editor.document);
    this.changed.fire(undefined);
  }

  private readonly started = new Set<ProjectServer>();

  private async ensureStarted(server: ProjectServer): Promise<void> {
    if (this.started.has(server)) return;
    this.started.add(server);
    const starting = server.start();
    // A first download of the server can take a while: activation does not wait for it.
    if (server.state.kind === "downloading") {
      starting.catch((error) => this.output.appendLine(`[dbt S2] ${server.name}: the server could not start: ${(error as Error)?.message ?? String(error)}`));
      return;
    }
    await starting;
  }

  async ensureFor(doc: vscode.TextDocument): Promise<void> {
    this.noteOpened(doc);
    const server = this.routeFor(doc)?.server ?? this.forUri(doc.uri);
    if (server) await this.ensureStarted(server);
    this.restartWhereSelectorChanged("a SQL file was opened in a folder the server did not read yet");
  }

  isStarted(server: ProjectServer): boolean {
    return this.started.has(server);
  }

  private watchEnvFiles(): void {
    for (const watcher of this.envWatchers) watcher.dispose();
    this.envWatchers = [];
    for (const server of this.servers.values()) {
      for (const file of server.envFiles()) {
        const watcher = vscode.workspace.createFileSystemWatcher(
          new vscode.RelativePattern(vscode.Uri.file(path.dirname(file)), path.basename(file)),
        );
        const restart = () => this.scheduleRestart(server, `${path.basename(file)} changed`);
        watcher.onDidChange(restart);
        watcher.onDidCreate(restart);
        watcher.onDidDelete(restart);
        this.envWatchers.push(watcher);
      }
    }
  }

  private scheduleRestart(server: ProjectServer, why: string, detail?: string): void {
    if (!this.started.has(server)) return;
    clearTimeout(this.restartTimers.get(server.projectDir));
    if (detail === undefined) this.selectorPending.delete(server.projectDir);
    else this.selectorPending.add(server.projectDir);
    this.restartTimers.set(
      server.projectDir,
      setTimeout(() => {
        this.selectorPending.delete(server.projectDir);
        const selectorAsStarted = () => server.filterKey === JSON.stringify(this.filtersOf(server));
        if (detail === undefined) return this.restartNow(server, why);
        if (selectorAsStarted()) return;
        // A restart for routing would end the project's run in the Results panel: it waits until that has ended.
        this.runs.afterRuns(server.projectDir, () => {
          if (!selectorAsStarted()) this.restartNow(server, why, detail);
        });
      }, 500),
    );
  }

  private restartNow(server: ProjectServer, why: string, detail?: string): void {
    this.restarts.push({ project: server.projectDir, why, detail });
    this.output.appendLine(`[dbt S2] ${server.name}: restarting, ${why}.${detail ? ` Its selector ${detail}` : ""}`);
    this.watchEnvFiles();
    const connection = server.status?.connection;
    const restart = this.liveBeforeRestart.restartBegins(server.projectDir, connection?.phase === "live" ? connection.target : undefined);
    void server.restart().then(
      () => {
        if (restart !== undefined) this.restartedEvent.fire({ server, restart });
      },
      (error) => {
        if (restart !== undefined) this.liveBeforeRestart.take(server.projectDir, restart);
        this.output.appendLine(`[dbt S2] ${server.name}: the server could not restart: ${(error as Error)?.message ?? String(error)}`);
      },
    );
  }

  /** The target the project was live on before this restart, once: undefined when the user acted on the connection since. */
  takeLiveBeforeRestart(server: ProjectServer, restart: number): { liveOn: string | null } | undefined {
    return this.liveBeforeRestart.take(server.projectDir, restart);
  }

  /** The user went live or offline: a restart dbt S2 made does not resume the project after that. */
  userActedOnConnection(server: ProjectServer): void {
    this.liveBeforeRestart.userActed(server.projectDir);
  }

  async restart(server: ProjectServer): Promise<void> {
    this.liveBeforeRestart.userActed(server.projectDir);
    this.started.add(server);
    await server.restart();
  }

  /** For keys that only apply in files of a dbt S2 project. */
  private updateEditorContext(): void {
    const document = vscode.window.activeTextEditor?.document;
    const inProject = this.forUri(document?.uri) !== undefined;
    void vscode.commands.executeCommand("setContext", "dbtS2.editorInProject", inProject);
    const scratch = this.routeFor(document)?.scratch === true;
    void vscode.commands.executeCommand("setContext", "dbtS2.editorScratch", scratch);
  }

  /** The project of the active editor, else one the user picks; undefined when none. */
  async choose(): Promise<ProjectServer | undefined> {
    const server = this.active();
    if (server) return server;
    const all = this.all();
    if (all.length === 0) {
      void vscode.window.showInformationMessage("dbt S2 found no dbt_project.yml in this workspace.");
      return undefined;
    }
    const picked = await vscode.window.showQuickPick(
      all.map((s) => ({ label: s.name, description: vscode.workspace.asRelativePath(s.projectDir), server: s })),
      { title: "dbt S2: which project?" },
    );
    return picked?.server;
  }

  dispose(): void {
    for (const timer of this.restartTimers.values()) clearTimeout(timer);
    for (const watcher of this.envWatchers) watcher.dispose();
    for (const d of this.disposables) d.dispose();
    for (const server of this.servers.values()) server.dispose();
    this.changed.dispose();
    this.analysedEvent.dispose();
    this.lineEvent.dispose();
    this.restartedEvent.dispose();
  }
}
