// Actions: what dbt S2 can do now, as a tree in the side bar. A click runs a command; the rows follow the active editor and the connection.
// Two rows, Trace Column and Explain, open to a branch (a tree of its own) that draws what the command found.

import * as path from "node:path";
import * as vscode from "vscode";
import { rowItem } from "./actionItem";
import { actionGroups, locate, type ActionGroup, type ActionsSnapshot } from "./actionsText";
import type { Branch, BranchHost, Presence } from "./branch";
import type { Projects } from "./projects";

/**
 * A node holds the id of a group or a row, and finds the rest in what the tree shows now: a refresh of one row draws it
 * from the latest rows, not from the object VS Code holds. A hosted node is the branch's own, handed back to it.
 */
type Node = { type: "group"; id: string } | { type: "row"; id: string } | { type: "hosted"; branch: Branch<object>; node: object };

/** What the tree shows: its groups, the document its rows act on, and a key that changes when the list of rows does. */
interface Shown {
  groups: ActionGroup[];
  uri: vscode.Uri | undefined;
  /** The project's name when the window holds several, for the view's header. */
  project: string | undefined;
  /** What each branch holds says nothing here: the row of a branch is redrawn alone when only that changes. */
  key: string;
}

interface Hosted {
  branch: Branch<object>;
  presence: Presence;
}

/** How long a burst of changes is waited out before the tree is read again. */
const DEBOUNCE_MS = 150;

export class ActionsTree implements vscode.TreeDataProvider<Node>, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;
  private readonly view: vscode.TreeView<Node>;
  private readonly disposables: vscode.Disposable[] = [];
  private readonly hosted = new Map<string, Hosted>();
  /** The group and row nodes VS Code was last given, by id: a refresh of one row must name the object VS Code holds. */
  private readonly given = new Map<string, Node>();
  /** The rows of branches the user has open, kept even while the editor lists no such row, so that it comes back open. */
  private readonly open = new Set<string>();
  private timer: NodeJS.Timeout | undefined;
  private shown: Shown | undefined;

  /** `queriesRunning`: how many queries run on the warehouse now; call `refresh` when that changes. */
  constructor(
    private readonly projects: Projects,
    private readonly queriesRunning: () => number = () => 0,
  ) {
    this.view = vscode.window.createTreeView("dbtS2.actions", { treeDataProvider: this, showCollapseAll: true });
    const activeUri = () => vscode.window.activeTextEditor?.document.uri.toString();
    this.disposables.push(
      this.view,
      this.changed,
      this.view.onDidExpandElement((event) => this.opened(event.element, "open")),
      this.view.onDidCollapseElement((event) => this.opened(event.element, "closed")),
      this.view.onDidChangeVisibility(() => this.syncPresence()),
      this.view.onDidChangeSelection((event) => this.selected(event.selection[0])),
      projects.onDidChange(() => this.refresh()),
      // A document the server found to be scratch SQL, or no longer.
      projects.onDidChangeLine((uri) => uri === activeUri() && this.refresh()),
      vscode.window.onDidChangeActiveTextEditor(() => this.refresh()),
      // The language of an untitled document changed: it is closed and opened again.
      vscode.workspace.onDidOpenTextDocument((document) => document.uri.toString() === activeUri() && this.refresh()),
      vscode.workspace.onDidChangeConfiguration((event) => event.affectsConfiguration("dbtS2.target") && this.refresh()),
    );
  }

  /** Takes a branch in: it hangs under the row it names, and may ask the tree to open that row. */
  add(branch: Branch<object>): void {
    this.hosted.set(branch.rowId, { branch, presence: "hidden" });
    this.disposables.push(branch.onDidChange(() => this.branchChanged(branch)));
    const host: BranchHost = { open: () => this.openRow(branch.rowId), presence: () => this.presenceOf(branch.rowId) };
    branch.attach(host);
  }

  /** Reads what the rows depend on once the changes that asked for it have passed, and redraws when it differs from what is shown. */
  refresh(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.redrawIfListed(), DEBOUNCE_MS);
  }

  /** Draws the whole tree anew when the rows listed changed; true when it did. */
  private redrawIfListed(): boolean {
    const fresh = this.read();
    const listed = fresh.key !== this.shown?.key;
    this.shown = fresh;
    if (!listed) return false;
    this.changed.fire(undefined);
    // A row that is no longer listed is no longer on screen, and one that is back comes back open.
    this.syncPresence();
    return true;
  }

  /** A branch changed: its row alone is drawn again, unless the change makes the editor list a row it did not. */
  private branchChanged(branch: Branch<object>): void {
    clearTimeout(this.timer);
    if (this.redrawIfListed()) return;
    const row = this.given.get(branch.rowId);
    if (row) this.changed.fire(row);
  }

  private kindOf(document: vscode.TextDocument | undefined): ActionsSnapshot["editor"] {
    if (!document) return "other";
    if (this.projects.routeFor(document)?.scratch) return "scratch";
    return document.uri.scheme === "file" && document.uri.path.endsWith(".sql") && this.projects.forUri(document.uri) ? "model" : "other";
  }

  /** What each branch holds, by the id of its row. */
  private heldBy(): Record<string, string> {
    const held: Record<string, string> = {};
    for (const [id, { branch }] of this.hosted) {
      const description = branch.description();
      if (description !== undefined) held[id] = description;
    }
    return held;
  }

  private read(): Shown {
    const document = vscode.window.activeTextEditor?.document;
    const editor = this.kindOf(document);
    const server = this.projects.active();
    const status = server?.status;
    const setting = server ? vscode.workspace.getConfiguration("dbtS2", server.folder.uri).get<string>("target")?.trim() : undefined;
    const held = this.heldBy();
    const snapshot: ActionsSnapshot = {
      connection: status?.connection.phase ?? "none",
      target: setting || status?.connection.target || undefined,
      editor,
      file: document && editor !== "other" ? path.posix.basename(document.uri.path) : "",
      packagesMissing: status?.phase === "packagesMissing",
      queriesRunning: this.queriesRunning(),
      mac: process.platform === "darwin",
      held,
    };
    const uri = editor === "other" ? undefined : document?.uri;
    const project = this.projects.all().length > 1 ? server?.name : undefined;
    // The same rows with what the branches say left out: a branch that only changes its words does not redraw the tree.
    const blank = Object.fromEntries(Object.keys(held).map((id) => [id, ""]));
    const listing = actionGroups({ ...snapshot, held: blank });
    return { groups: actionGroups(snapshot), uri, project, key: JSON.stringify([listing, uri?.toString(), project]) };
  }

  /** Brings the view forward and opens the row of a branch in sight: the row is listed first, from what the branch holds now. */
  private async openRow(id: string): Promise<void> {
    await vscode.commands.executeCommand("dbtS2.actions.focus");
    clearTimeout(this.timer);
    this.redrawIfListed();
    if (!locate(this.shown?.groups ?? [], id)) return;
    this.open.add(id);
    this.syncPresence();
    try {
      await this.view.reveal({ type: "row", id }, { select: false, focus: false, expand: true });
    } catch {
      // The row went away while it was asked for: nothing is open.
      this.open.delete(id);
      this.syncPresence();
    }
  }

  private opened(node: Node, state: "open" | "closed"): void {
    if (node.type !== "row" || !this.hosted.has(node.id)) return;
    if (state === "open") this.open.add(node.id);
    else this.open.delete(node.id);
    this.syncPresence();
  }

  private presenceOf(id: string): Presence {
    const listed = locate(this.shown?.groups ?? [], id) !== undefined;
    return this.view.visible && listed && this.open.has(id) ? "shown" : "hidden";
  }

  /** Tells each branch whose row opened or closed, or whose view came on screen or went off. */
  private syncPresence(): void {
    for (const [id, hosted] of this.hosted) {
      const now = this.presenceOf(id);
      if (now === hosted.presence) continue;
      hosted.presence = now;
      hosted.branch.presenceChanged?.(now);
    }
  }

  private selected(node: Node | undefined): void {
    if (node?.type === "hosted") node.branch.selected?.(node.node);
  }

  getChildren(node?: Node): Node[] | Promise<Node[]> {
    if (!node) {
      this.shown = this.read();
      this.view.description = this.shown.project;
      return this.remember(this.shown.groups.map((group): Node => ({ type: "group", id: group.id })));
    }
    if (node.type === "hosted") return this.branchChildren(node.branch, node.node);
    const found = locate(this.shown?.groups ?? [], node.id);
    if (!found) return [];
    const row = found.trail.at(-1);
    if (!row) return this.remember(found.group.rows.map((each): Node => ({ type: "row", id: each.id })));
    const hosted = this.hosted.get(row.id);
    if (hosted) return this.branchChildren(hosted.branch, undefined);
    return this.remember((row.children ?? []).map((each): Node => ({ type: "row", id: each.id })));
  }

  private remember(nodes: Node[]): Node[] {
    for (const node of nodes) if (node.type !== "hosted") this.given.set(node.id, node);
    return nodes;
  }

  private async branchChildren(branch: Branch<object>, node: object | undefined): Promise<Node[]> {
    return (await branch.children(node)).map((child): Node => ({ type: "hosted", branch, node: child }));
  }

  getParent(node: Node): Node | undefined {
    if (node.type === "group") return undefined;
    if (node.type === "hosted") {
      const above = node.branch.parent(node.node);
      return above ? { type: "hosted", branch: node.branch, node: above } : { type: "row", id: node.branch.rowId };
    }
    const found = locate(this.shown?.groups ?? [], node.id);
    if (!found) return undefined;
    const upper = found.trail.at(-2);
    return upper ? { type: "row", id: upper.id } : { type: "group", id: found.group.id };
  }

  getTreeItem(node: Node): vscode.TreeItem {
    if (node.type === "hosted") return node.branch.treeItem(node.node);
    const found = locate(this.shown?.groups ?? [], node.id);
    const row = found?.trail.at(-1);
    if (found && !row) return groupItem(found.group);
    if (!found || !row) return new vscode.TreeItem("");
    const opens = Boolean(row.children) || this.hosted.has(row.id);
    const state = !opens
      ? vscode.TreeItemCollapsibleState.None
      : this.open.has(row.id)
        ? vscode.TreeItemCollapsibleState.Expanded
        : vscode.TreeItemCollapsibleState.Collapsed;
    return rowItem(row, this.shown?.uri, state);
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
  }
}

function groupItem(group: ActionGroup): vscode.TreeItem {
  const item = new vscode.TreeItem(group.label, group.expanded ? vscode.TreeItemCollapsibleState.Expanded : vscode.TreeItemCollapsibleState.Collapsed);
  item.id = group.id;
  item.description = group.description || undefined;
  return item;
}
