// The mark of a statement in its editor: the statement of a run of a file that the Results panel shows.

import * as vscode from "vscode";
import type { TextRange } from "./generated/TextRange";

const toRange = (range: TextRange) => new vscode.Range(range.start.line, range.start.character, range.end.line, range.end.character);

export class StatementMark implements vscode.Disposable {
  private readonly decoration = vscode.window.createTextEditorDecorationType({
    backgroundColor: new vscode.ThemeColor("editor.findMatchHighlightBackground"),
    overviewRulerColor: new vscode.ThemeColor("editorOverviewRuler.findMatchForeground"),
    overviewRulerLane: vscode.OverviewRulerLane.Center,
  });

  /** Marks the statement and scrolls to it without taking the focus. `open`: the file is opened when no editor shows it; a mark that comes back only decorates one that is shown. */
  async show(uri: vscode.Uri, range: TextRange, open: boolean): Promise<void> {
    let editor = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === uri.toString());
    if (!editor && open) {
      const document = await vscode.workspace.openTextDocument(uri);
      editor = await vscode.window.showTextDocument(document, { preserveFocus: true, preview: false });
    }
    if (!editor) return;
    editor.revealRange(toRange(range), vscode.TextEditorRevealType.InCenterIfOutsideViewport);
    editor.setDecorations(this.decoration, [toRange(range)]);
  }

  clear(): void {
    for (const editor of vscode.window.visibleTextEditors) editor.setDecorations(this.decoration, []);
  }

  dispose(): void {
    this.decoration.dispose();
  }
}
