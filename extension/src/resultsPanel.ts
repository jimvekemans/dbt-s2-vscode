// The Results panel: rows of a model or CTE, previewed through dbtS2/previewRows.

import * as crypto from "node:crypto";
import * as path from "node:path";
import * as vscode from "vscode";
import { noLineageOf } from "./bridge";
import type { AcceptedTarget } from "./generated/AcceptedTarget";
import type { CellText } from "./generated/CellText";
import type { CellTextParams } from "./generated/CellTextParams";
import { CELL_TEXT, FORGET_WAREHOUSE_COLUMNS, PREVIEW_CTE_COMMAND, PREVIEW_MODEL_COMMAND, PREVIEW_ROWS, RUN_SCRATCH, RUN_SCRATCH_COMMAND, STATEMENT_LOG } from "./generated/methods";
import type { PreviewParams } from "./generated/PreviewParams";
import type { PreviewResult } from "./generated/PreviewResult";
import type { PreviewScope } from "./generated/PreviewScope";
import type { RenderVariantName } from "./generated/RenderVariantName";
import type { ScratchRunParams } from "./generated/ScratchRunParams";
import type { StatementLog } from "./generated/StatementLog";
import type { LiveMode } from "./live";
import type { RunTargets } from "./runTarget";
import { notSaidYes } from "./runTargetText";
import { NOT_LIVE } from "./liveText";
import { NotRunning, type ProjectServer, type Projects } from "./projects";
import { errorText } from "./reportDocuments";
import {
  Latest,
  parseResultsMessage,
  ROW_LIMITS,
  rowsWord,
  sqlPreamble,
  toCsv,
  type ResultsHostMessage,
  type ResultsView,
  type ResultsWebviewMessage,
} from "./results";
import type { ColumnTrace } from "./trace";

const SENT_SCHEME = "dbt-s2-sent";

/** A model or CTE previewed, or the statement at a cursor of a scratch file run. */
type Scope = PreviewScope | { kind: "scratch"; line: number; character: number };

interface Preview {
  server: ProjectServer;
  uri: vscode.Uri;
  scope: Scope;
  variant?: RenderVariantName;
}

/** A scratch statement's target when it is not the editor's, and where the user said yes to connecting. */
interface RunOn {
  name: string;
  accepted: AcceptedTarget;
}

function modelName(uri: vscode.Uri): string {
  return path.basename(uri.fsPath, ".sql");
}

function describe(preview: Preview, runOn: string | undefined): string {
  const model = modelName(preview.uri);
  switch (preview.scope.kind) {
    case "model":
      return `Previewing ${model}…`;
    case "cte":
      return `Previewing ${preview.scope.name} in ${model}…`;
    case "at":
      return `Previewing the CTE at line ${preview.scope.position.line + 1} of ${model}…`;
    case "scratch":
      return `Running line ${preview.scope.line + 1} of ${path.basename(preview.uri.path)}${runOn ? ` on ${runOn}` : ""}…`;
  }
}

/** A code lens passes a URI as text; menus and other commands pass a `Uri`. */
function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}

export class ResultsPanel implements vscode.WebviewViewProvider, vscode.TextDocumentContentProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private state: ResultsView = { kind: "idle", live: false };
  private rowLimit: number;
  private last: Preview | undefined;
  private shown: { server: ProjectServer; result: PreviewResult } | undefined;
  private waitingForLive: Preview | undefined;
  private readonly latest = new Latest();
  /** Runs asked for so far: a run that waits for a question is dropped when a newer one was asked for meanwhile. */
  private requests = 0;
  /** The look-up of another target that a run waits for: a newer run stops it. */
  private asking: vscode.CancellationTokenSource | undefined;
  private running: { ticket: number; cancel: vscode.CancellationTokenSource } | undefined;
  private readonly sent = new Map<string, string>();
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
    private readonly live: LiveMode,
    private readonly trace: ColumnTrace,
    private readonly runTargets: RunTargets,
  ) {
    this.rowLimit = this.settingRowLimit();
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
        return this.runScratchIn(uri, at);
      }),
      vscode.commands.registerCommand("dbtS2.runScratchOnTarget", async (arg?: unknown) => {
        const uri = uriOf(arg);
        const editor = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === uri?.toString());
        const at = editor?.selection.active;
        if (await this.runTargets.choose(uri)) await this.runScratchIn(uri, at && { line: at.line, character: at.character });
      }),
      vscode.commands.registerCommand("dbtS2.cancelQuery", () => this.cancel()),
      vscode.commands.registerCommand("dbtS2.showStatementLog", () => this.showStatementLog()),
      vscode.commands.registerCommand("dbtS2.forgetWarehouseColumns", () => this.forgetWarehouseColumns()),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration("dbtS2.live.rowLimit")) {
          this.rowLimit = this.settingRowLimit();
          this.post(this.state);
        }
      }),
      projects.onDidChange(() => this.onServerChange()),
    );
  }

  private settingRowLimit(): number {
    const value = vscode.workspace.getConfiguration("dbtS2").get<number>("live.rowLimit") ?? 200;
    return (ROW_LIMITS as readonly number[]).includes(value) ? value : 200;
  }

  private timeoutSeconds(server: ProjectServer): number {
    const value = vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<number>("live.timeoutSeconds") ?? 60;
    return Math.min(600, Math.max(1, Math.round(value)));
  }

  private fallbackTarget(server: ProjectServer): string {
    return (vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("live.fallbackTarget") ?? "").trim();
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

  private post(view: ResultsView): void {
    this.state = view;
    void this.send({ type: "view", view, rowLimit: this.rowLimit });
  }

  private send(message: ResultsHostMessage): Thenable<boolean> | undefined {
    return this.view?.webview.postMessage(message);
  }

  private isLive(server: ProjectServer | undefined): boolean {
    return server?.status?.connection.phase === "live";
  }

  private onServerChange(): void {
    const server = this.last?.server ?? this.projects.active();
    if (this.state.kind === "idle" && this.state.live !== this.isLive(server)) this.post({ kind: "idle", live: this.isLive(server) });
    else if (this.state.kind === "offline" && this.isLive(server)) this.post({ kind: "idle", live: true });
  }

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

  private async runScratchIn(uri: vscode.Uri | undefined, at: { line: number; character: number } | undefined): Promise<void> {
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === uri?.toString());
    const route = this.projects.routeFor(document);
    if (!uri || !route || at === undefined) {
      void vscode.window.showInformationMessage("dbt S2 runs scratch SQL: open a .sql file that is no model of a dbt project first.");
      return;
    }
    await this.run({ server: route.server, uri, scope: { kind: "scratch", line: at.line, character: at.character } });
  }

  private async run(preview: Preview): Promise<void> {
    const { server } = preview;
    this.last = preview;
    const request = ++this.requests;
    this.asking?.cancel();
    await this.reveal();
    if (!server.running) return this.post({ kind: "error", message: new NotRunning(server).message });
    if (!this.isLive(server)) {
      this.waitingForLive = preview;
      return this.post({ kind: "offline", message: NOT_LIVE });
    }
    const runOn = preview.scope.kind === "scratch" ? this.runTargets.otherTarget(server, preview.uri) : undefined;
    let target: RunOn | undefined;
    if (runOn) {
      // The panel shows what it showed until the user has said yes: nothing runs before.
      const asking = new vscode.CancellationTokenSource();
      this.asking = asking;
      try {
        const accepted = await this.runTargets.accept(server, runOn, asking.token);
        if (request !== this.requests) return;
        if (!accepted) return this.showFailure(preview, new Error(notSaidYes(runOn)));
        target = { name: runOn, accepted };
      } catch (error) {
        if (request === this.requests) this.showFailure(preview, error);
        return;
      } finally {
        if (this.asking === asking) this.asking = undefined;
        asking.dispose();
      }
    }
    const ticket = this.latest.begin();
    const cancel = new vscode.CancellationTokenSource();
    this.running = { ticket, cancel };
    this.post({ kind: "running", what: describe(preview, runOn), startedAt: Date.now() });
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === preview.uri.toString());
    let result: PreviewResult;
    try {
      result = await this.ask(preview, document, cancel.token, target);
    } catch (error) {
      if (!this.latest.isCurrent(ticket)) return;
      return this.showFailure(preview, error);
    } finally {
      if (this.running?.ticket === ticket) this.running = undefined;
      cancel.dispose();
    }
    // A newer preview replaced this one; the server has stopped it.
    if (!this.latest.isCurrent(ticket)) return;
    if (this.last === preview && preview.scope.kind !== "scratch") {
      this.last = { ...preview, scope: result.cte ? { kind: "cte", name: result.cte } : { kind: "model" } };
    }
    this.shown = { server, result };
    this.post({ kind: "result", result });
  }

  private showFailure(preview: Preview, error: unknown): void {
    const message = noLineageOf(error)?.message ?? errorText(error);
    if (message.includes(NOT_LIVE)) {
      this.waitingForLive = preview;
      return this.post({ kind: "offline", message: NOT_LIVE });
    }
    this.post({ kind: "error", message });
  }

  /** `runOn`: for a scratch statement, the target it runs on when that is not the editor's. */
  private async ask(
    preview: Preview,
    document: vscode.TextDocument | undefined,
    token: vscode.CancellationToken,
    runOn: RunOn | undefined,
  ): Promise<PreviewResult> {
    const { server, scope } = preview;
    const uri = preview.uri.toString();
    const timeoutSeconds = this.timeoutSeconds(server);
    if (scope.kind === "scratch") {
      const params: ScratchRunParams = { textDocument: { uri }, line: scope.line, character: scope.character, rowLimit: this.rowLimit, timeoutSeconds };
      if (runOn) {
        params.target = runOn.name;
        params.accepted = runOn.accepted;
      }
      return server.request<PreviewResult>(RUN_SCRATCH, params, token);
    }
    const params: PreviewParams = { textDocument: { uri }, scope, rowLimit: this.rowLimit, timeoutSeconds, unsaved: document?.isDirty ?? false };
    const fallbackTarget = this.fallbackTarget(server);
    if (fallbackTarget) params.fallbackTarget = fallbackTarget;
    if (preview.variant) params.variant = preview.variant;
    return server.request<PreviewResult>(PREVIEW_ROWS, params, token);
  }

  private cancel(): void {
    this.running?.cancel.cancel();
  }

  private async onMessage(message: ResultsWebviewMessage): Promise<void> {
    switch (message.type) {
      case "ready": {
        if (this.state.kind === "idle") this.state = { kind: "idle", live: this.isLive(this.last?.server ?? this.projects.active()) };
        this.post(this.state);
        return;
      }
      case "rerun":
        if (this.last) await this.run(this.last);
        return;
      case "cancel":
        return this.cancel();
      case "goLive": {
        const preview = this.waitingForLive ?? this.last;
        const server = preview?.server ?? (await this.projects.choose());
        if (!server) return;
        const live = await this.live.goLiveFor(server);
        this.waitingForLive = undefined;
        if (live && preview) await this.run(preview);
        else if (live) this.post({ kind: "idle", live: true });
        return;
      }
      case "rowLimit":
        this.rowLimit = message.rowLimit;
        if (this.last && this.state.kind === "result") await this.run(this.last);
        else this.post(this.state);
        return;
      case "variant":
        if (this.last) await this.run({ ...this.last, variant: message.variant });
        return;
      case "copy":
        await vscode.env.clipboard.writeText(message.text);
        vscode.window.setStatusBarMessage(`dbt S2: copied ${message.what}`, 3000);
        return;
      case "openSql":
        return this.openSql();
      case "saveCsv":
        return this.saveCsv();
      case "trace": {
        const shown = this.shown;
        const column = shown?.result.page?.columns[message.column];
        if (!shown || !column || !shown.result.node) return;
        await this.trace.showColumn(shown.server, { node: shown.result.node, display: shown.result.model, column: column.name.toLowerCase() });
        return;
      }
      case "cellText": {
        const server = this.shown?.server;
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

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.sent.get(uri.toString()) ?? "-- This statement is no longer kept. Preview again to see it.\n";
  }

  private async openSql(): Promise<void> {
    const result = this.shown?.result;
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

  /** The rows the panel shows, in a file the user picks. */
  private async saveCsv(): Promise<void> {
    const shown = this.shown;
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
      await vscode.workspace.fs.writeFile(uri, new TextEncoder().encode(toCsv(page)));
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
    this.running?.cancel.dispose();
    for (const d of this.disposables) d.dispose();
  }
}
