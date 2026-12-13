// dbt S2: Convert to dbt Model: the tables a query writes by name become ref() and source().
// A model of the project: the server plans the edit and VS Code previews it. Scratch SQL: the server gives the text of
// the whole model, and a file is made of it where the person says.

import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { uriOf } from "./commandUri";
import type { ConvertToModelParams } from "./generated/ConvertToModelParams";
import type { ConvertToModelResult } from "./generated/ConvertToModelResult";
import { CONVERT_TO_MODEL } from "./generated/methods";
import { modelFolders } from "./jinjaSql";
import type { ProjectServer, Projects } from "./projects";
import { waitForReadWithProgress } from "./readWait";
import { PREVIEW_NOTE } from "./refactorFileText";
import { errorText } from "./reportDocuments";
import type { Declared } from "./sources";
import { READ_FAILED, READ_TIMED_OUT, notSavedText, type TableName } from "./sourcesText";
import {
  ADD_AS_SOURCES,
  CONVERTING,
  CONVERT_TO_MODEL_COMMAND,
  CREATE_ANYWAY,
  NOT_A_SQL_FILE,
  REPLACE,
  SAVE_LABEL,
  SAVE_TITLE,
  SQL_FILES,
  convertStep,
  convertText,
  convertedModels,
  convertingModels,
  couldNotCreate,
  createdText,
  defaultModelName,
  isInModelFolder,
  isSqlDocument,
  mergeEdits,
  nothingConverted,
  outsideModelFolders,
  previewTitle,
  readEdit,
  readTables,
  replaceQuestion,
  startFile,
  withSqlExtension,
} from "./convertText";

/** Declares the tables as sources (Add Missing Sources' questions); undefined when nothing was declared. */
export type DeclareTables = (server: ProjectServer, tables: readonly TableName[]) => Promise<Declared | undefined>;

/** The folders of the project's models, as its `dbt_project.yml` says; dbt's default when it cannot be read. */
function readModelFolders(projectDir: string): string[] {
  try {
    return modelFolders(fs.readFileSync(path.join(projectDir, "dbt_project.yml"), "utf8"));
  } catch {
    return modelFolders(undefined);
  }
}

export class Converts implements vscode.Disposable {
  private readonly command: vscode.Disposable;

  constructor(
    private readonly projects: Projects,
    private readonly declare: DeclareTables,
  ) {
    this.command = vscode.commands.registerCommand(CONVERT_TO_MODEL_COMMAND, (arg: unknown) => this.guard(() => this.convert(arg)));
  }

  private async guard(run: () => Promise<void>): Promise<void> {
    try {
      await run();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private log(server: ProjectServer, line: string): void {
    this.projects.output.appendLine(`[dbt S2] ${server.name}: ${line}`);
  }

  private async convert(arg: unknown): Promise<void> {
    const uri = uriOf(arg);
    const document = uri && vscode.workspace.textDocuments.find((open) => open.uri.toString() === uri.toString());
    if (!uri || !isSqlDocument({ scheme: uri.scheme, path: uri.path, languageId: document?.languageId })) {
      void vscode.window.showInformationMessage(NOT_A_SQL_FILE);
      return;
    }
    const server = this.projects.routeFor(document)?.server ?? this.projects.forUri(uri) ?? (await this.projects.choose());
    if (server) await this.convertFile(server, uri);
  }

  /** The server's answer for a file: an edit to preview, or the text of a model to write. */
  private async convertFile(server: ProjectServer, uri: vscode.Uri): Promise<void> {
    const params: ConvertToModelParams = { uri: uri.toString() };
    const result = await vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: CONVERTING }, () =>
      server.request<ConvertToModelResult>(CONVERT_TO_MODEL, params),
    );
    this.log(server, `Convert to dbt Model ${uri.scheme === "file" ? uri.fsPath : uri.toString()}: ${result.outcome}, ${result.replaced} places`);
    if (result.outcome === "refused") return this.say(server, uri, result, true);
    if (typeof result.text === "string") return this.writeModel(server, uri, result, result.text);
    const edit = readEdit(result.edit);
    if (result.outcome !== "changes" || !edit) return this.say(server, uri, result, false);
    const preview = await server.toPreviewEdit(edit as Parameters<typeof server.toPreviewEdit>[0], PREVIEW_NOTE);
    if (!preview) return;
    // Resolves once the preview is applied; false when it is discarded.
    const applied = await vscode.workspace.applyEdit(preview, { isRefactoring: true });
    this.log(server, `the preview was ${applied ? "applied" : "discarded"}`);
    if (applied) this.say(server, uri, result, false);
  }

  /** The server's sentence, and the tables the project does not have, with the button that declares them. */
  private say(server: ProjectServer, target: vscode.Uri, result: ConvertToModelResult, warning: boolean): void {
    const unknown = result.unknownTables ?? [];
    const tables = readTables(unknown);
    const show = warning ? vscode.window.showWarningMessage : vscode.window.showInformationMessage;
    void show(convertText(result.message, unknown), ...(tables.length > 0 ? [ADD_AS_SOURCES] : [])).then((answer) => {
      if (answer === ADD_AS_SOURCES) void this.guard(() => this.addAsSources(server, target, tables));
    });
  }

  /** The tables are declared, and the project is read with them: then the file is converted again. */
  private async addAsSources(server: ProjectServer, target: vscode.Uri, tables: readonly TableName[]): Promise<void> {
    const declared = await this.declare(server, tables);
    if (!declared) return;
    if (declared.unsaved.length > 0) {
      void vscode.window.showWarningMessage(notSavedText(declared.unsaved));
      return;
    }
    const outcome = await waitForReadWithProgress(server, declared.before);
    if (outcome !== "read") {
      void vscode.window.showWarningMessage(outcome === "timeout" ? READ_TIMED_OUT : READ_FAILED);
      return;
    }
    await this.convertFile(server, target);
  }

  /** Scratch SQL: where to save the model; the file is made through a workspace edit, and opened. */
  private async writeModel(server: ProjectServer, source: vscode.Uri, result: ConvertToModelResult, text: string): Promise<void> {
    const folders = readModelFolders(server.projectDir);
    const name = defaultModelName({ scheme: source.scheme, path: source.path });
    const asked = await vscode.window.showSaveDialog({
      title: SAVE_TITLE,
      saveLabel: SAVE_LABEL,
      defaultUri: vscode.Uri.file(startFile(server.projectDir, folders, name)),
      filters: { [SQL_FILES]: ["sql"] },
    });
    if (!asked) return;
    // The dialog asked about the name the person typed: another name, with `.sql` added, has not been asked about.
    const target = asked.with({ path: withSqlExtension(asked.path) });
    const existed = await this.exists(target);
    if (existed && target.toString() !== asked.toString()) {
      const answer = await vscode.window.showWarningMessage(replaceQuestion(path.basename(target.path)), { modal: true }, REPLACE);
      if (answer !== REPLACE) return;
    }
    if (target.scheme === "file" && !isInModelFolder(target.fsPath, server.projectDir, folders)) {
      const answer = await vscode.window.showWarningMessage(outsideModelFolders(path.basename(target.path)), { modal: true }, CREATE_ANYWAY);
      if (answer !== CREATE_ANYWAY) return;
    }
    const edit = new vscode.WorkspaceEdit();
    edit.createFile(target, { overwrite: existed, contents: new TextEncoder().encode(text) });
    if (!(await vscode.workspace.applyEdit(edit))) throw new Error(couldNotCreate(path.basename(target.path)));
    this.log(server, `Convert to dbt Model: wrote ${target.toString()}`);
    await vscode.window.showTextDocument(target, { preview: false });
    this.say(server, target, { ...result, message: createdText(path.basename(target.path), result.message) }, false);
  }

  private async exists(uri: vscode.Uri): Promise<boolean> {
    try {
      await vscode.workspace.fs.stat(uri);
      return true;
    } catch {
      return false;
    }
  }

  /** Several models at once, in one preview: each is converted by the server, and their edits are previewed together. */
  async convertModels(server: ProjectServer, uris: readonly string[]): Promise<void> {
    if (uris.length === 0) return;
    const found = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: convertingModels(uris.length), cancellable: true }, async (progress, token) => {
      const results: { uri: string; result: ConvertToModelResult | undefined }[] = [];
      for (const [index, uri] of uris.entries()) {
        if (token.isCancellationRequested) return undefined;
        progress.report({ message: convertStep(index + 1, uris.length) });
        const params: ConvertToModelParams = { uri };
        try {
          results.push({ uri, result: await server.request<ConvertToModelResult>(CONVERT_TO_MODEL, params) });
        } catch (error) {
          this.log(server, `Convert to dbt Model ${uri}: ${errorText(error)}`);
          results.push({ uri, result: undefined });
        }
      }
      return results;
    });
    if (!found) return;
    const planned = found.flatMap(({ result }) => {
      const edit = result?.outcome === "changes" && typeof result.text !== "string" ? readEdit(result.edit) : undefined;
      return result && edit ? [{ result, edit }] : [];
    });
    if (planned.length === 0) {
      void vscode.window.showInformationMessage(nothingConverted(found.length));
      return;
    }
    const merged = mergeEdits(
      planned.map((entry) => entry.edit),
      previewTitle(planned.length),
    );
    const preview = await server.toPreviewEdit(merged as Parameters<typeof server.toPreviewEdit>[0], PREVIEW_NOTE);
    if (!preview) return;
    const applied = await vscode.workspace.applyEdit(preview, { isRefactoring: true });
    this.log(server, `the preview of ${planned.length} models was ${applied ? "applied" : "discarded"}`);
    if (!applied) return;
    const places = planned.reduce((sum, entry) => sum + entry.result.replaced, 0);
    void vscode.window.showInformationMessage(convertedModels(places, planned.length, found.length - planned.length));
  }

  dispose(): void {
    this.command.dispose();
  }
}
