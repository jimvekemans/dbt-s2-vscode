// The file a command is about: a code lens passes a string, a menu a Uri, the Command Palette nothing.

import * as vscode from "vscode";

export function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}
