// The Results panel: the queries of a model, a CTE or scratch SQL as a row of tabs, each with its rows from the server.

import * as crypto from "node:crypto";
import * as path from "node:path";
import * as vscode from "vscode";
import type { CellText } from "./generated/CellText";
import type { CellTextParams } from "./generated/CellTextParams";
import { CELL_TEXT, FORGET_WAREHOUSE_COLUMNS, PREVIEW_CTE_COMMAND, PREVIEW_MODEL_COMMAND, RUN_SCRATCH_COMMAND, STATEMENT_LOG } from "./generated/methods";
import type { PreviewResult } from "./generated/PreviewResult";
import type { PreviewScope } from "./generated/PreviewScope";
import type { StatementLog } from "./generated/StatementLog";
import type { LiveMode } from "./live";
import { NOT_LIVE } from "./liveText";
import { NotRunning, type ProjectServer, type Projects } from "./projects";
import {
  entryKey,
  kindOfRun,
  NO_QUERIES,
  NO_QUERIES_MESSAGE,
  NOT_THE_SELECTED,
  queryPickItems,
  QueryList,
  uniqueTitles,
  type QueriesView,
} from "./queries";
import { isScratch, QueryRun, timeoutSeconds, type Preview, type RunHost, type RunOn, type Scope } from "./queryRun";
import { errorText } from "./reportDocuments";
import {
  Latest,
  parseResultsMessage,
  ROW_LIMITS,
  readBinaryFormat,
  rowsWord,
  showPage,
  sqlPreamble,
  toCsv,
  type BinaryFormat,
  type ResultsHostMessage,
  type ResultsView,
  type ResultsWebviewMessage,
} from "./results";
import type { RunTargets } from "./runTarget";
import { notSaidYes } from "./runTargetText";
import { StatementMark } from "./statementMark";
import type { ColumnTrace } from "./trace";

const SENT_SCHEME = "dbt-s2-sent";

/** A code lens passes a URI as text; menus and other commands pass a `Uri`. */
function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}

export class ResultsPanel implements vscode.WebviewViewProvider, vscode.TextDocumentContentProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private rowLimit: number;
  /** `dbtS2.live.binaryFormat`: how a binary column is shown until its header button switches it. */
  private binaryFormat: BinaryFormat;
  /** The queries, in the order they were made, and the one the panel shows. */
  private readonly list = new QueryList<QueryRun>();
  private readonly runNumbers = new Latest();
  private queryIds = 0;
  /** The server of the newest run: the idle screen asks it whether to say that dbt S2 must be live. */
  private lastServer: ProjectServer | undefined;
  /** Runs asked for so far: a run that waits for a question is dropped when a newer one was asked for meanwhile. */
  private requests = 0;
  /** The look-up of another target that a run waits for: a newer run stops it. */
  private asking: vscode.CancellationTokenSource | undefined;
  /** What the idle screen last said about live mode. */
  private idleLive = false;
  /** The context keys and the size of the list as they were last announced. */
  private announced = { hasResult: false, running: false, signature: "0/0" };
  private readonly changedQueries = new vscode.EventEmitter<void>();
  /** The list of queries, or how many of them run, changed. */
  readonly onDidChangeQueries = this.changedQueries.event;
  /** Marks the statement of the entry that is open, in its editor. */
  private readonly marks = new StatementMark();
  private readonly sent = new Map<string, string>();
  private readonly disposables: vscode.Disposable[] = [];
  private readonly host: RunHost = {
    rowLimit: () => this.rowLimit,
    around: (project, send) => this.projects.runs.around(project, send),
    nextRun: () => this.runNumbers.begin(),
    isSelected: (run) => this.list.selected === run,
    changed: (run) => this.onQueryChanged(run),
    resolved: (run) => this.onResolved(run),
  };

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
    private readonly live: LiveMode,
    private readonly trace: ColumnTrace,
    private readonly runTargets: RunTargets,
  ) {
    this.rowLimit = this.settingRowLimit();
    this.binaryFormat = this.settingBinaryFormat();
    this.disposables.push(
      vscode.window.registerWebviewViewProvider("dbtS2.results", this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.workspace.registerTextDocumentContentProvider(SENT_SCHEME, this),
      vscode.commands.registerCommand(PREVIEW_MODEL_COMMAND, (arg?: unknown) => this.previewIn(uriOf(arg), { kind: "model" })),
      vscode.commands.registerCommand(PREVIEW_CTE_COMMAND, (arg: unknown, name: unknown) =>
        typeof name === "string" ? this.previewIn(uriOf(arg), { kind: "cte", name }) : undefined,
      ),
      vscode.commands.registerCommand("dbtS2.previewCteAtCursor", () => {
        const editor = vscode.window.activeTextEditor;
        const position = editor?.selection.active;
        return this.previewIn(editor?.document.uri, position ? { kind: "at", position: { line: position.line, character: position.character } } : { kind: "model" });
      }),
      vscode.commands.registerCommand(RUN_SCRATCH_COMMAND, (arg?: unknown, line?: unknown, character?: unknown) => {
        const active = vscode.window.activeTextEditor?.selection.active;
        const uri = uriOf(arg);
        const at = typeof line === "number" ? { line, character: typeof character === "number" ? character : 0 } : active && { line: active.line, character: active.character };
        return this.runScratch(uri, at && { kind: "scratch", line: at.line, character: at.character });
      }),
      vscode.commands.registerCommand("dbtS2.runScratchFile", (arg?: unknown) => {
        const uri = uriOf(arg);
        const editor = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === uri?.toString());
        const selected = (editor?.selections ?? []).filter((selection) => !selection.isEmpty);
        return this.runScratch(uri, { kind: "scratchFile", selections: selected.map((s) => ({ start: { line: s.start.line, character: s.start.character }, end: { line: s.end.line, character: s.end.character } })) });
      }),
      vscode.commands.registerCommand("dbtS2.runScratchOnTarget", async (arg?: unknown) => {
        const uri = uriOf(arg);
        const editor = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === uri?.toString());
        const at = editor?.selection.active;
        if (await this.runTargets.choose(uri)) await this.runScratch(uri, at && { kind: "scratch", line: at.line, character: at.character });
      }),
      vscode.commands.registerCommand("dbtS2.cancelQuery", () => this.cancel()),
      vscode.commands.registerCommand("dbtS2.showQueries", () => this.showQueries()),
      vscode.commands.registerCommand("dbtS2.showStatementLog", () => this.showStatementLog()),
      vscode.commands.registerCommand("dbtS2.forgetWarehouseColumns", () => this.forgetWarehouseColumns()),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration("dbtS2.live.rowLimit") || event.affectsConfiguration("dbtS2.live.binaryFormat") || event.affectsConfiguration("dbtS2.live.timeoutSeconds")) {
          this.rowLimit = this.settingRowLimit();
          this.binaryFormat = this.settingBinaryFormat();
          this.post();
        }
      }),
      projects.onDidChange(() => this.onServerChange()),
      this.marks,
      this.changedQueries,
      vscode.workspace.onDidChangeTextDocument((event) => {
        const uri = event.document.uri.toString();
        const edited = event.contentChanges.length > 0;
        let cannotRerun = false;
        for (const entry of this.list.all) {
          if (entry.preview.uri.toString() !== uri) continue;
          const flipped = entry.documentChanged(edited);
          if (entry === this.list.selected) {
            this.marks.clear();
            cannotRerun = flipped;
          }
        }
        if (cannotRerun) this.post();
      }),
    );
  }

  private settingRowLimit(): number {
    const value = vscode.workspace.getConfiguration("dbtS2").get<number>("live.rowLimit") ?? 200;
    return (ROW_LIMITS as readonly number[]).includes(value) ? value : 200;
  }

  private settingBinaryFormat(): BinaryFormat {
    return readBinaryFormat(vscode.workspace.getConfiguration("dbtS2").get("live.binaryFormat"));
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    view.webview.options = { enableScripts: true, localResourceRoots: [root] };
    view.webview.html = this.html(view.webview, root);
    view.webview.onDidReceiveMessage((raw) => {
      const message = parseResultsMessage(raw);
      if (message) void this.onMessage(message);
    });
    view.onDidDispose(() => {
      this.view = undefined;
      this.projects.panelTabs.viewClosed("results");
    });
    void this.projects.panelTabs.viewOpened("results");
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "results.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "results.css"));
    const csp = [
      "default-src 'none'",
      `style-src ${webview.cspSource}`,
      `font-src ${webview.cspSource}`,
      `script-src 'nonce-${nonce}'`,
    ].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Results</title>
</head>
<body>
<div id="root"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }

  // What the webview is told

  /** The row of tabs and the time limit of the open query. */
  private queriesView(): QueriesView {
    const entries = this.list.all;
    if (entries.length === 0) return NO_QUERIES;
    const titles = uniqueTitles(entries.map((entry) => entry.title));
    const open = this.list.selected;
    return {
      tabs: entries.map((entry, index) => entry.tab(titles[index])),
      selected: open?.id ?? null,
      keepAlive: open?.keepAlive ?? false,
      timeoutSeconds: open ? (open.running ? open.timeoutSeconds : timeoutSeconds(open.preview.server)) : NO_QUERIES.timeoutSeconds,
      stopsAt: open?.stopsAt ?? null,
    };
  }

  /** The open query's view, and the row of tabs with it. */
  private post(): void {
    const open = this.list.selected;
    void this.send({
      type: "view",
      view: open?.view ?? this.idleView(),
      rowLimit: this.rowLimit,
      fileChanged: open?.fileChanged ?? false,
      run: open?.running ? open.ticket : 0,
      binaryFormat: this.binaryFormat,
      queries: this.queriesView(),
    });
  }

  private send(message: ResultsHostMessage): Thenable<boolean> | undefined {
    return this.view?.webview.postMessage(message);
  }

  private idleView(): ResultsView {
    this.idleLive = this.isLive(this.lastServer ?? this.projects.active());
    return { kind: "idle", live: this.idleLive };
  }

  private isLive(server: ProjectServer | undefined): boolean {
    return server?.status?.connection.phase === "live";
  }

  /** The context keys of the open query, and the event for what shows how many queries run: said when one changed. */
  private announce(): void {
    const running = this.list.runningCount;
    const now = { hasResult: typeof this.list.selected?.shown?.result.sql === "string", running: running > 0, signature: `${running}/${this.list.all.length}` };
    const setKey = (key: string, value: boolean) => void vscode.commands.executeCommand("setContext", key, value);
    if (now.hasResult !== this.announced.hasResult) setKey("dbtS2.hasResult", now.hasResult);
    if (now.running !== this.announced.running) setKey("dbtS2.queriesRunning", now.running);
    if (now.signature !== this.announced.signature) this.changedQueries.fire();
    this.announced = now;
  }

  /** How many queries run on the warehouse now. */
  queriesRunning(): number {
    return this.list.runningCount;
  }

  private onQueryChanged(run: QueryRun): void {
    this.announce();
    if (run === this.list.selected) this.post();
    // Another query than the open one: only the row of tabs goes, and the rows of the open query need not travel again.
    else void this.send({ type: "queries", queries: this.queriesView() });
  }

  /** The CTE at a cursor turned out to be one scope: an entry that held the same one is this query run before, and goes. */
  private onResolved(run: QueryRun): void {
    const { server, uri, scope } = run.preview;
    for (const same of this.list.rekey(run, entryKey(server.projectDir, uri.toString(), scope))) same.close();
  }

  private onServerChange(): void {
    // A run that waited for live mode is answered by going live: the idle screen comes back, as it did with one query.
    let dropped = false;
    for (const entry of [...this.list.all]) {
      if (entry.view.kind !== "offline" || entry.running || !this.isLive(entry.preview.server)) continue;
      this.list.close(entry.id);
      entry.close();
      dropped = true;
    }
    if (dropped) {
      this.announce();
      this.post();
    } else if (!this.list.selected && this.isLive(this.lastServer ?? this.projects.active()) !== this.idleLive) this.post();
  }

  // Entries

  private create(preview: Preview, key: string | undefined): QueryRun {
    const entry = new QueryRun(`q${++this.queryIds}`, preview, this.host);
    entry.key = key;
    // The oldest ended entries make room: the server forgets their rows.
    for (const gone of this.list.add(entry)) gone.close();
    return entry;
  }

  /**
   * The entry a run goes into: the one it runs again, else the one the entry rules name, else a new one. Only a run again
   * keeps what Keep alive was set to; a new query starts with its time limit.
   */
  private claim(preview: Preview, again: QueryRun | undefined): QueryRun {
    const key = entryKey(preview.server.projectDir, preview.uri.toString(), preview.scope);
    const same = again && this.list.find(again.id);
    const entry = same ?? this.list.reusable(key, kindOfRun(preview.scope)) ?? this.create(preview, key);
    if (!same) entry.keepAlive = false;
    entry.preview = preview;
    return entry;
  }

  /** The entry becomes the open one: a new run, or the user's choice of a tab. The caller tells the webview. */
  private select(entry: QueryRun): void {
    if (this.list.selected !== entry) {
      this.marks.clear();
      this.list.select(entry.id);
      this.restoreMark();
    }
    entry.unseen = false;
  }

  /** The user opens a tab, or picks a query. */
  private open(entry: QueryRun): void {
    this.select(entry);
    this.announce();
    this.post();
  }

  private closeQuery(id: string): void {
    const entry = this.list.find(id);
    if (!entry) return;
    const wasOpen = this.list.selected === entry;
    if (wasOpen) this.marks.clear();
    this.list.close(id);
    entry.close();
    if (wasOpen) {
      const next = this.list.selected;
      if (next) next.unseen = false;
      this.restoreMark();
    }
    this.announce();
    this.post();
  }

  private async showQueries(): Promise<void> {
    const open = this.queriesView();
    if (open.tabs.length === 0) {
      void vscode.window.showInformationMessage(NO_QUERIES_MESSAGE);
      return;
    }
    const picked = await vscode.window.showQuickPick(queryPickItems(open.tabs, Date.now()), { title: "dbt S2: queries", placeHolder: "The query the Results panel shows" });
    const entry = picked && this.list.find(picked.id);
    if (!entry) return;
    this.open(entry);
    await this.reveal();
  }

  private cancel(): void {
    const open = this.list.selected;
    if (open?.running) open.cancel();
    else if (this.list.runningCount > 0) void vscode.window.showInformationMessage(NOT_THE_SELECTED);
  }

  /** The user chose an entry of the strip: the panel shows it, and the editor shows its statement. */
  private async openEntry(index: number): Promise<void> {
    const entry = this.list.selected;
    const range = entry?.openEntry(index);
    if (entry && range) await this.marks.show(entry.preview.uri, range, true);
  }

  /** The query that is shown again gets the mark it had, where its file is shown. */
  private restoreMark(): void {
    const open = this.list.selected;
    if (open?.mark) void this.marks.show(open.preview.uri, open.mark, false);
  }

  // Runs

  private async reveal(): Promise<void> {
    if (this.view) {
      this.view.show(true);
      return;
    }
    await this.projects.panelTabs.settled();
    await vscode.commands.executeCommand("dbtS2.results.focus");
    await vscode.commands.executeCommand("workbench.action.focusActiveEditorGroup");
  }

  private async previewIn(uri: vscode.Uri | undefined, scope: PreviewScope): Promise<void> {
    const server = this.projects.forUri(uri);
    if (!uri || !server || !uri.fsPath.endsWith(".sql")) {
      void vscode.window.showInformationMessage("dbt S2 previews a model: open a model's .sql file of a dbt project first.");
      return;
    }
    await this.run({ server, uri, scope });
  }

  /** Scratch SQL runs in the project its document belongs to; `scope` is none when there is no cursor to run at. */
  private async runScratch(uri: vscode.Uri | undefined, scope: Scope | undefined): Promise<void> {
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === uri?.toString());
    const route = this.projects.routeFor(document);
    if (!uri || !route || !scope) {
      void vscode.window.showInformationMessage("dbt S2 runs scratch SQL: open a .sql file that is no model of a dbt project first.");
      return;
    }
    await this.run({ server: route.server, uri, scope });
  }

  /** Shows a failure of a run that never reached the server, in the entry the run would have used. */
  private refuse(preview: Preview, again: QueryRun | undefined, show: (entry: QueryRun) => void): void {
    const entry = this.claim(preview, again);
    this.select(entry);
    show(entry);
  }

  /** `again`: the entry that is run again; a run of a new thing finds its entry by the entry rules. */
  private async run(preview: Preview, again?: QueryRun): Promise<void> {
    const { server } = preview;
    this.lastServer = server;
    const request = ++this.requests;
    this.asking?.cancel();
    await this.reveal();
    if (!server.running) return this.refuse(preview, again, (entry) => entry.show({ kind: "error", message: new NotRunning(server).message }));
    if (!this.isLive(server)) return this.refuse(preview, again, (entry) => entry.show({ kind: "offline", message: NOT_LIVE }));
    const runOn = isScratch(preview.scope) ? this.runTargets.otherTarget(server, preview.uri) : undefined;
    let target: RunOn | undefined;
    if (runOn) {
      // The panel shows what it showed until the user has said yes: nothing runs before.
      const asking = new vscode.CancellationTokenSource();
      this.asking = asking;
      try {
        const accepted = await this.runTargets.accept(server, runOn, asking.token);
        if (request !== this.requests) return;
        if (!accepted) return this.refuse(preview, again, (entry) => entry.fail(new Error(notSaidYes(runOn))));
        target = { name: runOn, accepted };
      } catch (error) {
        if (request === this.requests) this.refuse(preview, again, (entry) => entry.fail(error));
        return;
      } finally {
        if (this.asking === asking) this.asking = undefined;
        asking.dispose();
      }
    }
    const entry = this.claim(preview, again);
    this.marks.clear();
    this.select(entry);
    await entry.start(preview, target);
  }

  private async onMessage(message: ResultsWebviewMessage): Promise<void> {
    const open = this.list.selected;
    switch (message.type) {
      case "ready":
        this.post();
        return;
      case "rerun":
        if (open && !open.fileChanged) await this.run(open.preview, open);
        return;
      case "cancel":
        return this.cancel();
      case "goLive": {
        const waiting = open?.view.kind === "offline" ? open : undefined;
        const server = waiting?.preview.server ?? (await this.projects.choose());
        if (!server) return;
        const live = await this.live.goLiveFor(server);
        if (live && waiting) await this.run(waiting.preview, waiting);
        else if (live) this.post();
        return;
      }
      case "openEntry":
        return this.openEntry(message.index);
      case "selectQuery": {
        const entry = this.list.find(message.id);
        if (entry && entry !== open) this.open(entry);
        return;
      }
      case "closeQuery":
        return this.closeQuery(message.id);
      case "keepAlive":
        open?.setKeepAlive(message.on);
        return;
      case "rerunKeptAlive":
        if (!open) return;
        open.setKeepAlive(true);
        if (!open.fileChanged && !open.running) await this.run(open.preview, open);
        return;
      case "rowLimit": {
        this.rowLimit = message.rowLimit;
        const ended = open?.view.kind === "result" || (open?.view.kind === "run" && open.view.run.elapsedMs !== undefined);
        if (open && ended && !open.fileChanged) await this.run(open.preview, open);
        else this.post();
        return;
      }
      case "variant":
        if (open) await this.run({ ...open.preview, variant: message.variant }, open);
        return;
      case "copy":
        await vscode.env.clipboard.writeText(message.text);
        vscode.window.setStatusBarMessage(`dbt S2: copied ${message.what}`, 3000);
        return;
      case "openSql":
        return this.openSql();
      case "bookmark":
        await vscode.commands.executeCommand("dbtS2.bookmarkQuery");
        return;
      case "saveCsv":
        return this.saveCsv(message.textColumns);
      case "trace": {
        const shown = open?.shown;
        const column = shown?.result.page?.columns[message.column];
        if (!shown || !column || !shown.result.node) return;
        await this.trace.showColumn(shown.server, { node: shown.result.node, display: shown.result.model, column: column.name.toLowerCase() });
        return;
      }
      case "cellText": {
        const server = open?.shown?.server;
        if (!server) return;
        const params: CellTextParams = { resultId: message.resultId, row: message.row, column: message.column };
        try {
          const answer = await server.request<CellText>(CELL_TEXT, params);
          void this.send({ type: "cellText", ...params, text: answer.text });
        } catch (error) {
          void this.send({ type: "cellText", ...params, text: null, error: errorText(error) });
        }
        return;
      }
    }
  }

  /** The result on screen, with the project it was asked of. */
  shownResult(): { server: ProjectServer; result: PreviewResult } | undefined {
    return this.list.selected?.shown;
  }

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.sent.get(uri.toString()) ?? "-- This statement is no longer kept. Preview again to see it.\n";
  }

  private async openSql(): Promise<void> {
    const result = this.shownResult()?.result;
    if (!result) return;
    if (result.sql === null) {
      void vscode.window.showInformationMessage("dbt S2 could not build a statement for this preview, so there is no SQL to show.");
      return;
    }
    const name = result.cte ? `${result.model}.${result.cte}` : result.model;
    const uri = vscode.Uri.from({ scheme: SENT_SCHEME, path: `/${name}.sql`, query: String(result.resultId) });
    this.sent.set(uri.toString(), `${sqlPreamble(result)}\n${result.sql}\n`);
    const document = await vscode.workspace.openTextDocument(uri);
    await vscode.languages.setTextDocumentLanguage(document, "sql");
    await vscode.window.showTextDocument(document, { preview: true, viewColumn: vscode.ViewColumn.Beside });
  }

  /** The rows the panel shows, in a file the user picks; the binary columns of `textColumns` as text, as they are shown. */
  private async saveCsv(textColumns: number[]): Promise<void> {
    const shown = this.shownResult();
    const page = shown?.result.page;
    if (!shown || !page) return;
    const name = shown.result.cte ? `${shown.result.model}.${shown.result.cte}` : shown.result.model;
    const uri = await vscode.window.showSaveDialog({
      title: "dbt S2: save the rows as CSV",
      defaultUri: vscode.Uri.joinPath(shown.server.folder.uri, `${name}.csv`),
      filters: { CSV: ["csv"] },
    });
    if (!uri) return;
    try {
      const shownPage = showPage(page, (_column, index) => (textColumns.includes(index) ? "text" : "hex"));
      await vscode.workspace.fs.writeFile(uri, new TextEncoder().encode(toCsv(shownPage)));
      vscode.window.setStatusBarMessage(`dbt S2: saved ${rowsWord(page.rows.length)} to ${path.basename(uri.fsPath)}`, 3000);
    } catch (error) {
      void vscode.window.showErrorMessage(`dbt S2 could not save ${path.basename(uri.fsPath)}: ${errorText(error)}`);
    }
  }

  private async showStatementLog(): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    try {
      const log = await server.request<StatementLog>(STATEMENT_LOG);
      if (!log.exists) {
        void vscode.window.showInformationMessage(`Nothing was sent to the warehouse so far. dbt S2 writes every statement it sends to ${log.path}.`);
        return;
      }
      await vscode.window.showTextDocument(vscode.Uri.file(log.path), { preview: true });
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async forgetWarehouseColumns(): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    try {
      await server.request(FORGET_WAREHOUSE_COLUMNS);
      void vscode.window.showInformationMessage(`dbt S2 forgot the warehouse columns of ${server.name}: lineage is traced from YAML alone again.`);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  dispose(): void {
    for (const entry of this.list.all) entry.dispose();
    for (const d of this.disposables) d.dispose();
  }
}
