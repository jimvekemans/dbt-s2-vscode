// Query Plan: SingleStore's plan of a model, CTE or scratch statement as a tree in the
// side bar, flagged steps first in sight; Profile asks first, then shows what each step did.

import * as vscode from "vscode";
import { EXPLAIN_COMMAND, EXPLAIN_QUERY, PROFILE_QUERY } from "./generated/methods";
import type { PlanParams } from "./generated/PlanParams";
import type { PlanResult } from "./generated/PlanResult";
import type { PlanStep } from "./generated/PlanStep";
import { viewOf } from "./planBridge";
import { NOT_LIVE } from "./liveText";
import { describeMoves, PLAN_TEXT } from "./planCards";
import { PlanDiagram } from "./planPanel";
import { gatherFindings, stepDescription, stepLabel } from "./planText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

type Node = { type: "step"; step: PlanStep; path: number[] } | { type: "message"; text: string; tooltip?: string; icon: string };

interface Asked {
  server: ProjectServer;
  uri: vscode.Uri;
  line: number | undefined;
  character: number | undefined;
}

export class QueryPlan implements vscode.TreeDataProvider<Node>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly view: vscode.TreeView<Node>;
  private result: PlanResult | undefined;
  private message: Node | undefined;
  private asked: Asked | undefined;
  private running: vscode.CancellationTokenSource | undefined;
  private readonly diagram: PlanDiagram;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    extensionUri: vscode.Uri,
    private readonly projects: Projects,
  ) {
    this.view = vscode.window.createTreeView("dbtS2.queryPlan", { treeDataProvider: this, showCollapseAll: true });
    this.diagram = new PlanDiagram(extensionUri, { profile: () => void this.profile(), openRaw: () => void this.openRaw() });
    this.disposables.push(
      this.view,
      this.diagram,
      this.view.onDidChangeSelection((event) => {
        const picked = event.selection[0];
        if (picked?.type === "step") this.diagram.select(picked.path);
      }),
      vscode.commands.registerCommand("dbtS2.showPlanDiagram", () => this.showDiagram()),
      vscode.commands.registerCommand(EXPLAIN_COMMAND, (arg?: unknown, line?: unknown, character?: unknown) => this.explainIn(arg, line, character)),
      vscode.commands.registerCommand("dbtS2.profile", () => this.profile()),
      vscode.commands.registerCommand("dbtS2.openRawPlan", () => this.openRaw()),
    );
  }

  private async explainIn(arg: unknown, line: unknown, character: unknown): Promise<void> {
    const uri = typeof arg === "string" && arg !== "" ? vscode.Uri.parse(arg) : arg instanceof vscode.Uri ? arg : vscode.window.activeTextEditor?.document.uri;
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === uri?.toString());
    const route = this.projects.routeFor(document);
    const server = route?.server ?? this.projects.forUri(uri);
    if (!uri || !server) {
      void vscode.window.showInformationMessage("dbt S2 explains a model or a scratch SQL statement: open one first.");
      return;
    }
    const active = route?.scratch ? vscode.window.activeTextEditor?.selection.active : undefined;
    const at = typeof line === "number" ? { line, character: typeof character === "number" ? character : 0 } : active && { line: active.line, character: active.character };
    this.asked = { server, uri, line: at?.line, character: at?.character };
    await this.ask(EXPLAIN_QUERY, this.asked);
  }

  /** Asks first, always, with the plan's estimate; explains when nothing was explained yet. */
  private async profile(): Promise<void> {
    if (!this.asked) await this.explainIn(undefined, undefined, undefined);
    const asked = this.asked;
    const prompt = this.result?.profilePrompt;
    const explained = this.result?.statementToken;
    if (!asked || !prompt || !explained) return;
    const [message, ...detail] = prompt.split("\n\n");
    const button = "Run and profile";
    const answer = await vscode.window.showWarningMessage(message, { modal: true, detail: detail.join("\n\n") }, button);
    if (answer === button) await this.ask(PROFILE_QUERY, asked, explained);
  }

  /** A profile carries the token of the explain whose question was asked. */
  private async ask(method: string, asked: Asked, explained?: string): Promise<void> {
    const { server, uri, line, character } = asked;
    if (server.status?.connection.phase !== "live") return this.show({ type: "message", text: NOT_LIVE, icon: "plug" });
    this.running?.cancel();
    const cancel = new vscode.CancellationTokenSource();
    this.running = cancel;
    const settings = vscode.workspace.getConfiguration("dbtS2", server.folder.uri);
    const document = vscode.workspace.textDocuments.find((doc) => doc.uri.toString() === uri.toString());
    const params: PlanParams = {
      textDocument: { uri: uri.toString() },
      scope: { kind: "model" },
      timeoutSeconds: Math.min(600, Math.max(1, Math.round(settings.get<number>("live.timeoutSeconds") ?? 60))),
      unsaved: document?.isDirty ?? false,
    };
    if (line !== undefined) params.line = line;
    if (character !== undefined) params.character = character;
    if (explained !== undefined) params.explained = explained;
    const fallbackTarget = settings.get<string>("live.fallbackTarget")?.trim();
    if (fallbackTarget) params.fallbackTarget = fallbackTarget;
    await vscode.commands.executeCommand("dbtS2.queryPlan.focus");
    this.show({ type: "message", text: method === PROFILE_QUERY ? PLAN_TEXT.profiling : PLAN_TEXT.explaining, icon: "loading~spin" });
    try {
      const result = await server.request<PlanResult>(method, params, cancel.token);
      if (this.running !== cancel) return;
      this.result = result;
      this.message = undefined;
      this.view.message = result.header;
      this.changed.fire(undefined);
      if (result.outcome === "plan") this.diagram.show(result);
      else this.diagram.follow(viewOf(result));
    } catch (error) {
      if (this.running === cancel) this.show({ type: "message", text: errorText(error), icon: "error" });
    } finally {
      if (this.running === cancel) this.running = undefined;
      cancel.dispose();
    }
  }

  private show(message: Node): void {
    this.message = message;
    this.result = undefined;
    this.view.message = undefined;
    this.changed.fire(undefined);
    if (message.type === "message") this.diagram.follow({ kind: "message", text: message.text, working: message.icon.startsWith("loading") });
  }

  private showDiagram(): void {
    if (this.result?.outcome === "plan") this.diagram.show(this.result);
    else this.diagram.reveal();
  }

  private async openRaw(): Promise<void> {
    const raw = this.result?.raw;
    if (!raw) {
      void vscode.window.showInformationMessage("Explain a model first: there is no plan to open.");
      return;
    }
    let pretty = raw;
    try {
      pretty = JSON.stringify(JSON.parse(raw), null, 2);
    } catch {
      // The engine's text as it came.
    }
    const document = await vscode.workspace.openTextDocument({ language: "json", content: pretty });
    await vscode.window.showTextDocument(document, { preview: true });
  }

  getChildren(node?: Node): Node[] {
    if (node) return node.type === "step" ? node.step.children.map((step, index) => ({ type: "step", step, path: [...node.path, index] })) : [];
    if (this.message) return [this.message];
    const result = this.result;
    if (!result) return [];
    if (result.outcome !== "plan") {
      const text = result.problem?.message ?? result.header;
      return [{ type: "message", text, tooltip: result.problem?.command ?? undefined, icon: "warning" }];
    }
    const findings = gatherFindings(result.steps).length;
    const steps: Node[] = result.steps.map((step, index) => ({ type: "step", step, path: [index] }));
    return findings === 0 ? steps : [{ type: "message", text: describeMoves(findings), icon: "warning" }, ...steps];
  }

  getTreeItem(node: Node): vscode.TreeItem {
    if (node.type === "message") {
      const item = new vscode.TreeItem(node.text, vscode.TreeItemCollapsibleState.None);
      item.iconPath = new vscode.ThemeIcon(node.icon);
      item.tooltip = node.tooltip ?? node.text;
      return item;
    }
    const { step } = node;
    const collapsed = step.children.length === 0 ? vscode.TreeItemCollapsibleState.None : vscode.TreeItemCollapsibleState.Expanded;
    const item = new vscode.TreeItem(stepLabel(step), collapsed);
    item.description = stepDescription(step);
    item.tooltip = step.finding ?? stepLabel(step);
    if (step.flag) item.iconPath = new vscode.ThemeIcon("warning", new vscode.ThemeColor("list.warningForeground"));
    else if (step.location) item.iconPath = new vscode.ThemeIcon("database");
    if (step.location) {
      const uri = vscode.Uri.parse(step.location.uri);
      const { start, end } = step.location.range;
      const selection = new vscode.Range(start.line, start.character, end.line, end.character);
      item.command = { title: "Open", command: "vscode.open", arguments: [uri, { selection }] };
    }
    return item;
  }

  dispose(): void {
    this.running?.cancel();
    for (const d of this.disposables) d.dispose();
    this.changed.dispose();
  }
}
