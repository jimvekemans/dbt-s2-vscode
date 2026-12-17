// Query plan: SingleStore's plan of a model, CTE or scratch statement, drawn as an outline under the Explain row of the Actions
// tree, flagged steps first in sight; Profile asks first, then shows what each step did.

import * as vscode from "vscode";
import { rowItem } from "./actionItem";
import { EXPLAIN_ROW } from "./actionsText";
import type { Branch, BranchHost } from "./branch";
import { EXPLAIN_COMMAND, EXPLAIN_QUERY, PROFILE_QUERY } from "./generated/methods";
import type { PlanParams } from "./generated/PlanParams";
import type { PlanResult } from "./generated/PlanResult";
import { viewOf } from "./planBridge";
import { NOT_LIVE } from "./liveText";
import { PLAN_TEXT } from "./planCards";
import { PlanDiagram } from "./planPanel";
import { childSteps, explainedWhat, messageNode, outline, outlineBase, welcomeNode, type PlanNode } from "./planOutline";
import { stepDescription, stepLabel } from "./planText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

interface Asked {
  server: ProjectServer;
  uri: vscode.Uri;
  line: number | undefined;
  character: number | undefined;
}

export class QueryPlan implements Branch<PlanNode>, vscode.Disposable {
  readonly rowId = EXPLAIN_ROW;
  private readonly changed = new vscode.EventEmitter<void>();
  readonly onDidChange = this.changed.event;
  private host: BranchHost | undefined;
  private result: PlanResult | undefined;
  private message: PlanNode | undefined;
  /** Counts what the outline showed: the rows of one result are not those of the next, so each starts as new. */
  private serial = 0;
  private asked: Asked | undefined;
  private running: vscode.CancellationTokenSource | undefined;
  private readonly diagram: PlanDiagram;
  private readonly disposables: vscode.Disposable[] = [];

  constructor(
    extensionUri: vscode.Uri,
    private readonly projects: Projects,
  ) {
    this.diagram = new PlanDiagram(extensionUri, { profile: () => void this.profile(), openRaw: () => void this.openRaw() });
    this.disposables.push(
      this.changed,
      this.diagram,
      vscode.commands.registerCommand("dbtS2.showPlanDiagram", () => this.showDiagram()),
      vscode.commands.registerCommand(EXPLAIN_COMMAND, (arg?: unknown, line?: unknown, character?: unknown) => this.explainIn(arg, line, character)),
      vscode.commands.registerCommand("dbtS2.profile", () => this.profile()),
      vscode.commands.registerCommand("dbtS2.openRawPlan", () => this.openRaw()),
    );
  }

  attach(host: BranchHost): void {
    this.host = host;
  }

  /** What was explained, when the result says so; empty while only a sentence is held. */
  description(): string | undefined {
    if (this.result) return explainedWhat(this.result);
    return this.message ? "" : undefined;
  }

  selected(node: PlanNode): void {
    if (node.kind === "step") this.diagram.select(node.path);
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

  private params(asked: Asked, explained: string | undefined): PlanParams {
    const { server, uri, line, character } = asked;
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
    return params;
  }

  /** A profile carries the token of the explain whose question was asked. */
  private async ask(method: string, asked: Asked, explained?: string): Promise<void> {
    const { server } = asked;
    if (server.status?.connection.phase !== "live") return this.say(NOT_LIVE, "plug");
    this.running?.cancel();
    const cancel = new vscode.CancellationTokenSource();
    this.running = cancel;
    this.say(method === PROFILE_QUERY ? PLAN_TEXT.profiling : PLAN_TEXT.explaining, "loading~spin");
    try {
      const result = await server.request<PlanResult>(method, this.params(asked, explained), cancel.token);
      if (this.running !== cancel) return;
      this.holdResult(result);
      if (result.outcome === "plan") this.diagram.show(result);
      else this.diagram.follow(viewOf(result));
    } catch (error) {
      if (this.running === cancel) this.say(errorText(error), "error", "quiet");
    } finally {
      if (this.running === cancel) this.running = undefined;
      cancel.dispose();
    }
  }

  /**
   * A sentence in place of the plan. Unless `quiet`, the row is opened too: the user asked, and the sentence is the answer.
   * An answer that comes later, such as an error, does not take the view's focus back from what the user is doing.
   */
  private say(text: string, icon: string, how: "open" | "quiet" = "open"): void {
    this.serial++;
    this.result = undefined;
    this.message = messageNode(`${outlineBase(this.serial)}/message`, text, { icon });
    this.changed.fire();
    this.diagram.follow({ kind: "message", text, working: icon.startsWith("loading") });
    if (how === "open") void this.host?.open();
  }

  private holdResult(result: PlanResult): void {
    this.serial++;
    this.result = result;
    this.message = undefined;
    this.changed.fire();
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

  children(node?: PlanNode): PlanNode[] {
    if (node) return node.kind === "step" ? childSteps(node) : [];
    if (this.message) return [this.message];
    if (this.result) return outline(outlineBase(this.serial), this.result);
    return [welcomeNode(outlineBase(this.serial))];
  }

  parent(node: PlanNode): PlanNode | undefined {
    return node.parent;
  }

  treeItem(node: PlanNode): vscode.TreeItem {
    switch (node.kind) {
      case "message":
        return messageItem(node);
      case "command":
        return rowItem(node.row, undefined, vscode.TreeItemCollapsibleState.None);
      case "step":
        return stepItem(node);
    }
  }

  dispose(): void {
    this.running?.cancel();
    for (const d of this.disposables) d.dispose();
  }
}

function messageItem(node: Extract<PlanNode, { kind: "message" }>): vscode.TreeItem {
  const item = new vscode.TreeItem(node.text, vscode.TreeItemCollapsibleState.None);
  item.id = node.id;
  item.iconPath = new vscode.ThemeIcon(node.icon, node.muted ? new vscode.ThemeColor("descriptionForeground") : undefined);
  item.tooltip = node.tooltip;
  return item;
}

function stepItem(node: Extract<PlanNode, { kind: "step" }>): vscode.TreeItem {
  const { step } = node;
  const collapsed = step.children.length === 0 ? vscode.TreeItemCollapsibleState.None : vscode.TreeItemCollapsibleState.Expanded;
  const item = new vscode.TreeItem(stepLabel(step), collapsed);
  item.id = node.id;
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
