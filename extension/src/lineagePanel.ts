// The Lineage panel: a webview fed by dbtS2/neighbourhood.

import * as crypto from "node:crypto";
import * as path from "node:path";
import * as vscode from "vscode";
import {
  classifyRequestError,
  looksDisabled,
  noticeFor,
  parseWebviewMessage,
  type Failure,
  type GraphRequest,
  type HostMessage,
  type NoticeActionId,
  type PanelState,
} from "./bridge";
import { columnAtCursor, pickOneColumn } from "./cursor";
import type { GraphPayload } from "./generated/GraphPayload";
import { INSTALL_PACKAGES, NEIGHBOURHOOD, REINDEX } from "./generated/methods";
import type { NeighbourhoodParams } from "./generated/NeighbourhoodParams";
import { NotRunning, type ProjectServer, type Projects } from "./projects";

interface Pending {
  server: ProjectServer;
  params: NeighbourhoodParams;
  /** The editor file this came from, for the "not a model" notices. */
  file?: vscode.Uri;
}

export class LineagePanel implements vscode.WebviewViewProvider, vscode.Disposable {
  private view: vscode.WebviewView | undefined;
  private state: PanelState = { kind: "notice", notice: noticeFor({ cause: "noEditor" }) };
  private last: Pending | undefined;
  private sequence = 0;
  private openedFromPanel: string | undefined;
  private timer: NodeJS.Timeout | undefined;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly projects: Projects,
  ) {
    this.disposables.push(
      vscode.window.registerWebviewViewProvider("dbtS2.lineage", this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.commands.registerCommand("dbtS2.showLineage", () => this.showForCursor()),
      vscode.window.onDidChangeActiveTextEditor((editor) => {
        clearTimeout(this.timer);
        this.timer = setTimeout(() => this.followEditor(editor), 200);
      }),
      projects.onDidChange((server) => this.onServerChange(server)),
    );
  }

  resolveWebviewView(view: vscode.WebviewView): void {
    this.view = view;
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    view.webview.options = { enableScripts: true, localResourceRoots: [root] };
    view.webview.html = this.html(view.webview, root);
    view.webview.onDidReceiveMessage((raw) => this.onMessage(raw));
    view.onDidChangeVisibility(() => {
      if (view.visible && !this.last) this.followEditor(vscode.window.activeTextEditor);
    });
    view.onDidDispose(() => (this.view = undefined));
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "main.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "main.css"));
    const csp = [
      "default-src 'none'",
      `style-src ${webview.cspSource}`,
      `font-src ${webview.cspSource}`,
      `img-src ${webview.cspSource} data:`,
      `script-src 'nonce-${nonce}'`,
    ].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Lineage</title>
</head>
<body>
<div id="root"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }

  private post(state: PanelState): void {
    this.state = state;
    const message: HostMessage = { type: "state", state };
    void this.view?.webview.postMessage(message);
  }

  private depth(server: ProjectServer): number {
    return Math.max(1, vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<number>("lineage.depth") ?? 1);
  }

  private followEditor(editor: vscode.TextEditor | undefined): void {
    if (!this.view?.visible) return;
    const uri = editor?.document.uri;
    if (!uri || uri.scheme !== "file") return;
    if (this.openedFromPanel === uri.toString()) {
      this.openedFromPanel = undefined;
      return;
    }
    const server = this.projects.forUri(uri);
    if (!server) return;
    if (!/\.(sql|csv)$/i.test(uri.fsPath)) return;
    if (this.last?.file?.toString() === uri.toString() && this.state.kind === "graph" && this.state.graph.column === null) return;
    const depth = this.depth(server);
    void this.load({ server, file: uri, params: { textDocument: { uri: uri.toString() }, upstream: depth, downstream: depth } });
  }

  private async showForCursor(): Promise<void> {
    await vscode.commands.executeCommand("dbtS2.lineage.focus");
    const editor = vscode.window.activeTextEditor;
    const server = this.projects.forUri(editor?.document.uri);
    if (!editor || !server) {
      this.post({ kind: "notice", notice: noticeFor({ cause: "noEditor" }) });
      return;
    }
    const depth = this.depth(server);
    let found;
    try {
      found = await columnAtCursor(this.projects, editor);
    } catch {
      found = undefined;
    }
    const column = found ? await pickOneColumn(found.at, "show which one?") : undefined;
    const params: NeighbourhoodParams = column
      ? { node: column.node, column: column.column, upstream: depth, downstream: depth }
      : { textDocument: { uri: editor.document.uri.toString() }, upstream: depth, downstream: depth };
    await this.load({ server, file: editor.document.uri, params });
  }

  private async load(pending: Pending): Promise<void> {
    const seq = ++this.sequence;
    this.last = pending;
    const { server, params } = pending;
    if (server.state.kind === "missing") return this.fail({ cause: "noServer", problem: server.state.problem });
    if (server.state.kind === "failed") return this.fail({ cause: "serverError", message: server.state.message });
    if (server.status?.phase === "packagesMissing") return this.fail({ cause: "packages" });
    if (!server.running || !server.status) return this.fail({ cause: "indexing", models: 0 });
    this.post({ kind: "loading" });
    let graph: GraphPayload;
    try {
      graph = await server.request<GraphPayload>(NEIGHBOURHOOD, params);
    } catch (error) {
      if (seq !== this.sequence) return;
      return this.fail(await this.explain(error, pending));
    }
    if (seq !== this.sequence) return;
    const request: GraphRequest = {
      node: graph.centre,
      column: graph.column,
      upstream: params.upstream ?? 1,
      downstream: params.downstream ?? 1,
    };
    this.post({ kind: "graph", graph, request });
  }

  private async explain(error: unknown, pending: Pending): Promise<Failure> {
    if (error instanceof NotRunning) return { cause: "indexing", models: 0 };
    const kind = classifyRequestError(error);
    if (kind === "indexing") return { cause: "indexing", models: pending.server.status?.models ?? 0 };
    if (kind === "noMatch" && pending.file) {
      const file = path.basename(pending.file.fsPath);
      if (!/\.sql$/i.test(file)) return { cause: "notModel", file };
      try {
        const text = (await vscode.workspace.openTextDocument(pending.file)).getText();
        if (looksDisabled(text)) return { cause: "disabled", file };
      } catch {
        // Unreadable file: treat as not a model.
      }
      const hover = await vscode.commands.executeCommand<vscode.Hover[]>(
        "vscode.executeHoverProvider",
        pending.file,
        new vscode.Position(0, 0),
      );
      const said = (hover ?? []).flatMap((h) => h.contents.map((c) => (typeof c === "string" ? c : c.value))).join(" ");
      if (/not an enabled model/i.test(said)) return { cause: "orphan", file };
      return { cause: "notModel", file };
    }
    return { cause: "serverError", message: (error as Error)?.message ?? String(error) };
  }

  private fail(failure: Failure): void {
    this.post({ kind: "notice", notice: noticeFor(failure) });
  }

  private onServerChange(server: ProjectServer | undefined): void {
    if (!server || !this.last || this.last.server !== server) return;
    const phase = server.status?.phase;
    const showingNotice = this.state.kind === "notice";
    if (phase === "ready" && (showingNotice || (this.state.kind === "graph" && this.state.graph.stale))) {
      void this.load(this.last);
    } else if (showingNotice && phase === "indexing") {
      this.fail({ cause: "indexing", models: server.status?.models ?? 0 });
    } else if (showingNotice && phase === "packagesMissing") {
      this.fail({ cause: "packages" });
    } else if (server.state.kind === "missing" || server.state.kind === "failed") {
      void this.load(this.last);
    }
  }

  private onMessage(raw: unknown): void {
    const message = parseWebviewMessage(raw);
    if (!message) return;
    switch (message.type) {
      case "ready":
        if (this.state.kind === "notice" && !this.last) this.followEditor(vscode.window.activeTextEditor);
        this.post(this.state);
        break;
      case "request": {
        const server = this.last?.server ?? this.projects.active();
        if (!server) return;
        const r = message.request;
        void this.load({
          server,
          params: { node: r.node, column: r.column ?? undefined, upstream: r.upstream, downstream: r.downstream },
        });
        break;
      }
      case "open": {
        this.openedFromPanel = message.uri;
        void vscode.window.showTextDocument(vscode.Uri.parse(message.uri), { preview: true });
        break;
      }
      case "action":
        void this.act(message.action);
        break;
    }
  }

  private async act(action: NoticeActionId): Promise<void> {
    const server = this.last?.server ?? this.projects.active();
    switch (action) {
      case "showLog":
        this.projects.output.show(true);
        return;
      case "serverSetting":
        await vscode.commands.executeCommand("workbench.action.openSettings", "dbtS2.server.path");
        return;
      case "retry":
        if (this.last) await this.load(this.last);
        return;
    }
    if (!server) return;
    try {
      if (action === "installPackages") {
        await server.request(INSTALL_PACKAGES);
        this.fail({ cause: "indexing", models: 0 });
      } else if (action === "reindex") await server.request(REINDEX);
      else if (action === "restart") await this.projects.restart(server);
    } catch (error) {
      this.fail({ cause: "serverError", message: (error as Error).message });
    }
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
  }
}
