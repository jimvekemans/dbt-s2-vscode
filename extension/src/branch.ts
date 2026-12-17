// A branch of the Actions tree: a tree of its own that hangs under one row. The tree asks it for the rows below that row
// and never learns what they are; the branch asks the tree to open its row and learns when the row is on screen.

import type * as vscode from "vscode";

/** `shown` while the branch's row is open and the Actions view is on screen. */
export type Presence = "shown" | "hidden";

/** What the tree gives a branch when it takes the branch in. */
export interface BranchHost {
  /** Focuses the Actions view, lists the branch's row if the editor did not, opens it and scrolls it into sight. Never rejects. */
  open(): Promise<void>;
  /** Whether the branch is on screen now. */
  presence(): Presence;
}

/**
 * The rows below one row of the Actions tree. A node is any object the branch makes; the tree hands a node back only to
 * the branch that made it, and reads nothing from it.
 */
export interface Branch<N extends object> {
  /** The id of the row it hangs under. The row is the tree's, the rows below it are the branch's. */
  readonly rowId: string;
  /** What the row says, or the rows below it, changed. */
  readonly onDidChange: vscode.Event<void>;
  /** What the row says beside its label: empty when it says nothing, undefined when the branch holds nothing, so that its row need not be listed. */
  description(): string | undefined;
  /** The rows below the row, or below `node`. Ids must be unique in the whole tree and stable while the rows stay. */
  children(node?: N): N[] | Promise<N[]>;
  treeItem(node: N): vscode.TreeItem;
  /** Undefined for a row right below the tree's row. */
  parent(node: N): N | undefined;
  /** Called once, when the tree takes the branch in. */
  attach(host: BranchHost): void;
  /** The user picked a node. */
  selected?(node: N): void;
  /** The row was opened or closed, or the view came on screen or went off. */
  presenceChanged?(presence: Presence): void;
}
