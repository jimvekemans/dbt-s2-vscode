// The buttons of the getting-started tour that need a model. A walkthrough page is the active editor when one is
// clicked, so the command a step ends in would find no model: this opens one beside the page first (the model last in
// front, else the project's best), then runs the command. Nothing here needs a warehouse.

import * as vscode from "vscode";
import type { Projects } from "./projects";
import { NO_TOUR_MODEL, TOUR_STEPS, columnToTry, pickTourModel, type TourStep } from "./tourText";

const LOOKED_AT = 40;

export function registerTour(projects: Projects): vscode.Disposable {
  let last: vscode.Uri | undefined;
  const remember = (editor: vscode.TextEditor | undefined): void => {
    const uri = editor?.document.uri;
    if (uri?.scheme === "file" && uri.fsPath.endsWith(".sql") && projects.forUri(uri)) last = uri;
  };
  remember(vscode.window.activeTextEditor);

  const model = async (): Promise<vscode.Uri | undefined> => {
    if (last) return last;
    const server = projects.active() ?? projects.all()[0];
    if (!server) return undefined;
    const files = await vscode.workspace.findFiles(new vscode.RelativePattern(server.projectDir, "models/**/*.sql"), undefined, LOOKED_AT);
    const candidates = await Promise.all(
      files.map(async (file) => ({ path: file.fsPath, text: Buffer.from(await vscode.workspace.fs.readFile(file)).toString("utf8") })),
    );
    const path = pickTourModel(candidates.sort((a, b) => a.path.localeCompare(b.path)));
    return path === undefined ? undefined : vscode.Uri.file(path);
  };

  const run = async (step: TourStep): Promise<void> => {
    const uri = await model();
    if (!uri) {
      void vscode.window.showInformationMessage(NO_TOUR_MODEL);
      return;
    }
    // Beside the tour, in the group the model is already in if it is on screen: the tour page stays where it is, and the next
    // step is a click away.
    const shown = vscode.window.visibleTextEditors.find((editor) => editor.document.uri.toString() === uri.toString());
    const editor = await vscode.window.showTextDocument(uri, { viewColumn: shown?.viewColumn ?? vscode.ViewColumn.Beside, preview: false });
    // The trace follows the cursor: put it on a column, unless the user has already put it somewhere.
    if (step === "lineage" && editor.selection.isEmpty && editor.selection.active.line === 0 && editor.selection.active.character === 0) {
      const offset = columnToTry(editor.document.getText());
      if (offset !== undefined) {
        const at = editor.document.positionAt(offset);
        editor.selection = new vscode.Selection(at, at);
        editor.revealRange(new vscode.Range(at, at));
      }
    }
    await vscode.commands.executeCommand(TOUR_STEPS[step].then);
    if (step === "lineage") await vscode.commands.executeCommand("dbtS2.traceColumn");
  };
  const steps = Object.keys(TOUR_STEPS) as TourStep[];
  return vscode.Disposable.from(
    vscode.window.onDidChangeActiveTextEditor(remember),
    ...steps.map((step) => vscode.commands.registerCommand(TOUR_STEPS[step].command, () => run(step))),
  );
}
