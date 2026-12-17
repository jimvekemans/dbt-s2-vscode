// Column trace: where the column under the cursor comes from, and what it feeds, drawn under the Trace Column row of the
// Actions tree. It follows the cursor while that row is open and the view is on screen.

import * as vscode from "vscode";
import type { Branch, BranchHost, Presence } from "./branch";
import { TRACE_ROW } from "./actionsText";
import { columnAtCursor, type CursorColumn } from "./cursor";
import type { ColumnRef } from "./generated/ColumnRef";
import { TRACE_LEVEL } from "./generated/methods";
import type { TraceLevel } from "./generated/TraceLevel";
import type { TraceLevelParams } from "./generated/TraceLevelParams";
import type { ProjectServer, Projects } from "./projects";
import {
  askFor,
  columnNodes,
  failedNode,
  itemLook,
  levelNodes,
  noteNode,
  rootNodes,
  sameTrace,
  traceDescription,
  TRACE_NO_COLUMN,
  welcomeNode,
  type TraceNode,
  type Tone,
} from "./traceText";

/** `cursor`: the cursor moved; `asked`: the user ran Trace Column, so what is under the cursor is shown even when it says nothing. */
type Mode = "cursor" | "asked";

const TONE_COLOR: Record<Tone, string | undefined> = {
  plain: undefined,
  muted: "descriptionForeground",
  warning: "problemsWarningIcon.foreground",
  error: "problemsErrorIcon.foreground",
};

export class ColumnTrace implements Branch<TraceNode>, vscode.Disposable {
  readonly rowId = TRACE_ROW;
  private readonly changed = new vscode.EventEmitter<void>();
  readonly onDidChange = this.changed.event;
  private host: BranchHost | undefined;
  private current: CursorColumn | undefined;
  /** A sentence in place of a trace: why there is none. */
  private note: string | undefined;
  private readonly disposables: vscode.Disposable[] = [];
  private timer: NodeJS.Timeout | undefined;
  private sequence = 0;
  /** Counts the traces: the ids of one trace are not those of the next, so a new trace opens as a new one. */
  private serial = 0;
  private stale = false;
  private showingNoLineage = false;
  /** The levels of the trace on screen, by the id of the row they open from: a redraw asks the server nothing. */
  private readonly levels = new Map<string, Promise<TraceNode[]>>();

  constructor(private readonly projects: Projects) {
    this.disposables.push(
      this.changed,
      vscode.window.onDidChangeTextEditorSelection((event) => {
        if (this.following() && event.textEditor === vscode.window.activeTextEditor) this.schedule();
      }),
      projects.onDidChange((server) => {
        if (server?.status?.phase !== "ready") return;
        if (server === this.current?.server && this.stale) this.refresh();
        if (this.showingNoLineage && this.following()) this.schedule();
      }),
      vscode.commands.registerCommand("dbtS2.traceColumn", () => this.traceCursor()),
    );
  }

  attach(host: BranchHost): void {
    this.host = host;
  }

  presenceChanged(presence: Presence): void {
    if (presence === "shown") this.schedule();
  }

  private following(): boolean {
    return this.host?.presence() === "shown";
  }

  description(): string | undefined {
    if (this.current) return traceDescription(this.current.at);
    return this.note === undefined ? undefined : "";
  }

  private schedule(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.follow("cursor"), 250);
  }

  /** The command: traces the cursor's column, then opens the row so that the answer is in sight. */
  private async traceCursor(): Promise<void> {
    await this.follow("asked");
    await this.host?.open();
  }

  /** Follows the cursor; keeps the last trace when the cursor leaves a column, unless asked explicitly. */
  private async follow(mode: Mode): Promise<void> {
    const seq = ++this.sequence;
    const lookup = await columnAtCursor(this.projects, vscode.window.activeTextEditor);
    if (seq !== this.sequence) return;
    if (lookup?.noLineage) {
      // The sentence alone: another file's trace below it would read as this file's.
      this.hold(undefined, lookup.noLineage.message);
      this.showingNoLineage = true;
      return;
    }
    if (lookup?.at) {
      this.showingNoLineage = false;
      this.traceFound({ server: lookup.server, at: lookup.at }, mode);
      return;
    }
    if (mode === "asked") this.hold(undefined, TRACE_NO_COLUMN);
    else if (this.showingNoLineage) this.hold(undefined, undefined);
    this.showingNoLineage = false;
  }

  private traceFound(found: CursorColumn, mode: Mode): void {
    if (this.current && sameTrace(this.current.at, found.at) && mode === "cursor") return;
    this.hold(found, undefined);
  }

  /** Traces a column named elsewhere, such as a Results column header. */
  async showColumn(server: ProjectServer, column: ColumnRef): Promise<void> {
    this.sequence++;
    this.showingNoLineage = false;
    this.hold({ server, at: { name: column.column, kind: "output", columns: [column], stale: false } }, undefined);
    await this.host?.open();
  }

  /** What is held now: a trace, a sentence in its place, or nothing. The rows are drawn again. */
  private hold(trace: CursorColumn | undefined, note: string | undefined): void {
    if (!trace && !this.current && this.note === note) return;
    // The same column again keeps its ids, so what the user opened stays open; the levels are asked for again all the same.
    const again = trace && this.current && sameTrace(this.current.at, trace.at);
    if (!again) this.serial++;
    this.current = trace;
    this.note = trace ? undefined : note;
    this.stale = trace?.at.stale ?? false;
    this.levels.clear();
    this.changed.fire();
  }

  private refresh(): void {
    this.stale = false;
    if (this.current) this.current = { ...this.current, at: { ...this.current.at, stale: false } };
    this.levels.clear();
    this.changed.fire();
  }

  private base(): string {
    return `${TRACE_ROW}#${this.serial}`;
  }

  children(node?: TraceNode): TraceNode[] | Promise<TraceNode[]> {
    if (!node) return this.rootChildren();
    const known = this.levels.get(node.id);
    return known ?? this.ask(node);
  }

  private rootChildren(): TraceNode[] {
    if (this.current) return rootNodes(this.base(), this.current.at);
    return [this.note === undefined ? welcomeNode(this.base()) : noteNode(this.base(), this.note)];
  }

  /** Asks for the level once; a failure is shown in its place and not kept, so that the next time asks again. */
  private ask(node: TraceNode): Promise<TraceNode[]> {
    const asked: Promise<TraceNode[]> = this.fetch(node).catch((error: unknown) => {
      if (this.levels.get(node.id) === asked) this.levels.delete(node.id);
      return [failedNode(node, error instanceof Error ? error.message : String(error))];
    });
    this.levels.set(node.id, asked);
    return asked;
  }

  private async fetch(node: TraceNode): Promise<TraceNode[]> {
    const wanted = askFor(node);
    if (!wanted) return [];
    if (wanted.kind === "columns") return columnNodes(node, wanted.columns);
    const server = this.current?.server;
    if (!server) return [];
    const level = await server.request<TraceLevel>(TRACE_LEVEL, { column: wanted.column, direction: wanted.direction } satisfies TraceLevelParams);
    return levelNodes(node, wanted.direction, level);
  }

  parent(node: TraceNode): TraceNode | undefined {
    return node.parent;
  }

  treeItem(node: TraceNode): vscode.TreeItem {
    switch (node.kind) {
      case "message":
        return messageItem(node);
      case "group":
        return groupItem(node);
      case "item":
        return traceItem(node);
    }
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
  }
}

function messageItem(node: Extract<TraceNode, { kind: "message" }>): vscode.TreeItem {
  const item = new vscode.TreeItem(node.text, vscode.TreeItemCollapsibleState.None);
  item.id = node.id;
  const color = TONE_COLOR[node.tone];
  item.iconPath = new vscode.ThemeIcon(node.icon, color ? new vscode.ThemeColor(color) : undefined);
  item.tooltip = node.tooltip;
  return item;
}

function groupItem(node: Extract<TraceNode, { kind: "group" }>): vscode.TreeItem {
  const upstream = node.direction === "upstream";
  const item = new vscode.TreeItem(upstream ? "Comes from" : "Feeds into", vscode.TreeItemCollapsibleState.Expanded);
  item.id = node.id;
  item.iconPath = new vscode.ThemeIcon(upstream ? "arrow-left" : "arrow-right");
  return item;
}

function traceItem(node: Extract<TraceNode, { kind: "item" }>): vscode.TreeItem {
  const look = itemLook(node.item);
  const item = new vscode.TreeItem(look.label, look.opens ? vscode.TreeItemCollapsibleState.Collapsed : vscode.TreeItemCollapsibleState.None);
  item.id = node.id;
  item.description = look.description;
  item.iconPath = new vscode.ThemeIcon(look.icon, look.warns ? new vscode.ThemeColor("problemsWarningIcon.foreground") : undefined);
  item.tooltip = new vscode.MarkdownString(look.tooltip, true);
  const { location } = node.item;
  if (location) {
    const { start, end } = location.range;
    const selection = new vscode.Range(start.line, start.character, end.line, end.character);
    item.command = { command: "vscode.open", title: "Open", arguments: [vscode.Uri.parse(location.uri), { selection, preview: true } satisfies vscode.TextDocumentShowOptions] };
  }
  item.accessibilityInformation = { label: look.speech };
  return item;
}
