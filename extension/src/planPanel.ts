// The plan diagram: an editor tab beside the code, drawn by a webview from the server's plan.

import * as crypto from "node:crypto";
import * as vscode from "vscode";
import type { PlanResult } from "./generated/PlanResult";
import { isPlanLocation, panelTitle, parsePlanMessage, viewOf, type PlanHostMessage, type PlanView, type PlanWebviewMessage } from "./planBridge";
import { PLAN_TEXT, stepKey } from "./planCards";

/** What the diagram's own buttons ask of the plan under the Explain row. */
export interface PlanDiagramActions {
  profile(): void;
  openRaw(): void;
}

const VIEW_TYPE = "dbtS2.planDiagram";

export class PlanDiagram implements vscode.Disposable {
  private panel: vscode.WebviewPanel | undefined;
  private ready = false;
  private view: PlanView | undefined;
  private title: string | undefined;

  constructor(
    private readonly extensionUri: vscode.Uri,
    private readonly actions: PlanDiagramActions,
  ) {}

  /** Draws a result, in a tab opened beside the code if there is none yet. The code keeps the cursor. */
  show(result: PlanResult): void {
    this.view = viewOf(result);
    this.title = panelTitle(result);
    this.open();
    this.send({ type: "view", view: this.view });
  }

  /** Brings the tab back with what it last showed; before any plan, with the way to get one. */
  reveal(): void {
    this.open();
    this.send({ type: "view", view: this.view ?? { kind: "message", text: PLAN_TEXT.none, working: false } });
  }

  /** What happened to the plan, in a tab that is already open: it is never opened for a message. */
  follow(view: PlanView): void {
    if (!this.panel) return;
    this.view = view;
    this.send({ type: "view", view });
  }

  select(path: readonly number[]): void {
    this.send({ type: "select", key: stepKey(path) });
  }

  private open(): void {
    if (this.panel) {
      this.panel.title = this.title ?? this.panel.title;
      this.panel.reveal(undefined, true);
      return;
    }
    const root = vscode.Uri.joinPath(this.extensionUri, "out", "webview");
    const panel = vscode.window.createWebviewPanel(
      VIEW_TYPE,
      this.title ?? "Query Plan",
      { viewColumn: vscode.ViewColumn.Beside, preserveFocus: true },
      { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [root] },
    );
    panel.webview.html = this.html(panel.webview, root);
    panel.webview.onDidReceiveMessage((raw) => this.onMessage(parsePlanMessage(raw)));
    panel.onDidDispose(() => {
      this.panel = undefined;
      this.ready = false;
    });
    this.panel = panel;
  }

  private send(message: PlanHostMessage): void {
    if (this.ready) void this.panel?.webview.postMessage(message);
  }

  private onMessage(message: PlanWebviewMessage | undefined): void {
    switch (message?.type) {
      case "ready":
        this.ready = true;
        if (this.view) this.send({ type: "view", view: this.view });
        return;
      case "profile":
        return this.actions.profile();
      case "openRaw":
        return this.actions.openRaw();
      case "open": {
        if (!isPlanLocation(this.view, message.uri, message.range)) return;
        const { start, end } = message.range;
        const selection = new vscode.Range(start.line, start.character, end.line, end.character);
        void vscode.window.showTextDocument(vscode.Uri.parse(message.uri), { selection, viewColumn: vscode.ViewColumn.One, preview: true });
        return;
      }
    }
  }

  private html(webview: vscode.Webview, root: vscode.Uri): string {
    const nonce = crypto.randomBytes(16).toString("base64");
    const script = webview.asWebviewUri(vscode.Uri.joinPath(root, "plan.js"));
    const style = webview.asWebviewUri(vscode.Uri.joinPath(root, "plan.css"));
    const csp = ["default-src 'none'", `style-src ${webview.cspSource}`, `font-src ${webview.cspSource}`, `script-src 'nonce-${nonce}'`].join("; ");
    return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<link rel="stylesheet" href="${style}">
<title>Query Plan</title>
</head>
<body>
<div id="root"></div>
<script nonce="${nonce}" src="${script}"></script>
</body>
</html>`;
  }

  dispose(): void {
    this.panel?.dispose();
  }
}
