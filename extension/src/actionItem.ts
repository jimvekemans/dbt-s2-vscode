// The tree item of a row of the Actions tree: the tree draws the rows of its groups with it, and a branch draws its command rows.

import * as vscode from "vscode";
import type { ActionRow } from "./actionsText";

/** `uri` goes to the command of a row that acts on a file. */
export function rowItem(row: ActionRow, uri: vscode.Uri | undefined, state: vscode.TreeItemCollapsibleState): vscode.TreeItem {
  const item = new vscode.TreeItem(row.label, state);
  item.id = row.id;
  item.description = row.description || undefined;
  item.tooltip = row.tooltip;
  item.iconPath = new vscode.ThemeIcon(row.icon, row.muted ? new vscode.ThemeColor("descriptionForeground") : undefined);
  if (row.command) item.command = { command: row.command, title: row.label, arguments: row.withFile && uri ? [uri] : undefined };
  item.accessibilityInformation = { label: [row.label, row.description].filter(Boolean).join(", ") };
  return item;
}
