// The Modified tab: the nodes changed since a checkpoint, and buttons to run them. Git runs here;
// the server maps the changed files to nodes (dbtS2/modifiedNodes) and composes the command lines
// (dbtS2/modifiedCommand).

import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { Checkpoints, GitMissing, execGit, type Base, type Checkpoint, type Repo } from "./checkpoints";
import { readBuildArgs } from "./dbtText";
import type { DbtRuns } from "./dbtRun";
import { MODIFIED_COMMAND, MODIFIED_NODES } from "./generated/methods";
import type { ModifiedCommandParams } from "./generated/ModifiedCommandParams";
import type { ModifiedCommandResult } from "./generated/ModifiedCommandResult";
import type { ModifiedNodesResult } from "./generated/ModifiedNodesResult";
import type { ModifiedScope } from "./generated/ModifiedScope";
import {
  DEFAULT_STATE_PATH,
  DELETE_BUTTON,
  GIT_MISSING,
  INDEXING,
  NO_CHECKPOINT,
  NO_GIT,
  NO_PROJECT,
  SINCE_MERGE_BASE,
  checkpointId,
  checkpointLabel,
  deleteQuestion,
  describeManifest,
  emptyView,
  failureBody,
  isListedFile,
  isUnder,
  mergeBaseLabel,
  noBaseRef,
  nothingChanged,
  parseModifiedMessage,
  rowViews,
  runChoice,
  chainMembers,
  chainMembersOfView,
  selectionOf,
  selectionOfView,
  type Choice,
  type CommandPreview,
  type ModifiedBody,
  type ModifiedHostMessage,
  type ModifiedView,
  type SinceOption,
} from "./modifiedText";
import { NotRunning, REQUEST_FAILED, type ProjectServer, type Projects } from "./projects";
import { errorText } from "./reportDocuments";
import { Latest } from "./results";
import { SingleFlight } from "./singleFlight";
import { manifestPathOf, writeStatePath } from "./statePath";

const CHOICE_KEY = "dbtS2.modified.choice";
const DEBOUNCE_MS = 300;
const OUTCOME_ROWS = 200;
/** The play buttons whose tooltip says the command they run: one request of the server each. */
const ROW_COMMANDS = 60;

/** What the tab shows, as far as the buttons need it. */
interface Shown {
  server: ProjectServer;
  repo: Repo;
  checkpoints: Checkpoint[];
  selected: Checkpoint | undefined;
}

export class ModifiedPanel implements vscode.WebviewViewProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private shown: Shown | undefined;
  private posted: ModifiedView | undefined;
  private choice: Choice;
  private readonly latest = new Latest();
  /** One look at the project at a time, and one more behind it: a burst of saves does not stack git processes. */
  private readonly flight = new SingleFlight(() => this.look());
  private readonly checkpoints: Checkpoints;
  private timer: NodeJS.Timeout | undefined;
  /** Something changed while the tab was hidden. */
  private dirty = true;
  private lastPhase: string | undefined;
  private watched: { gitDir: string; watcher: vscode.FileSystemWatcher } | undefined;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
    private readonly runs: DbtRuns,
    private readonly workspaceState: vscode.Memento,
    checkpoints: Checkpoints = new Checkpoints(execGit),
  ) {
    this.checkpoints = checkpoints;
    this.choice = { mode: "none", verb: "build", scope: "modified", drawer: false, ...workspaceState.get<Partial<Choice>>(CHOICE_KEY, {}) };
    this.disposables.push(
      vscode.window.registerWebviewViewProvider("dbtS2.modified", this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.commands.registerCommand("dbtS2.createCheckpoint", () => this.guard(() => this.create(true))),
      vscode.commands.registerCommand("dbtS2.deleteCheckpoint", () => this.guard(() => this.deleteSelected())),
      vscode.commands.registerCommand("dbtS2.refreshModified", () => this.guard(() => this.refreshNow(true))),
      vscode.commands.registerCommand("dbtS2.changeStateFolder", () => this.guard(() => this.changeState())),
      vscode.commands.registerCommand("dbtS2.runAllModified", () => this.guard(() => this.runAll(true))),
      vscode.workspace.onDidSaveTextDocument((document) => {
        if (this.shown?.server.owns(document.uri) || this.projects.forUri(document.uri)) this.schedule();
      }),
      vscode.window.onDidChangeActiveTextEditor(() => {
        const active = this.projects.active();
        if (active && active !== this.shown?.server) this.schedule();
      }),
      vscode.workspace.onDidChangeConfiguration((event) => {
        const affects = ["dbtS2.state", "dbtS2.modified", "dbtS2.dbt.buildArgs", "dbtS2.target"];
        if (affects.some((key) => event.affectsConfiguration(key))) this.schedule();
      }),
      projects.onDidChange((server) => this.onServerChange(server)),
      runs.onDidEndRun(() => this.schedule()),
    );
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    view.webview.options = { enableScripts: true, localResourceRoots: [root] };
    view.webview.html = this.html(view.webview, root);
    view.webview.onDidReceiveMessage((raw) => {
      const message = parseModifiedMessage(raw);
      if (message) void this.guard(() => this.onMessage(message));
    });
    view.onDidChangeVisibility(() => {
      if (view.visible && (this.dirty || !this.posted)) this.schedule();
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.projects.panelTabs.viewClosed("modified");
    });
    void this.projects.panelTabs.viewOpened("modified");
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "modified.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "modified.css"));
    const csp = ["default-src 'none'", `style-src ${webview.cspSource}`, `font-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Modified</title>
</head>
<body>
<div id="root"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }

  private async guard(run: () => Promise<void>): Promise<void> {
    try {
      await run();
    } catch (error) {
      void vscode.window.showErrorMessage(error instanceof GitMissing ? GIT_MISSING : errorText(error));
    }
  }

  private post(view: ModifiedView): void {
    this.posted = view;
    // The delete button of the view's title bar is for a checkpoint, not for the merge-base.
    void vscode.commands.executeCommand("setContext", "dbtS2.checkpointSelected", view.sinceId?.startsWith("checkpoint:") ?? false);
    const message: ModifiedHostMessage = { type: "view", view };
    void this.view?.webview.postMessage(message);
  }

  private save(): void {
    void this.workspaceState.update(CHOICE_KEY, this.choice);
  }

  /** A change worth a new look: now when the tab is on screen, else when it is. */
  private schedule(): void {
    this.dirty = true;
    if (!this.view?.visible) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.guard(() => this.refresh()), DEBOUNCE_MS);
  }

  private async refreshNow(reveal: boolean): Promise<void> {
    if (reveal) await this.reveal();
    await this.refresh();
  }

  private async reveal(): Promise<void> {
    if (this.view) {
      this.view.show(true);
      return;
    }
    await this.projects.panelTabs.settled();
    await vscode.commands.executeCommand("dbtS2.modified.focus");
  }

  private onServerChange(server: ProjectServer | undefined): void {
    if (!server || server !== (this.shown?.server ?? this.projects.active())) return;
    const phase = server.status?.phase;
    const was = this.lastPhase;
    this.lastPhase = phase;
    if (phase !== was && (phase === "ready" || phase === "stale" || was === undefined)) this.schedule();
  }

  private settings(server: ProjectServer): { statePath: string; baseRef: string; buildArgs: string[] } {
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const statePath = (config.get<string>("state.path") ?? "").trim() || DEFAULT_STATE_PATH;
    return { statePath, baseRef: config.get<string>("modified.baseRef") ?? "", buildArgs: readBuildArgs(config.get("dbt.buildArgs")) };
  }

  /** Looks at the project again and posts what the tab shows. A newer look drops the answer of an older one. */
  refresh(): Promise<void> {
    return this.flight.run();
  }

  private async look(): Promise<void> {
    const ticket = this.latest.begin();
    this.dirty = false;
    const choice: Choice = { ...this.choice };
    const server = this.projects.active();
    if (!server) {
      this.shown = undefined;
      return this.post(emptyView(choice, { kind: "notice", text: NO_PROJECT, why: "noProject" }));
    }
    this.lastPhase = server.status?.phase;
    const settings = this.settings(server);
    const manifest = await modifiedAt(manifestPathOf(server.projectDir, settings.statePath));
    const state = { path: settings.statePath, manifest: describeManifest(manifest), hasManifest: manifest !== undefined, manifestAt: manifest?.getTime() ?? null };
    const skeleton = (body: ModifiedBody, rest: Partial<ModifiedView> = {}): ModifiedView => ({
      ...emptyView(choice, body),
      project: server.name,
      state,
      ...rest,
    });
    try {
      await this.show(this.latest.isCurrent.bind(this.latest, ticket), server, choice, settings, skeleton);
    } catch (error) {
      // A git that fails (an unreadable file, a repository it will not open) ends the look with its message: the tab does not stay loading, and no toast comes with every save.
      if (this.latest.isCurrent(ticket)) this.post(skeleton(failureBody(error)));
    }
  }

  private async show(
    current: () => boolean,
    server: ProjectServer,
    choice: Choice,
    { statePath, baseRef, buildArgs }: { statePath: string; baseRef: string; buildArgs: string[] },
    skeleton: (body: ModifiedBody, rest?: Partial<ModifiedView>) => ModifiedView,
  ): Promise<void> {
    const repo = await this.checkpoints.locate(server.projectDir);
    if (!current()) return;
    if (!repo) {
      this.shown = undefined;
      return this.post(skeleton({ kind: "notice", text: NO_GIT, why: "noGit" }));
    }
    this.watchGit(repo);
    if (this.posted) this.post({ ...this.posted, loading: true });
    const [checkpoints, base] = await Promise.all([this.checkpoints.list(repo), this.checkpoints.resolveBase(repo, baseRef)]);
    if (!current()) return;
    const since = sinceOptions(checkpoints, base);
    const sinceId = since.find((option) => option.id === choice.sinceId)?.id ?? since[0]?.id ?? null;
    const selected = checkpoints.find((checkpoint) => checkpointId(checkpoint) === sinceId);
    this.shown = { server, repo, checkpoints, selected };
    const header = { since, sinceId, sinceAt: selected?.createdAt ?? null };
    if (sinceId === null) {
      const detail = base.kind === "none" ? noBaseRef(base.tried) : undefined;
      return this.post(skeleton({ kind: "notice", text: NO_CHECKPOINT, why: "noCheckpoint", detail }, header));
    }
    if (!isIndexed(server)) return this.post(skeleton({ kind: "notice", text: INDEXING, why: "indexing" }, header));
    const sinceCommit = selected?.commit ?? (base.kind === "found" ? base.mergeBase : undefined);
    const label = since.find((option) => option.id === sinceId)?.label ?? "";
    if (sinceCommit === undefined) return this.post(skeleton({ kind: "notice", text: NO_CHECKPOINT, why: "noCheckpoint" }, header));
    const files = (await this.checkpoints.changedSince(repo, sinceCommit)).filter((file) => !isUnder(file.path, statePath));
    if (!current()) return;
    let result: ModifiedNodesResult;
    try {
      result = await server.request<ModifiedNodesResult>(MODIFIED_NODES, { files });
    } catch (error) {
      if (!current()) return;
      const indexing = error instanceof NotRunning || (error as { code?: unknown })?.code === REQUEST_FAILED;
      return this.post(skeleton({ kind: "notice", text: indexing ? INDEXING : errorText(error), why: indexing ? "indexing" : "failed" }, header));
    }
    const rows = rowViews(result.rows, OUTCOME_ROWS);
    if (!current()) return;
    const empty = files.length === 0 || (result.rows.length === 0 && result.inChain.length === 0 && result.notes.length === 0 && result.otherFiles.length === 0);
    const names = selectionOf(result.rows);
    const body: ModifiedBody = empty
      ? { kind: "notice", text: nothingChanged(label), why: "nothing" }
      : { kind: "result", rows, inChain: result.inChain.map((row) => ({ ...row, outcome: null, command: null })), notes: result.notes, otherFiles: result.otherFiles };
    const members = chainMembers(result.rows, result.inChain);
    const preview =
      choice.scope === "chain"
        ? await this.preview(server, "chain", members, statePath, buildArgs, choice)
        : names.length > 0
          ? await this.preview(server, "all", names, statePath, buildArgs, choice)
          : null;
    const commands = await Promise.all(
      rows.map((row, at) => (at < ROW_COMMANDS && row.buildable ? this.preview(server, "one", [row.name], statePath, buildArgs, choice) : null)),
    );
    rows.forEach((row, at) => {
      row.command = commands[at] && commands[at]!.refusal === null ? commands[at]!.lines : null;
    });
    if (!current()) return;
    this.post(skeleton(body, { ...header, count: names.length, preview }));
  }

  /** The command lines of a run, or the server's reason for none. */
  private async preview(server: ProjectServer, scope: ModifiedScope, selection: string[], statePath: string, buildArgs: string[], choice: Choice): Promise<CommandPreview> {
    try {
      const plan = await server.request<ModifiedCommandResult>(MODIFIED_COMMAND, paramsFor(choice, scope, selection, statePath, buildArgs));
      return { lines: plan.steps.map((step) => step.commandLine), refusal: null };
    } catch (error) {
      return { lines: [], refusal: errorText(error) };
    }
  }

  /** Watches `.git/HEAD`: a checkout changes what the merge-base is. */
  private watchGit(repo: Repo): void {
    if (this.watched?.gitDir === repo.gitDir) return;
    this.watched?.watcher.dispose();
    const watcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(vscode.Uri.file(repo.gitDir), "HEAD"));
    watcher.onDidChange(() => this.schedule());
    watcher.onDidCreate(() => this.schedule());
    this.watched = { gitDir: repo.gitDir, watcher };
  }

  private async onMessage(message: NonNullable<ReturnType<typeof parseModifiedMessage>>): Promise<void> {
    switch (message.type) {
      case "ready":
        if (this.posted) this.post(this.posted);
        else await this.refresh();
        return;
      case "refresh":
        return this.refresh();
      case "since":
        this.choice.sinceId = message.id;
        this.save();
        return this.refresh();
      case "create":
        return this.create(false);
      case "delete":
        return this.deleteSelected();
      case "changeState":
        return this.changeState();
      case "mode":
        this.choice.mode = message.mode;
        this.save();
        return this.refresh();
      case "verb":
        this.choice.verb = message.verb;
        this.save();
        return this.refresh();
      case "runAll":
        return this.runAll(false);
      case "runChain":
        return this.run("chain", chainMembersOfView(this.posted));
      case "runOne":
        return this.run("one", [message.name]);
      case "open":
        return this.open(message.file);
      case "scope":
        this.choice.scope = message.scope;
        this.save();
        return this.refresh();
      case "drawer":
        this.choice.drawer = message.open;
        this.save();
        if (this.posted) this.post({ ...this.posted, drawer: message.open });
        return;
      case "copy":
        await vscode.env.clipboard.writeText(this.posted?.preview?.lines.join("\n") ?? "");
        return;
      case "go":
        await vscode.commands.executeCommand(message.to === "folder" ? "workbench.action.files.openFolder" : "workbench.view.scm");
        return;
    }
  }

  private async open(file: string): Promise<void> {
    const server = this.shown?.server;
    if (!server || path.isAbsolute(file) || file.split(/[\\/]/).includes("..") || !isListedFile(this.posted, file)) return;
    await vscode.window.showTextDocument(vscode.Uri.file(path.join(server.projectDir, file)), { preview: true });
  }

  /** The project and its repository, looked up when the tab has not shown them yet. */
  private async context(): Promise<Shown | undefined> {
    if (!this.shown) await this.refresh();
    if (!this.shown) void vscode.window.showInformationMessage(NO_GIT);
    return this.shown;
  }

  private async create(reveal: boolean): Promise<void> {
    if (reveal) await this.reveal();
    const shown = await this.context();
    if (!shown) return;
    const created = await this.checkpoints.create(shown.repo);
    this.choice.sinceId = checkpointId(created);
    this.save();
    await this.refresh();
  }

  private async deleteSelected(): Promise<void> {
    const shown = await this.context();
    if (!shown) return;
    const chosen = shown.selected ?? (await this.pickCheckpoint(shown.checkpoints));
    if (!chosen) {
      if (shown.checkpoints.length === 0) void vscode.window.showInformationMessage("dbt S2: there is no checkpoint to delete.");
      return;
    }
    const answer = await vscode.window.showWarningMessage(deleteQuestion(checkpointLabel(chosen)), { modal: true }, DELETE_BUTTON);
    if (answer !== DELETE_BUTTON) return;
    await this.checkpoints.delete(shown.repo, chosen);
    this.choice.sinceId = undefined;
    this.save();
    await this.refresh();
  }

  private async pickCheckpoint(checkpoints: Checkpoint[]): Promise<Checkpoint | undefined> {
    const picked = await vscode.window.showQuickPick(
      checkpoints.map((checkpoint) => ({ label: checkpointLabel(checkpoint), checkpoint })),
      { title: "dbt S2: delete which checkpoint?" },
    );
    return picked?.checkpoint;
  }

  private async changeState(): Promise<void> {
    const server = this.shown?.server ?? this.projects.active();
    if (!server) return;
    const { statePath } = this.settings(server);
    const current = path.resolve(server.projectDir, statePath);
    const picked = await vscode.window.showOpenDialog({
      canSelectFolders: true,
      canSelectFiles: false,
      canSelectMany: false,
      defaultUri: vscode.Uri.file(fs.existsSync(current) ? current : server.projectDir),
      openLabel: "Use as State Folder",
      title: "The folder with the manifest.json to compare with",
    });
    if (!picked?.[0]) return;
    const config = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    await config.update("state.path", writeStatePath(server.projectDir, picked[0].fsPath), vscode.ConfigurationTarget.WorkspaceFolder);
  }

  private async runAll(reveal: boolean): Promise<void> {
    if (reveal) {
      // A tab that was never shown has posted nothing yet, and a pending look is not in it: wait for the list.
      await this.reveal();
      await this.refresh();
    }
    await this.run("all", selectionOfView(this.posted));
  }

  /** Composes the run on the server, which refuses when the state folder holds no manifest. */
  private async run(scope: ModifiedScope, selection: string[]): Promise<void> {
    const server = this.shown?.server ?? this.projects.active();
    if (!server) return;
    if (scope === "all" && selection.length === 0) {
      void vscode.window.showInformationMessage("dbt S2: no modified node to run.");
      return;
    }
    const { statePath, buildArgs } = this.settings(server);
    // The mode and verb of the buttons on screen, whose command lines the user read.
    const choice = runChoice(this.posted, this.choice);
    const plan = await server.request<ModifiedCommandResult>(MODIFIED_COMMAND, paramsFor(choice, scope, selection, statePath, buildArgs));
    await this.runs.startSteps(server, plan);
  }

  dispose(): void {
    clearTimeout(this.timer);
    this.watched?.watcher.dispose();
    for (const disposable of this.disposables) disposable.dispose();
  }
}

function paramsFor(choice: Pick<Choice, "mode" | "verb">, scope: ModifiedScope, selection: string[], statePath: string, buildArgs: string[]): ModifiedCommandParams {
  return { scope, mode: choice.mode, verb: choice.verb, selection, statePath, buildArgs };
}

function sinceOptions(checkpoints: Checkpoint[], base: Base): SinceOption[] {
  const options = checkpoints.map((checkpoint) => ({ id: checkpointId(checkpoint), label: checkpointLabel(checkpoint), at: checkpoint.createdAt }));
  return base.kind === "found" ? [...options, { id: SINCE_MERGE_BASE, label: mergeBaseLabel(base.ref), at: null }] : options;
}

/** The server has read the project, so its nodes can be asked for. */
function isIndexed(server: ProjectServer): boolean {
  const phase = server.status?.phase;
  return server.running && (phase === "ready" || phase === "stale");
}

async function modifiedAt(file: string): Promise<Date | undefined> {
  try {
    return (await fs.promises.stat(file)).mtime;
  } catch {
    return undefined;
  }
}
