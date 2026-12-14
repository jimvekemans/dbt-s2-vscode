// dbt S2: Add Missing Sources and Add Source…: tables the project reads and no file declares, declared in YAML.
// The server plans the edit; VS Code previews it and makes it, and the files are saved here.

import * as vscode from "vscode";
import type { MissingSource } from "./generated/MissingSource";
import type { MissingSources } from "./generated/MissingSources";
import { ADD_SOURCE_COMMAND, MISSING_SOURCES, PLAN_SOURCES } from "./generated/methods";
import type { PlanSourcesParams } from "./generated/PlanSourcesParams";
import type { PlannedChange } from "./generated/PlannedChange";
import type { SourceToAdd } from "./generated/SourceToAdd";
import type { StatusParams } from "./generated/StatusParams";
import type { ProjectServer, Projects } from "./projects";
import { waitForReadWithProgress } from "./readWait";
import { PREVIEW_NOTE } from "./refactorFileText";
import { errorText } from "./reportDocuments";
import {
  ADD_MISSING_PLACEHOLDER,
  ADD_MISSING_SOURCES_COMMAND,
  ADD_ONE_PLACEHOLDER,
  ADD_ONE_TITLE,
  NEW_FILE_PROMPT,
  READ_FAILED,
  READ_TIMED_OUT,
  SOURCE_NAME_TITLE,
  TABLE_PLACEHOLDER,
  TABLE_PROMPT,
  TYPE_A_TABLE,
  addMissingTitle,
  closingText,
  fileChoices,
  filePlaceholder,
  fileGroups,
  fileTitle,
  findItem,
  knownFile,
  modelsToConvert,
  nameGroups,
  newFileProblem,
  noMissingSources,
  parseTable,
  pickRows,
  readNewFile,
  readSourceName,
  readTypedTable,
  sourceNamePrompt,
  sourceNameProblem,
  sourcesToAdd,
  tableProblem,
  typedItem,
  useSourceButton,
  type FileChoice,
  type FileGroup,
  type ModelsToConvert,
  type TableName,
} from "./sourcesText";

/** What a declaration left: for the message after it, and for what is done once the project is read again. */
export interface Declared {
  items: SourceToAdd[];
  /** The server's sentence about the edit. */
  message: string;
  /** What the server's status was when the files were saved: `waitForRead` waits for another. */
  before: StatusParams | undefined;
  /** The files of the edit that are not saved: they had changes of the person's own, or could not be saved. */
  unsaved: string[];
  /** The models that read the tables written by hand that were declared. */
  models: ModelsToConvert;
}

/** Converts the models, all in one preview (Convert to dbt Model). */
export type ConvertModels = (server: ProjectServer, uris: readonly string[]) => Promise<void>;

interface TableEntry extends vscode.QuickPickItem {
  item?: MissingSource;
  typed?: boolean;
}

function entriesOf(items: readonly MissingSource[], ticked: boolean): TableEntry[] {
  return pickRows(items).map((row): TableEntry =>
    row.kind === "heading"
      ? { label: row.label, kind: vscode.QuickPickItemKind.Separator }
      : { label: row.label, description: row.description, detail: row.detail, picked: ticked, item: row.item },
  );
}

const canonical = (uri: string): string => vscode.Uri.parse(uri).toString();

export class Sources implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[];

  constructor(
    private readonly projects: Projects,
    private readonly convertModels: ConvertModels,
  ) {
    this.disposables = [
      vscode.commands.registerCommand(ADD_MISSING_SOURCES_COMMAND, () => this.guard(() => this.addMissing())),
      vscode.commands.registerCommand(ADD_SOURCE_COMMAND, (arg: unknown) => this.guard(() => this.addOne(arg))),
    ];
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

  private tell(message: string, warning = false): void {
    void (warning ? vscode.window.showWarningMessage(message) : vscode.window.showInformationMessage(message));
  }

  /** Every table the project reads and no file declares, ticked: untick what should stay as it is. */
  private async addMissing(): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    const found = await server.request<MissingSources>(MISSING_SOURCES);
    if (found.items.length === 0) return this.tell(noMissingSources(server.name));
    const chosen = await this.pickMany(found.items, addMissingTitle(server.name));
    if (chosen && chosen.length > 0) await this.declare(server, found, chosen, true);
  }

  /** One table: the one the argument names (the light bulb's), else picked from the missing ones or typed. */
  private async addOne(arg: unknown): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    const found = await server.request<MissingSources>(MISSING_SOURCES);
    const given = parseTable(arg);
    const item = given !== undefined ? (findItem(found.items, given) ?? typedItem(given)) : await this.pickOne(found.items);
    if (item) await this.declare(server, found, [item], true);
  }

  /**
   * The tables a conversion found out of the project: the same questions as Add Missing Sources, with these tables the
   * ones listed. Nothing is said afterwards; the conversion says what it did.
   */
  async declareTables(server: ProjectServer, tables: readonly TableName[]): Promise<Declared | undefined> {
    const found = await server.request<MissingSources>(MISSING_SOURCES);
    const items = tables.map((table) => findItem(found.items, table) ?? typedItem(table));
    const chosen = await this.pickMany(items, addMissingTitle(server.name));
    return chosen && chosen.length > 0 ? this.declare(server, found, chosen, false) : undefined;
  }

  private async pickMany(items: readonly MissingSource[], title: string): Promise<MissingSource[] | undefined> {
    const picked = await vscode.window.showQuickPick(entriesOf(items, true), { canPickMany: true, title, placeHolder: ADD_MISSING_PLACEHOLDER, matchOnDescription: true });
    return picked?.flatMap((entry) => (entry.item ? [entry.item] : []));
  }

  private async pickOne(items: readonly MissingSource[]): Promise<MissingSource | undefined> {
    const entries = entriesOf(items, false);
    const typed: TableEntry = { label: TYPE_A_TABLE, typed: true };
    const picked =
      entries.length === 0
        ? typed
        : await vscode.window.showQuickPick([...entries, { label: "", kind: vscode.QuickPickItemKind.Separator }, typed], {
            title: ADD_ONE_TITLE,
            placeHolder: ADD_ONE_PLACEHOLDER,
            matchOnDescription: true,
          });
    if (!picked) return undefined;
    if (!picked.typed) return picked.item;
    const text = await vscode.window.showInputBox({ title: ADD_ONE_TITLE, prompt: TABLE_PROMPT, placeHolder: TABLE_PLACEHOLDER, validateInput: tableProblem });
    const table = text === undefined ? undefined : readTypedTable(text);
    return table === undefined ? undefined : (findItem(items, table) ?? typedItem(table));
  }

  /** The name of the source of each group of tables written by hand. */
  private async askNames(chosen: readonly MissingSource[]): Promise<Map<string, string> | undefined> {
    const names = new Map<string, string>();
    for (const group of nameGroups(chosen)) {
      const typed = await vscode.window.showInputBox({
        title: SOURCE_NAME_TITLE,
        prompt: sourceNamePrompt(group),
        value: group.suggested,
        validateInput: sourceNameProblem,
      });
      const name = typed === undefined ? undefined : readSourceName(typed);
      if (name === undefined) return undefined;
      names.set(group.suggested, name);
    }
    return names;
  }

  /** The file of each source: asked once for the tables that share one, and not at all when it is known. */
  private async askFiles(found: MissingSources, chosen: readonly MissingSource[], names: ReadonlyMap<string, string>): Promise<Map<string, string> | undefined> {
    const files = new Map<string, string>();
    for (const group of fileGroups(chosen, names)) {
      const file = knownFile(group, found.sourceFiles) ?? (await this.askFile(found, group));
      if (file === undefined) return undefined;
      files.set(group.source, file);
    }
    return files;
  }

  private async askFile(found: MissingSources, group: FileGroup): Promise<string | undefined> {
    const choices = fileChoices(group, found.sourceFiles);
    let choice: FileChoice | undefined = choices[choices.length - 1];
    // With no sources file in the project there is nothing to pick from: the file is a new one.
    if (found.sourceFiles.length > 0) {
      const picked = await vscode.window.showQuickPick(
        choices.map((entry) => ({ label: entry.label, description: entry.description, choice: entry })),
        { title: fileTitle(group), placeHolder: filePlaceholder(group), matchOnDescription: true },
      );
      choice = picked?.choice;
    }
    if (!choice) return undefined;
    if (choice.kind === "file") return choice.file;
    const typed = await vscode.window.showInputBox({ title: fileTitle(group), prompt: NEW_FILE_PROMPT, value: found.newFile, validateInput: newFileProblem });
    return typed === undefined ? undefined : readNewFile(typed);
  }

  /** The questions, the server's plan, VS Code's preview, the edit, and the files saved. */
  private async declare(server: ProjectServer, found: MissingSources, chosen: readonly MissingSource[], close: boolean): Promise<Declared | undefined> {
    const names = await this.askNames(chosen);
    if (!names) return undefined;
    const files = await this.askFiles(found, chosen, names);
    if (!files) return undefined;
    const items = sourcesToAdd(chosen, names, files);
    if (!items) return undefined;
    const params: PlanSourcesParams = { items };
    const change = await server.request<PlannedChange>(PLAN_SOURCES, params);
    this.log(server, `Add Source: ${items.length} tables, ${change.outcome}`);
    if (change.outcome !== "changes" || change.edit === null || change.edit === undefined) {
      this.tell(change.message, change.outcome === "refused");
      return undefined;
    }
    const edit = await server.toPreviewEdit(change.edit as Parameters<typeof server.toPreviewEdit>[0], PREVIEW_NOTE);
    if (!edit) return undefined;
    const dirty = this.dirtyFiles(change.files);
    // Resolves once the preview is applied; false when it is discarded.
    const applied = await vscode.workspace.applyEdit(edit, { isRefactoring: true });
    this.log(server, `the preview was ${applied ? "applied" : "discarded"}`);
    if (!applied) return undefined;
    // What the server read when the files were saved: the next status is the project read again.
    const before = server.status;
    const unsaved = await this.saveFiles(server, change.files, dirty);
    const declared: Declared = { items, message: change.message, before, unsaved, models: modelsToConvert(chosen) };
    if (close) this.close(server, declared);
    return declared;
  }

  /** The files of the edit that are open with changes of the person's own: they stay as they are after it. */
  private dirtyFiles(files: readonly string[]): Set<string> {
    const wanted = new Set(files.map(canonical));
    return new Set(vscode.workspace.textDocuments.filter((open) => open.isDirty && wanted.has(open.uri.toString())).map((open) => open.uri.toString()));
  }

  /** Saves the files that were not dirty before, so that the server reads them; returns the files that are not saved. */
  private async saveFiles(server: ProjectServer, files: readonly string[], dirty: ReadonlySet<string>): Promise<string[]> {
    const unsaved: string[] = [];
    for (const file of files) {
      const uri = vscode.Uri.parse(file);
      if (!server.owns(uri)) continue;
      if (dirty.has(uri.toString())) {
        unsaved.push(file);
        continue;
      }
      try {
        const document = await vscode.workspace.openTextDocument(uri);
        if (document.isDirty && !(await document.save())) unsaved.push(file);
      } catch {
        unsaved.push(file);
      }
    }
    return unsaved;
  }

  /** The server's sentence; with *Use source() in N models* when tables written by hand were declared and the YAML is saved. */
  private close(server: ProjectServer, declared: Declared): void {
    const button = declared.unsaved.length === 0 && declared.models.uris.length > 0 ? useSourceButton(declared.models) : undefined;
    void vscode.window.showInformationMessage(closingText(declared.message, declared.unsaved), ...(button === undefined ? [] : [button])).then((answer) => {
      if (button !== undefined && answer === button) void this.guard(() => this.useSources(server, declared));
    });
  }

  /** The models that read the declared tables call `source()` now: the project is read again first. */
  private async useSources(server: ProjectServer, declared: Declared): Promise<void> {
    const outcome = await waitForReadWithProgress(server, declared.before);
    if (outcome !== "read") return this.tell(outcome === "timeout" ? READ_TIMED_OUT : READ_FAILED, true);
    await this.convertModels(
      server,
      declared.models.uris.filter((uri) => server.owns(vscode.Uri.parse(uri))),
    );
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
  }
}
