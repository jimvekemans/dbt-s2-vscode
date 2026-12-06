// After a rename: once the editor made the change, one message says what is left to the
// user, and its Show lists those places and goes to each.

import * as vscode from "vscode";
import { isPlannedEdit, isPlannedRename, placeItems, renamedMessage, SHOW, type PlaceItem } from "./changesText";
import type { ChangePlacesParams } from "./generated/ChangePlacesParams";
import type { Projects } from "./projects";

const pathOf = (uri: string) => vscode.Uri.parse(uri).fsPath;

export class ChangePlaces implements vscode.Disposable {
  /** The newest change the server planned; the editor has not made it yet. */
  private planned: ChangePlacesParams | undefined;
  /** The places of the last change made, for Show. */
  private made: ChangePlacesParams | undefined;
  /** For the end-to-end tests: the last message shown. */
  lastMessage: string | undefined;
  private readonly disposables: vscode.Disposable[];

  constructor(projects: Projects) {
    this.disposables = [
      projects.onDidPlanChange((places) => {
        this.planned = places;
      }),
      vscode.workspace.onDidChangeTextDocument((event) => {
        const planned = this.planned;
        // The preview shows the change in documents of its own before the editor makes it.
        if (!planned || event.document.uri.scheme !== "file") return;
        const path = event.document.uri.fsPath;
        const made = event.contentChanges.some((change) =>
          isPlannedEdit(planned, pathOf, { path, line: change.range.start.line, character: change.range.start.character, text: change.text }),
        );
        if (made) this.tell(planned);
      }),
      vscode.workspace.onDidRenameFiles((event) => {
        const planned = this.planned;
        if (planned && event.files.some((file) => isPlannedRename(planned, pathOf, file.oldUri.fsPath, file.newUri.fsPath))) this.tell(planned);
      }),
      vscode.commands.registerCommand("dbtS2.showChangePlaces", () => this.show()),
    ];
  }

  private tell(places: ChangePlacesParams): void {
    this.planned = undefined;
    this.made = places;
    const message = renamedMessage(places);
    if (!message) return;
    this.lastMessage = message;
    void vscode.window.showInformationMessage(message, SHOW).then((answer) => {
      if (answer === SHOW) void this.show();
    });
  }

  async show(): Promise<void> {
    if (!this.made) return;
    const items = placeItems(this.made);
    const picked = await vscode.window.showQuickPick<PlaceItem & vscode.QuickPickItem>(items, {
      title: this.made.title,
      placeHolder: "Go to a place the rename left",
      matchOnDescription: true,
      matchOnDetail: true,
    });
    if (!picked?.uri || !picked.range) return;
    const document = await vscode.workspace.openTextDocument(vscode.Uri.parse(picked.uri));
    const start = new vscode.Position(picked.range.start.line, picked.range.start.character);
    const end = new vscode.Position(picked.range.end.line, picked.range.end.character);
    await vscode.window.showTextDocument(document, { selection: new vscode.Range(start, end), preview: false });
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
  }
}
