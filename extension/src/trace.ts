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

/** The column an item stands for, to trace one level further. */
function columnOf(item: TraceItem): ColumnRef | undefined {
  return item.column === null ? undefined : { node: item.node, display: item.model, column: item.column };
}

export class ColumnTrace implements vscode.TreeDataProvider<Node>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly view: vscode.TreeView<Node>;
  private current: CursorColumn | undefined;
  private readonly disposables: vscode.Disposable[] = [];
  private timer: NodeJS.Timeout | undefined;
  private sequence = 0;
  private stale = false;
  private showingNoLineage = false;

  constructor(private readonly projects: Projects) {
    this.view = vscode.window.createTreeView("dbtS2.columnTrace", { treeDataProvider: this, showCollapseAll: true });
    this.disposables.push(
      this.view,
      vscode.window.onDidChangeTextEditorSelection((event) => {
        if (this.view.visible && event.textEditor === vscode.window.activeTextEditor) this.schedule();
      }),
      this.view.onDidChangeVisibility((event) => event.visible && this.schedule()),
      projects.onDidChange((server) => {
        if (server?.status?.phase !== "ready") return;
        if (server === this.current?.server && this.stale) this.refresh();
        if (this.showingNoLineage && this.view.visible) this.schedule();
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
    const lookup = await columnAtCursor(this.projects, vscode.window.activeTextEditor);
    if (seq !== this.sequence) return;
    if (lookup?.noLineage) {
      // The message alone: another file's trace below it would read as this file's.
      this.clear();
      this.view.message = lookup.noLineage.message;
      this.showingNoLineage = true;
      return;
    }
    if (!lookup?.at) {
      if (explicit) {
        this.clear();
        this.view.message = "Put the cursor on a column name in a model, then run Trace Column again.";
      }
      else if (this.showingNoLineage) this.view.message = undefined;
      this.showingNoLineage = false;
      return;
    }
    const found: CursorColumn = { server: lookup.server, at: lookup.at };
    this.showingNoLineage = false;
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

  /** Traces a column named elsewhere, such as a Results column header. */
  async showColumn(server: ProjectServer, column: ColumnRef): Promise<void> {
    await vscode.commands.executeCommand("dbtS2.columnTrace.focus");
    this.sequence++;
    this.current = { server, at: { name: column.column, kind: "output", columns: [column], stale: false } };
    this.showingNoLineage = false;
    this.stale = false;
    this.view.message = undefined;
    this.view.description = name(column);
    this.changed.fire(undefined);
  }

  private clear(): void {
    this.current = undefined;
    this.view.description = undefined;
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
          item: {
            node: column.node,
            model: column.display,
            column: column.column,
            layer: null,
            how: "",
            note: null,
            location: null,
            expandable: true,
          },
        }));
      }
      return this.level(node.columns[0], node.direction);
    }
    if (node.type !== "item") return [];
    const column = columnOf(node.item);
    if (column) return this.level(column, node.direction);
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
      nodes.push({ type: "message", text: level.gap, tooltip: level.gap, icon: "warning", color: "problemsWarningIcon.foreground" });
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
    const rowUse = t.column === null || isRowUse(t.how);
    const words = t.how ? labelWords(t.how) : "";
    const label = t.column ?? t.model;
    const item = new vscode.TreeItem(
      label,
      t.expandable && t.column !== null ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.None,
    );
    const details = [t.column === null ? undefined : t.model, words || undefined, t.note ?? undefined].filter(Boolean);
    item.description = details.join(" · ");
    item.iconPath = t.note
      ? new vscode.ThemeIcon("warning", new vscode.ThemeColor("problemsWarningIcon.foreground"))
      : new vscode.ThemeIcon(rowUse ? "filter" : "symbol-field");
    const tooltip = new vscode.MarkdownString();
    tooltip.appendMarkdown(t.column === null ? `**${t.model}**` : `**${t.model}.${t.column}**`);
    if (words) tooltip.appendMarkdown(` · ${words}`);
    if (t.layer) tooltip.appendMarkdown(`\n\nIn ${t.layer}`);
    if (t.column === null) tooltip.appendMarkdown(`\n\n${t.model} uses this column to choose or combine its rows (${words || "filter or join"}).`);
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
    item.accessibilityInformation = { label: [label, ...details].join(", ") };
    return item;
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
    this.changed.dispose();
  }
}
