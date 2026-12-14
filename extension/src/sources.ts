// The Sources tab: the tables a project reads and no file declares, ticked, named and placed in a sources file, with
// the YAML that will be written beside them. Add Missing Sources, Add Source… and Convert to dbt Model's Add as
// Sources… open it. The server lists the tables and plans the edit (dbtS2/missingSources, dbtS2/planSources); this
// makes the edit and saves the files.

import * as crypto from "node:crypto";
import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { withoutConfirmation } from "./docsText";
import type { MissingSource } from "./generated/MissingSource";
import type { MissingSources } from "./generated/MissingSources";
import { ADD_SOURCE_COMMAND, MISSING_SOURCES, PLAN_SOURCES } from "./generated/methods";
import type { PlanSourcesParams } from "./generated/PlanSourcesParams";
import type { PlannedChange } from "./generated/PlannedChange";
import type { SourceToAdd } from "./generated/SourceToAdd";
import type { StatusParams } from "./generated/StatusParams";
import { NotRunning, REQUEST_FAILED, type ProjectServer, type Projects } from "./projects";
import { waitForReadWithProgress } from "./readWait";
import { errorText } from "./reportDocuments";
import { Latest } from "./results";
import {
  ADD_MISSING_SOURCES_COMMAND,
  READ_FAILED,
  READ_TIMED_OUT,
  closingText,
  findItem,
  modelsToConvert,
  parseTable,
  readSourceName,
  sourcesToAdd,
  typedItem,
  useSourceButton,
  type ModelsToConvert,
  type TableName,
} from "./sourcesText";
import {
  CANCELLED,
  DECLARE_NOT_APPLIED,
  DECLARE_RUNNING,
  DECLARE_STALE,
  chosenItems,
  editsByFile,
  isWritableFile,
  itemKey,
  noticeView,
  parseSourcesMessage,
  planTitle,
  previewFile,
  waitingText,
  type Choices,
  type FilePreview,
  type PlanAnswer,
  type SourcesGo,
  type SourcesHostMessage,
  type SourcesView,
  type SourcesWebviewMessage,
  type TickRule,
} from "./sourcesView";

/** What a declaration left: for the message after it, and for what is done once the project is read again. */
export interface Declared {
  items: SourceToAdd[];
  /** The server's sentence about the edit. */
  message: string;
  /** What the server's status was when the files were saved: `waitForRead` waits for another. */
  before: StatusParams | undefined;
  /** The files of the edit that are not saved: they had changes of the person's own, or could not be saved. */
  unsaved: string[];
  /** The models that read the tables written by hand that were declared. */
  models: ModelsToConvert;
}

/** Converts the models, all in one preview (Convert to dbt Model). */
export type ConvertModels = (server: ProjectServer, uris: readonly string[]) => Promise<void>;

/** Why the tab was opened: which tables start ticked, and who waits for the declaration. */
interface Opening {
  ticks: TickRule;
  /** Tables named by the command that no model reads yet: listed with the others. */
  named: MissingSource[];
  /** Add Source… without a table: the field to type one has the focus. */
  typeFirst: boolean;
  /** Convert to dbt Model waits: resolved with what was declared, or undefined. */
  waiting?: { command: string; resolve: (declared: Declared | undefined) => void };
}

interface Session {
  id: number;
  server: ProjectServer;
  opening: Opening;
  /** What the tab lists: the server's tables, then the named ones it does not list. */
  items: MissingSource[];
  found: MissingSources | undefined;
  /** The files the last plan writes: the tab may open them. */
  planned: Set<string>;
  /** The last declaration, for *Use source() in N models*. */
  declared: Declared | undefined;
}

const canonical = (uri: string): string => vscode.Uri.parse(uri).toString();
const CONVERT_COMMAND_TITLE = "Convert to dbt Model";
const RETRY_MS = 1000;
const RETRIES = 120;

export class Sources implements vscode.WebviewViewProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private session: Session | undefined;
  private sessions = 0;
  private posted: SourcesView | undefined;
  private readonly latest = new Latest();
  private declaring = false;
  /** Something changed while the tab was hidden. */
  private dirty = false;
  private lastPhase: string | undefined;
  /** While the tab says the project is being read: it asks again by itself, as the server may be read without a new phase. */
  private retry: NodeJS.Timeout | undefined;
  private retries = 0;
  private readonly disposables: vscode.Disposable[];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
    private readonly convertModels: ConvertModels,
  ) {
    this.disposables = [
      vscode.window.registerWebviewViewProvider("dbtS2.sources", this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.commands.registerCommand(ADD_MISSING_SOURCES_COMMAND, () => this.guard(() => this.addMissing())),
      vscode.commands.registerCommand(ADD_SOURCE_COMMAND, (arg: unknown) => this.guard(() => this.addOne(arg))),
      projects.onDidChange((server) => this.onServerChange(server)),
    ];
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    view.webview.options = { enableScripts: true, localResourceRoots: [root] };
    view.webview.html = this.html(view.webview, root);
    view.webview.onDidReceiveMessage((raw) => {
      const message = parseSourcesMessage(raw);
      if (message) void this.guard(() => this.onMessage(message));
    });
    view.onDidChangeVisibility(() => {
      if (view.visible && this.dirty) void this.guard(() => this.load());
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.projects.panelTabs.viewClosed("sources");
    });
    void this.projects.panelTabs.viewOpened("sources");
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "sources.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "sources.css"));
    const csp = ["default-src 'none'", `style-src ${webview.cspSource}`, `font-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Sources</title>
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

  private log(server: ProjectServer, line: string): void {
    this.projects.output.appendLine(`[dbt S2] ${server.name}: ${line}`);
  }

  private send(message: SourcesHostMessage): void {
    void this.view?.webview.postMessage(message);
  }

  private post(view: SourcesView): void {
    this.posted = view;
    this.send({ type: "view", view });
  }

  // ---- Opening the tab --------------------------------------------------------------

  /** Every table the project reads and no file declares, ticked: untick what should stay as it is. */
  private async addMissing(): Promise<void> {
    const server = await this.projects.choose();
    if (server) await this.open(server, { ticks: { kind: "all" }, named: [], typeFirst: false });
  }

  /** One table: the one the argument names (the light bulb's), ticked; without one, the list with nothing ticked and the field to type one. */
  private async addOne(arg: unknown): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    const table = parseTable(arg);
    if (table === undefined) return this.open(server, { ticks: { kind: "none" }, named: [], typeFirst: true });
    await this.openNamed(server, [table], undefined);
  }

  /**
   * The tables a conversion found out of the project, ticked in the tab. Resolves once they are declared, or with
   * nothing when the person cancels or the tab is opened for something else; the conversion says what it did.
   */
  declareTables(server: ProjectServer, tables: readonly TableName[]): Promise<Declared | undefined> {
    return new Promise((resolve) => {
      this.openNamed(server, tables, { command: CONVERT_COMMAND_TITLE, resolve }).catch((error: unknown) => {
        void vscode.window.showErrorMessage(errorText(error));
        resolve(undefined);
      });
    });
  }

  private async openNamed(server: ProjectServer, tables: readonly TableName[], waiting: Opening["waiting"]): Promise<void> {
    // Which of the named tables the server lists is known once it has answered: the keys are those of its list.
    const found = await this.ask(server);
    const listed = found?.items ?? [];
    const items = tables.map((table) => findItem(listed, table) ?? typedItem(table));
    const named = items.filter((item) => !listed.includes(item));
    await this.open(server, { ticks: { kind: "named", keys: items.map(itemKey) }, named, typeFirst: false, waiting }, found);
  }

  private async open(server: ProjectServer, opening: Opening, found?: MissingSources): Promise<void> {
    this.session?.opening.waiting?.resolve(undefined);
    this.retries = 0;
    this.session = { id: ++this.sessions, server, opening, items: [], found: undefined, planned: new Set(), declared: undefined };
    await this.reveal();
    await this.load(found);
  }

  /** The tab, with the focus: a command opened it to be worked in, so Ctrl+Enter and the field to type a table answer at once. */
  private async reveal(): Promise<void> {
    if (this.view) this.view.show(false);
    else {
      await this.projects.panelTabs.settled();
      await vscode.commands.executeCommand("dbtS2.sources.focus");
    }
  }

  /** The tab opened by itself: the tables of the project in the editor, all ticked. */
  private passiveSession(): Session | undefined {
    const server = this.projects.active() ?? this.projects.all()[0];
    if (!server) return undefined;
    this.session = { id: ++this.sessions, server, opening: { ticks: { kind: "all" }, named: [], typeFirst: false }, items: [], found: undefined, planned: new Set(), declared: undefined };
    return this.session;
  }

  // ---- What the tab lists -----------------------------------------------------------

  private async ask(server: ProjectServer): Promise<MissingSources | undefined> {
    if (!server.running || server.status === undefined || server.status.phase === "indexing") return undefined;
    return server.request<MissingSources>(MISSING_SOURCES);
  }

  /** Asks the server again and posts what the tab lists, or why it lists nothing. A newer look drops the answer of an older one. */
  private async load(given?: MissingSources): Promise<void> {
    const ticket = this.latest.begin();
    this.dirty = false;
    clearTimeout(this.retry);
    const session = this.session ?? this.passiveSession();
    if (!session) return this.post(noticeView("noProject"));
    const server = session.server;
    this.lastPhase = server.status?.phase;
    if (!server.running) {
      if (server.state.kind !== "starting" && server.state.kind !== "downloading") return this.post(noticeView("serverDown"));
      return this.reading();
    }
    if (server.status === undefined || server.status.phase === "indexing") return this.reading();
    let found: MissingSources | undefined;
    try {
      found = given ?? (await this.ask(server));
    } catch (error) {
      if (!this.latest.isCurrent(ticket) || session !== this.session) return;
      const indexing = error instanceof NotRunning || (error as { code?: unknown })?.code === REQUEST_FAILED;
      return indexing ? this.reading() : this.post(noticeView("failed", errorText(error)));
    }
    if (!this.latest.isCurrent(ticket) || session !== this.session) return;
    if (found === undefined) return this.reading();
    this.retries = 0;
    const named = session.opening.named.filter((item) => !findItem(found.items, { database: item.database ?? item.source, table: item.table }));
    session.found = found;
    session.items = [...found.items, ...named];
    const waiting = session.opening.waiting;
    this.post({
      kind: "list",
      list: {
        session: session.id,
        project: server.name,
        items: session.items,
        sourceFiles: found.sourceFiles,
        newFile: found.newFile,
        ticks: session.opening.ticks,
        waiting: waiting ? waitingText(waiting.command) : null,
        typeFirst: session.opening.typeFirst,
      },
    });
  }

  /** The project is being read: said, and asked again in a second while the tab is on screen, for two minutes at most. */
  private reading(): void {
    this.post(noticeView("indexing"));
    if (!this.view?.visible) {
      this.dirty = true;
      return;
    }
    if (this.retries >= RETRIES) return;
    this.retries += 1;
    this.retry = setTimeout(() => void this.guard(() => this.load()), RETRY_MS);
  }

  /** The project was read again (a declaration was saved, a model changed): the list follows. */
  private onServerChange(server: ProjectServer | undefined): void {
    const session = this.session;
    if (!server || !session || server !== session.server) return;
    const phase = server.status?.phase;
    const was = this.lastPhase;
    this.lastPhase = phase;
    if (phase === was || phase === "indexing") return;
    if (this.view?.visible) void this.guard(() => this.load());
    else this.dirty = true;
  }

  // ---- What the webview asks --------------------------------------------------------

  private async onMessage(message: SourcesWebviewMessage): Promise<void> {
    switch (message.type) {
      case "ready":
        if (this.posted) this.send({ type: "view", view: this.posted });
        if (!this.posted || this.dirty) await this.load();
        return;
      case "refresh":
        return this.load();
      case "plan":
        return this.plan(message.seq, message.choices);
      case "declare":
        return this.declare(message.choices);
      case "cancel":
        return this.cancel(message.session);
      case "useSource":
        return this.useSource(message.session);
      case "open":
        return this.openFile(message.uri);
      case "go":
        return this.go(message.to);
    }
  }

  /** The items to plan, from what the webview sent and the host's own list; a refusal when they do not fit it. */
  private itemsOf(session: Session, choices: Choices): SourceToAdd[] | string {
    const found = session.found;
    if (choices.session !== session.id || found === undefined) return DECLARE_STALE;
    const chosen = chosenItems(session.items, choices);
    if (chosen === undefined || chosen.length === 0) return DECLARE_STALE;
    const names = new Map<string, string>();
    for (const [suggested, name] of Object.entries(choices.names)) {
      const read = readSourceName(name);
      if (read !== undefined) names.set(suggested, read);
    }
    const files = new Map<string, string>();
    for (const [source, file] of Object.entries(choices.files)) {
      if (!isWritableFile(file, session.items, found.sourceFiles)) return `${file} is no YAML file of this project that a source can be written to.`;
      files.set(source, file);
    }
    return sourcesToAdd(chosen, names, files) ?? DECLARE_STALE;
  }

  private async plan(seq: number, choices: Choices): Promise<void> {
    const session = this.session;
    if (!session || choices.session !== session.id) return;
    const answer = await this.planAnswer(session, choices);
    if (session === this.session) this.send({ type: "planned", session: session.id, seq, answer });
  }

  private async planAnswer(session: Session, choices: Choices): Promise<PlanAnswer> {
    const items = this.itemsOf(session, choices);
    if (typeof items === "string") return { outcome: "refused", message: items };
    let change: PlannedChange;
    try {
      change = await session.server.request<PlannedChange>(PLAN_SOURCES, { items } satisfies PlanSourcesParams);
    } catch (error) {
      return { outcome: "refused", message: errorText(error) };
    }
    if (change.outcome !== "changes" || change.edit === null || change.edit === undefined) return { outcome: change.outcome === "changes" ? "nothing" : change.outcome, message: change.message };
    const files = this.previews(session.server, change.edit);
    session.planned = new Set(files.map((file) => canonical(file.uri)));
    return { outcome: "changes", title: planTitle(change.edit, change.message), files };
  }

  /** The lines each file of the edit gets, read from the editor when it is open, else from the disk. */
  private previews(server: ProjectServer, edit: unknown): FilePreview[] {
    return editsByFile(edit).flatMap((file) => {
      const uri = vscode.Uri.parse(file.uri);
      if (!server.owns(uri)) return [];
      const relative = path.relative(server.projectDir, uri.fsPath).split(path.sep).join("/");
      return [previewFile(relative, file.uri, file.created, file.created ? "" : this.textOf(uri), file.edits)];
    });
  }

  private textOf(uri: vscode.Uri): string {
    const open = vscode.workspace.textDocuments.find((document) => document.uri.toString() === uri.toString());
    if (open) return open.getText();
    try {
      return fs.readFileSync(uri.fsPath, "utf8");
    } catch {
      return "";
    }
  }

  /** Plans again, makes the edit and saves the files; tells the tab how it went, always, so that it never waits for an answer. */
  private async declare(choices: Choices): Promise<void> {
    const session = this.session;
    if (!session || choices.session !== session.id) return;
    const reply = (ok: boolean, message: string, useSource: string | null = null) => this.send({ type: "declared", session: session.id, ok, message, useSource });
    if (this.declaring) return reply(false, DECLARE_RUNNING);
    const items = this.itemsOf(session, choices);
    if (typeof items === "string") return reply(false, items);
    this.declaring = true;
    try {
      const done = await this.write(session, items, choices);
      if (typeof done === "string") return reply(false, done);
      session.declared = done;
      const waiting = session.opening.waiting;
      session.opening = { ...session.opening, waiting: undefined, named: [] };
      const button = !waiting && done.unsaved.length === 0 && done.models.uris.length > 0 ? useSourceButton(done.models) : null;
      reply(true, closingText(done.message, done.unsaved), button);
      waiting?.resolve(done);
      this.dropDeclared(session, choices);
    } catch (error) {
      reply(false, errorText(error));
    } finally {
      this.declaring = false;
    }
  }

  /** The server's plan, made and saved; a sentence when nothing was written. */
  private async write(session: Session, items: SourceToAdd[], choices: Choices): Promise<Declared | string> {
    const server = session.server;
    const change = await server.request<PlannedChange>(PLAN_SOURCES, { items } satisfies PlanSourcesParams);
    this.log(server, `Add Source: ${items.length} tables, ${change.outcome}`);
    if (change.outcome !== "changes" || change.edit === null || change.edit === undefined) return change.message;
    const edit = await server.toWorkspaceEdit(withoutConfirmation(change.edit) as Parameters<typeof server.toWorkspaceEdit>[0]);
    if (!edit) throw new NotRunning(server);
    const dirty = this.dirtyFiles(change.files);
    if (!(await vscode.workspace.applyEdit(edit))) return DECLARE_NOT_APPLIED;
    // What the server read when the files were saved: the next status is the project read again.
    const before = server.status;
    const unsaved = await this.saveFiles(server, change.files, dirty);
    const chosen = chosenItems(session.items, choices) ?? [];
    return { items, message: change.message, before, unsaved, models: modelsToConvert(chosen) };
  }

  /** The tables just declared leave the list at once; the project read again says the rest. */
  private dropDeclared(session: Session, choices: Choices): void {
    if (this.posted?.kind !== "list" || this.posted.list.session !== session.id) return;
    const gone = new Set((chosenItems(session.items, choices) ?? []).map(itemKey));
    session.items = session.items.filter((item) => !gone.has(itemKey(item)));
    this.post({ kind: "list", list: { ...this.posted.list, items: session.items, waiting: null } });
  }

  /** The files of the edit that are open with changes of the person's own: they stay as they are after it. */
  private dirtyFiles(files: readonly string[]): Set<string> {
    const wanted = new Set(files.map(canonical));
    return new Set(vscode.workspace.textDocuments.filter((open) => open.isDirty && wanted.has(open.uri.toString())).map((open) => open.uri.toString()));
  }

  /** Saves the files that were not dirty before, so that the server reads them; returns the files that are not saved. */
  private async saveFiles(server: ProjectServer, files: readonly string[], dirty: ReadonlySet<string>): Promise<string[]> {
    const unsaved: string[] = [];
    for (const file of files) {
      const uri = vscode.Uri.parse(file);
      if (!server.owns(uri)) continue;
      if (dirty.has(uri.toString())) {
        unsaved.push(file);
        continue;
      }
      try {
        const document = await vscode.workspace.openTextDocument(uri);
        if (document.isDirty && !(await document.save())) unsaved.push(file);
      } catch {
        unsaved.push(file);
      }
    }
    return unsaved;
  }

  private async cancel(id: number): Promise<void> {
    const session = this.session;
    if (!session || session.id !== id) return;
    const waiting = session.opening.waiting;
    session.opening = { ...session.opening, waiting: undefined };
    waiting?.resolve(undefined);
    if (waiting) this.log(session.server, `Add as Sources: ${CANCELLED}`);
    if (this.posted?.kind === "list" && this.posted.list.session === id) this.post({ kind: "list", list: { ...this.posted.list, waiting: null } });
  }

  /** The models that read the declared tables call `source()` now: the project is read again first. */
  private async useSource(id: number): Promise<void> {
    const session = this.session;
    const declared = session?.declared;
    if (!session || session.id !== id || !declared) return;
    const server = session.server;
    const outcome = await waitForReadWithProgress(server, declared.before);
    if (outcome !== "read") {
      void vscode.window.showWarningMessage(outcome === "timeout" ? READ_TIMED_OUT : READ_FAILED);
      return;
    }
    await this.convertModels(
      server,
      declared.models.uris.filter((uri) => server.owns(vscode.Uri.parse(uri))),
    );
  }

  /** Opens a place the tab listed (a model that reads a table) or a file the plan writes, and no other. */
  private async openFile(raw: string): Promise<void> {
    const session = this.session;
    if (!session) return;
    const wanted = canonical(raw);
    const reader = session.items.flatMap((item) => item.readBy).find((place) => canonical(place.uri) === wanted);
    if (!reader && !session.planned.has(wanted)) return;
    const uri = vscode.Uri.parse(raw);
    if (uri.scheme !== "file" || !session.server.owns(uri)) return;
    const range = reader?.range;
    const selection = range ? new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character) : undefined;
    await vscode.window.showTextDocument(uri, { preview: true, selection });
  }

  private async go(to: SourcesGo): Promise<void> {
    await vscode.commands.executeCommand(to === "folder" ? "workbench.action.files.openFolder" : "dbtS2.restartServer");
  }

  dispose(): void {
    clearTimeout(this.retry);
    this.session?.opening.waiting?.resolve(undefined);
    for (const disposable of this.disposables) disposable.dispose();
  }
}
