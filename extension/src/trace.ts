// Column Trace: where the column under the cursor comes from, and what it feeds.

import * as vscode from "vscode";
import { columnAtCursor, type CursorColumn } from "./cursor";
import type { ColumnRef } from "./generated/ColumnRef";
import { TRACE_LEVEL } from "./generated/methods";
import type { TraceDirection } from "./generated/TraceDirection";
import type { TraceItem } from "./generated/TraceItem";
import type { TraceLevel } from "./generated/TraceLevel";
import type { TraceLevelParams } from "./generated/TraceLevelParams";
import type { ProjectServer, Projects } from "./projects";
import { isRowUse, labelWords } from "./words";

type Node =
  | { type: "group"; direction: TraceDirection; columns: ColumnRef[] }
  | { type: "item"; direction: TraceDirection; item: TraceItem }
  | { type: "message"; text: string; tooltip?: string; icon: string; color?: string };

const name = (column: ColumnRef) => `${column.display}.${column.column}`;

export class ColumnTrace implements vscode.TreeDataProvider<Node>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly view: vscode.TreeView<Node>;
  private current: CursorColumn | undefined;
  private readonly disposables: vscode.Disposable[] = [];
  private timer: NodeJS.Timeout | undefined;
  private sequence = 0;
  private stale = false;

  constructor(private readonly projects: Projects) {
    this.view = vscode.window.createTreeView("dbtS2.columnTrace", { treeDataProvider: this, showCollapseAll: true });
    this.disposables.push(
      this.view,
      vscode.window.onDidChangeTextEditorSelection((event) => {
        if (this.view.visible && event.textEditor === vscode.window.activeTextEditor) this.schedule();
      }),
      this.view.onDidChangeVisibility((event) => event.visible && this.schedule()),
      projects.onDidChange((server) => {
        if (server && server === this.current?.server && server.status?.phase === "ready" && this.stale) this.refresh();
      }),
      vscode.commands.registerCommand("dbtS2.traceColumn", () => this.traceCursor()),
    );
  }

  private schedule(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.follow(false), 250);
  }

  private async traceCursor(): Promise<void> {
    await vscode.commands.executeCommand("dbtS2.columnTrace.focus");
    await this.follow(true);
  }

  /** Follows the cursor; keeps the last trace when the cursor leaves a column, unless asked explicitly. */
  private async follow(explicit: boolean): Promise<void> {
    const seq = ++this.sequence;
    let found: CursorColumn | undefined;
    try {
      found = await columnAtCursor(this.projects, vscode.window.activeTextEditor);
    } catch {
      found = undefined;
    }
    if (seq !== this.sequence) return;
    if (!found) {
      if (explicit) this.view.message = "Put the cursor on a column name in a model, then run Trace Column again.";
      return;
    }
    const same =
      this.current &&
      this.current.at.name === found.at.name &&
      this.current.at.columns.map(name).join() === found.at.columns.map(name).join();
    if (same && !explicit) return;
    this.current = found;
    this.view.message = undefined;
    this.stale = found.at.stale;
    const columns = found.at.columns;
    this.view.description = found.at.kind === "step" ? `${found.at.name}, inside this model` : name(columns[0]);
    this.changed.fire(undefined);
  }

  private refresh(): void {
    this.stale = false;
    if (this.current) this.current = { ...this.current, at: { ...this.current.at, stale: false } };
    this.changed.fire(undefined);
  }

  getChildren(node?: Node): vscode.ProviderResult<Node[]> {
    if (!node) {
      if (!this.current) return [];
      const { at } = this.current;
      const groups: Node[] = [{ type: "group", direction: "upstream", columns: at.columns }];
      if (at.kind !== "step") groups.push({ type: "group", direction: "downstream", columns: at.columns });
      if (at.stale)
        groups.unshift({
          type: "message",
          text: "Older than your last save",
          tooltip: "This refreshes after the project is read again.",
          icon: "history",
        });
      return groups;
    }
    if (node.type === "group") {
      if (node.direction === "upstream" && node.columns.length > 1) {
        // A step inside the model: list the model columns it is built from.
        return node.columns.map((column) => ({
          type: "item",
          direction: "upstream",
          item: { column, node: column.node, display: column.display, label: "", note: null, location: null, expandable: true },
        }));
      }
      return this.level(node.columns[0], node.direction);
    }
    if (node.type === "item" && node.item.column) return this.level(node.item.column, node.direction);
    return [];
  }

  private async level(column: ColumnRef, direction: TraceDirection): Promise<Node[]> {
    const server: ProjectServer | undefined = this.current?.server;
    if (!server) return [];
    let level: TraceLevel;
    try {
      level = await server.request<TraceLevel>(TRACE_LEVEL, { column, direction } satisfies TraceLevelParams);
    } catch (error) {
      return [{ type: "message", text: (error as Error).message, icon: "error", color: "problemsErrorIcon.foreground" }];
    }
    const nodes: Node[] = level.items.map((item) => ({ type: "item", direction, item }));
    if (level.gap) {
      nodes.push({ type: "message", text: `Not traced: ${level.gap}`, tooltip: level.gap, icon: "warning", color: "problemsWarningIcon.foreground" });
    } else if (nodes.length === 0) {
      nodes.push({
        type: "message",
        text: direction === "upstream" ? "Nothing further upstream" : "Not used by any other model",
        icon: "circle-slash",
      });
    }
    return nodes;
  }

  getTreeItem(node: Node): vscode.TreeItem {
    if (node.type === "message") {
      const item = new vscode.TreeItem(node.text, vscode.TreeItemCollapsibleState.None);
      item.iconPath = new vscode.ThemeIcon(node.icon, node.color ? new vscode.ThemeColor(node.color) : undefined);
      item.tooltip = node.tooltip;
      return item;
    }
    if (node.type === "group") {
      const upstream = node.direction === "upstream";
      const item = new vscode.TreeItem(upstream ? "Comes from" : "Feeds into", vscode.TreeItemCollapsibleState.Expanded);
      item.iconPath = new vscode.ThemeIcon(upstream ? "arrow-left" : "arrow-right");
      item.contextValue = "group";
      return item;
    }
    const t = node.item;
    const label = t.column ? `${t.column.display}.${t.column.column}` : t.display;
    const item = new vscode.TreeItem(
      label,
      t.expandable && t.column ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.None,
    );
    const words = t.label ? labelWords(t.label) : "";
    item.description = t.note ? `${words}${words ? " · " : ""}${t.note}` : words;
    const rowUse = !t.column || isRowUse(t.label);
    item.iconPath = t.note
      ? new vscode.ThemeIcon("warning", new vscode.ThemeColor("problemsWarningIcon.foreground"))
      : new vscode.ThemeIcon(rowUse ? "filter" : "symbol-field");
    const tooltip = new vscode.MarkdownString();
    tooltip.appendMarkdown(`**${label}**`);
    if (words) tooltip.appendMarkdown(` · ${words}`);
    if (!t.column) tooltip.appendMarkdown(`\n\n${t.display} uses this column to choose or combine its rows (${words || "filter or join"}).`);
    if (t.note) tooltip.appendMarkdown(`\n\n$(warning) ${t.note}`);
    tooltip.supportThemeIcons = true;
    item.tooltip = tooltip;
    if (t.location) {
      item.command = {
        command: "vscode.open",
        title: "Open",
        arguments: [
          vscode.Uri.parse(t.location.uri),
          {
            selection: new vscode.Range(
              t.location.range.start.line,
              t.location.range.start.character,
              t.location.range.end.line,
              t.location.range.end.character,
            ),
            preview: true,
          } satisfies vscode.TextDocumentShowOptions,
        ],
      };
    }
    item.accessibilityInformation = { label: `${label}${words ? `, ${words}` : ""}${t.note ? `, ${t.note}` : ""}` };
    return item;
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
    this.changed.dispose();
  }
}
