// The Documentation tab: the descriptions of the model in the editor, edited in place. The server reads the model
// and plans the edit of its properties file (dbtS2/modelDocs, dbtS2/describe); this makes the edit and follows the editor.

import * as crypto from "node:crypto";
import * as vscode from "vscode";
import {
  SAVED,
  SAVE_NOT_APPLIED,
  SAVE_OTHER_MODEL,
  SAVE_RUNNING,
  isListedUri,
  noticeView,
  parseDocsMessage,
  saveRefusal,
  savedNotWritten,
  uriBase,
  withoutConfirmation,
  type DocsGo,
  type DocsHostMessage,
  type DocsView,
  type DocsWebviewMessage,
  type SaveRequest,
} from "./docsText";
import type { DescribeParams } from "./generated/DescribeParams";
import { DESCRIBE, MODEL_DOCS } from "./generated/methods";
import type { ModelDocs } from "./generated/ModelDocs";
import type { ModelDocsParams } from "./generated/ModelDocsParams";
import type { PlannedChange } from "./generated/PlannedChange";
import { NotRunning, REQUEST_FAILED, type ProjectServer, type Projects } from "./projects";
import { errorText } from "./reportDocuments";
import { Latest } from "./results";

const DEBOUNCE_MS = 300;
/** Offered as the one button of scratch SQL when it is there. */
const CONVERT_COMMAND = "dbtS2.convertToModel";

/** What the tab shows, as far as its buttons need it. */
interface Shown {
  server: ProjectServer;
  docs: ModelDocs;
}

/** A model's SQL, or a properties file: the two kinds of file the tab follows. */
function kindOf(file: string): "sql" | "properties" | undefined {
  if (/\.sql$/i.test(file)) return "sql";
  return /\.ya?ml$/i.test(file) ? "properties" : undefined;
}

const sameUri = (a: string, b: string): boolean => vscode.Uri.parse(a).toString() === vscode.Uri.parse(b).toString();

/** The server has read the project, so a model can be asked for. */
function isIndexed(server: ProjectServer): boolean {
  const phase = server.status?.phase;
  return server.running && (phase === "ready" || phase === "stale");
}

export class DocsPanel implements vscode.WebviewViewProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private shown: Shown | undefined;
  private posted: DocsView | undefined;
  private postedJson: string | undefined;
  private readonly latest = new Latest();
  private timer: NodeJS.Timeout | undefined;
  /** Something changed while the tab was hidden. */
  private dirty = true;
  private saving = false;
  private lastPhase: string | undefined;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
  ) {
    this.disposables.push(
      vscode.window.registerWebviewViewProvider("dbtS2.docs", this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.commands.registerCommand("dbtS2.showDocs", () => this.guard(() => this.reveal())),
      vscode.window.onDidChangeActiveTextEditor(() => this.schedule()),
      // In a properties file the tab follows the cursor: the entry it is in is the model.
      vscode.window.onDidChangeTextEditorSelection((event) => {
        if (event.textEditor === vscode.window.activeTextEditor && kindOf(event.textEditor.document.uri.fsPath) === "properties") this.schedule();
      }),
      vscode.workspace.onDidChangeTextDocument((event) => {
        if (event.contentChanges.length > 0 && kindOf(event.document.uri.fsPath) === "properties" && this.concerns(event.document.uri.toString())) this.schedule();
      }),
      vscode.workspace.onDidSaveTextDocument((document) => {
        if (this.concerns(document.uri.toString())) this.schedule();
      }),
      // The project was analysed again: the columns may have changed.
      projects.onDidAnalyse((params) => {
        if (this.concerns(params.uri)) this.schedule();
      }),
      projects.onDidChange((server) => this.onServerChange(server)),
    );
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    view.webview.options = { enableScripts: true, localResourceRoots: [root] };
    view.webview.html = this.html(view.webview, root);
    view.webview.onDidReceiveMessage((raw) => {
      const message = parseDocsMessage(raw);
      if (message) void this.guard(() => this.onMessage(message));
    });
    view.onDidChangeVisibility(() => {
      if (view.visible && (this.dirty || !this.posted)) this.schedule();
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.projects.panelTabs.viewClosed("docs");
    });
    void this.projects.panelTabs.viewOpened("docs");
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "docs.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "docs.css"));
    const csp = ["default-src 'none'", `style-src ${webview.cspSource}`, `font-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Documentation</title>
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
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  /** What the tab shows now, or nothing yet. */
  private send(message: DocsHostMessage): void {
    void this.view?.webview.postMessage(message);
  }

  /** A view that says what the one on screen says is not sent again: the tab would draw every row for nothing. */
  private post(view: DocsView): void {
    const json = JSON.stringify(view);
    if (json === this.postedJson) return;
    this.posted = view;
    this.postedJson = json;
    this.send({ type: "view", view });
  }

  /** Whether the file is the one the tab is about: the one in the editor, the model's, or its properties file's. */
  private concerns(uri: string): boolean {
    const active = vscode.window.activeTextEditor?.document.uri.toString();
    const docs = this.shown?.docs;
    return [active, docs?.uri, docs?.entry?.uri].some((each) => each !== undefined && sameUri(each, uri));
  }

  /** A change worth a new look: now when the tab is on screen, else when it is. */
  private schedule(): void {
    this.dirty = true;
    if (!this.view?.visible) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.guard(() => this.refresh()), DEBOUNCE_MS);
  }

  private onServerChange(server: ProjectServer | undefined): void {
    if (!server || server !== (this.shown?.server ?? this.projects.active())) return;
    const phase = server.status?.phase;
    const was = this.lastPhase;
    this.lastPhase = phase;
    if (phase !== was && (phase === "ready" || phase === "stale" || was === undefined)) this.schedule();
  }

  private async reveal(): Promise<void> {
    if (this.view) this.view.show(true);
    else {
      await this.projects.panelTabs.settled();
      await vscode.commands.executeCommand("dbtS2.docs.focus");
    }
    await this.refresh();
  }

  /** Looks at the model in the editor again and posts what the tab shows. A newer look drops the answer of an older one. */
  async refresh(): Promise<void> {
    const ticket = this.latest.begin();
    this.dirty = false;
    const next = await this.read(() => this.latest.isCurrent(ticket));
    if (next !== undefined && this.latest.isCurrent(ticket)) this.post(next);
  }

  /** The view for the editor that is active; undefined to leave the tab as it is (a newer look runs, or the editor is not a file). */
  private async read(current: () => boolean): Promise<DocsView | undefined> {
    const editor = vscode.window.activeTextEditor;
    const document = editor?.document;
    const none = (why: Parameters<typeof noticeView>[0], more?: Parameters<typeof noticeView>[1]): DocsView => {
      this.shown = undefined;
      return noticeView(why, more);
    };
    if (!editor || !document) {
      // A tab that is no text editor (Settings, a picture) is active: the tab stays on the model it had. With no editor open at all, there is none.
      if (this.posted && vscode.window.tabGroups.all.some((group) => group.tabs.length > 0)) return undefined;
      return none(this.projects.all().length === 0 ? "noProject" : "noEditor");
    }
    // The output panel, a diff and the like are text editors that are no file of the project: the tab stays on the model it had.
    if (document.uri.scheme !== "file" && document.uri.scheme !== "untitled") return undefined;
    const route = this.projects.routeFor(document);
    const server = route?.server ?? this.projects.forUri(document.uri);
    if (!server) return none(this.projects.all().length === 0 ? "noProject" : "notAModel");
    if (route?.scratch) return none("scratch", { canConvert: (await vscode.commands.getCommands(true)).includes(CONVERT_COMMAND) });
    const kind = kindOf(document.uri.fsPath);
    if (kind === undefined) return none("notAModel");
    if (!server.running) return none(server.state.kind === "starting" || server.state.kind === "downloading" ? "indexing" : "serverDown");
    if (!isIndexed(server)) return none("indexing");
    this.lastPhase = server.status?.phase;
    const params: ModelDocsParams = {
      textDocument: { uri: document.uri.toString() },
      ...(kind === "properties" ? { position: { line: editor.selection.active.line, character: editor.selection.active.character } } : {}),
    };
    try {
      const docs = await server.request<ModelDocs | null>(MODEL_DOCS, params);
      if (!current()) return undefined;
      if (docs === null) return none(kind === "properties" ? "notAnEntry" : "notAModel");
      this.shown = { server, docs };
      return { kind: "docs", docs };
    } catch (error) {
      if (!current()) return undefined;
      const indexing = error instanceof NotRunning || (error as { code?: unknown })?.code === REQUEST_FAILED;
      return none(indexing ? "indexing" : "failed", { detail: indexing ? undefined : errorText(error) });
    }
  }

  private async onMessage(message: DocsWebviewMessage): Promise<void> {
    switch (message.type) {
      case "ready":
        // A tab that was drawn again gets what it showed; a look follows when the editor moved on while it was hidden.
        if (this.posted) this.send({ type: "view", view: this.posted });
        if (!this.posted || this.dirty) await this.refresh();
        return;
      case "refresh":
        return this.refresh();
      case "open":
        return this.open(message.uri);
      case "go":
        return this.go(message.to);
      case "save":
        return this.save(message);
    }
  }

  /** Opens a file the view listed (the model's, its properties file, a parent or a child), and no other. */
  private async open(uri: string): Promise<void> {
    const docs = this.shown?.docs;
    if (!docs || !isListedUri(docs, uri)) return;
    const target = vscode.Uri.parse(uri);
    if (target.scheme !== "file") return;
    const entry = docs.entry !== null && sameUri(docs.entry.uri, uri) ? docs.entry.range : undefined;
    const selection = entry ? new vscode.Range(entry.start.line, entry.start.character, entry.end.line, entry.end.character) : undefined;
    await vscode.window.showTextDocument(target, { preview: true, selection });
  }

  private async go(to: DocsGo): Promise<void> {
    const commands: Record<DocsGo, string> = {
      folder: "workbench.action.files.openFolder",
      file: "workbench.action.quickOpen",
      restart: "dbtS2.restartServer",
      convert: CONVERT_COMMAND,
    };
    await vscode.commands.executeCommand(commands[to]);
  }

  /** Saves what the user changed, and tells the tab how it went: always, so that it never waits for an answer. */
  private async save(message: SaveRequest & { type: "save" }): Promise<void> {
    const request: SaveRequest = message.description === undefined ? { node: message.node, columns: message.columns } : { node: message.node, description: message.description, columns: message.columns };
    const reply = (ok: boolean, text: string) => this.send({ type: "saved", node: request.node, ok, message: text });
    const shown = this.shown;
    if (this.saving) return reply(false, SAVE_RUNNING);
    const refusal = shown ? saveRefusal(shown.docs, request) : SAVE_OTHER_MODEL;
    if (!shown || refusal !== null) return reply(false, refusal ?? SAVE_OTHER_MODEL);
    this.saving = true;
    try {
      const done = await this.describe(shown.server, request);
      reply(done.ok, done.message);
    } catch (error) {
      reply(false, errorText(error));
    } finally {
      this.saving = false;
    }
    // The model as it reads now, at once: not when the next analysis comes.
    void this.guard(() => this.refresh());
  }

  /** Asks the server to plan the descriptions, makes its edit, and saves the files that were not open with changes. */
  private async describe(server: ProjectServer, request: SaveRequest): Promise<{ ok: boolean; message: string }> {
    const params: DescribeParams = { node: request.node, ...(request.description === undefined ? {} : { description: request.description }), columns: request.columns };
    const change = await server.request<PlannedChange>(DESCRIBE, params);
    if (change.outcome === "refused") return { ok: false, message: change.message };
    if (change.outcome === "nothing" || change.edit === null || change.edit === undefined) return { ok: true, message: change.message || SAVED };
    const edit = await server.toWorkspaceEdit(withoutConfirmation(change.edit) as Parameters<typeof server.toWorkspaceEdit>[0]);
    if (!edit) throw new NotRunning(server);
    const files = change.files.map((file) => vscode.Uri.parse(file));
    // A file that has unsaved changes stays as it is after the edit: the user's own work is not saved for them.
    const dirty = new Set(files.filter((file) => vscode.workspace.textDocuments.some((open) => open.isDirty && sameUri(open.uri.toString(), file.toString()))).map((file) => file.toString()));
    if (!(await vscode.workspace.applyEdit(edit))) return { ok: false, message: SAVE_NOT_APPLIED };
    const unsaved: string[] = [];
    for (const file of files) {
      if (dirty.has(file.toString()) || !server.owns(file)) continue;
      try {
        const document = await vscode.workspace.openTextDocument(file);
        if (document.isDirty && !(await document.save())) unsaved.push(uriBase(file.toString()));
      } catch {
        unsaved.push(uriBase(file.toString()));
      }
    }
    return { ok: true, message: unsaved.length === 0 ? change.message || SAVED : `${change.message} ${savedNotWritten(unsaved)}`.trim() };
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const disposable of this.disposables) disposable.dispose();
  }
}
