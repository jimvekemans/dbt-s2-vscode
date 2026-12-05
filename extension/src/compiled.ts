// dbt S2: Open Compiled SQL, a read-only view beside the model with the selection mirrored.

import * as path from "node:path";
import * as vscode from "vscode";
import { compiledViewsToRefresh } from "./analysed";
import { noLineageOf } from "./bridge";
import type { CompiledSql } from "./generated/CompiledSql";
import type { CompiledSqlParams } from "./generated/CompiledSqlParams";
import type { MapDirection } from "./generated/MapDirection";
import type { MappedRanges } from "./generated/MappedRanges";
import type { MapRangeParams } from "./generated/MapRangeParams";
import { COMPILED_SQL, MAP_RANGE } from "./generated/methods";
import type { RenderVariantName } from "./generated/RenderVariantName";
import { NotRunning, type Projects } from "./projects";
import { errorText } from "./reportDocuments";

export const COMPILED_SCHEME = "dbt-s2-compiled";

interface Target {
  model: string;
  variant: RenderVariantName;
}

function compiledUri(model: vscode.Uri, variant: RenderVariantName): vscode.Uri {
  const base = path.basename(model.fsPath, ".sql");
  const suffix = variant === "fullRefresh" ? ".full-refresh" : "";
  return vscode.Uri.from({
    scheme: COMPILED_SCHEME,
    path: `${path.dirname(model.fsPath)}/${base}${suffix}.compiled.sql`,
    query: JSON.stringify({ model: model.toString(), variant } satisfies Target),
  });
}

function targetOf(uri: vscode.Uri): Target | undefined {
  try {
    const target = JSON.parse(uri.query) as Target;
    return typeof target.model === "string" ? target : undefined;
  } catch {
    return undefined;
  }
}

function asComment(text: string): string {
  return text
    .split("\n")
    .map((line) => (line === "" ? "--" : `-- ${line}`))
    .join("\n")
    .concat("\n");
}

export class CompiledSqlViews implements vscode.TextDocumentContentProvider, vscode.Disposable {
  private readonly changed = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.changed.event;
  private readonly disposables: vscode.Disposable[] = [];
  private readonly variants = new Map<string, RenderVariantName[]>();
  private readonly highlight = vscode.window.createTextEditorDecorationType({
    backgroundColor: new vscode.ThemeColor("editor.rangeHighlightBackground"),
    borderColor: new vscode.ThemeColor("editor.rangeHighlightBorder"),
    borderStyle: "solid",
    borderWidth: "1px",
  });
  private readonly lineHighlight = vscode.window.createTextEditorDecorationType({
    backgroundColor: new vscode.ThemeColor("editor.rangeHighlightBackground"),
    isWholeLine: true,
  });
  private timer: NodeJS.Timeout | undefined;
  private sequence = 0;
  /** Per view: the text it shows, a newer text fetched for it, and its newest fetch. */
  private readonly shown = new Map<string, string>();
  private readonly fetched = new Map<string, string>();
  private readonly fetches = new Map<string, number>();

  constructor(private readonly projects: Projects) {
    this.disposables.push(
      vscode.workspace.registerTextDocumentContentProvider(COMPILED_SCHEME, this),
      vscode.commands.registerCommand("dbtS2.openCompiledSql", (uri?: vscode.Uri) => this.open(uri)),
      vscode.commands.registerCommand("dbtS2.switchCompiledVersion", () => this.switchVersion()),
      vscode.window.onDidChangeTextEditorSelection((event) => this.onSelection(event)),
      vscode.window.onDidChangeActiveTextEditor((editor) => this.updateContext(editor)),
      // Follow the model as it is typed, and the project once it has been read again.
      projects.onDidAnalyse((params) => {
        for (const view of compiledViewsToRefresh(params, this.views())) void this.refresh(vscode.Uri.parse(view));
      }),
      projects.onDidChange((server) => {
        if (!server || server.status?.phase !== "ready") return;
        for (const { view, model } of this.views()) {
          if (server.owns(vscode.Uri.parse(model))) void this.refresh(vscode.Uri.parse(view));
        }
      }),
      vscode.workspace.onDidCloseTextDocument((doc) => {
        if (doc.uri.scheme !== COMPILED_SCHEME) return;
        this.shown.delete(doc.uri.toString());
        this.fetched.delete(doc.uri.toString());
      }),
      this.highlight,
      this.lineHighlight,
    );
  }

  async provideTextDocumentContent(uri: vscode.Uri): Promise<string> {
    const key = uri.toString();
    const text = this.fetched.get(key) ?? (await this.fetch(uri));
    this.fetched.delete(key);
    this.shown.set(key, text);
    return text;
  }

  private views(): { view: string; model: string }[] {
    return vscode.workspace.textDocuments.flatMap((doc) => {
      const target = doc.uri.scheme === COMPILED_SCHEME ? targetOf(doc.uri) : undefined;
      return target ? [{ view: doc.uri.toString(), model: target.model }] : [];
    });
  }

  /** Fetches a view's text and changes the view only when the text differs, so it does not flicker. */
  private async refresh(uri: vscode.Uri): Promise<void> {
    const key = uri.toString();
    const seq = (this.fetches.get(key) ?? 0) + 1;
    this.fetches.set(key, seq);
    const text = await this.fetch(uri);
    if (this.fetches.get(key) !== seq || text === this.shown.get(key)) return;
    this.fetched.set(key, text);
    this.changed.fire(uri);
    this.followAgain(uri);
  }

  /** The highlight of the model's selection, on the new text. */
  private followAgain(uri: vscode.Uri): void {
    const target = targetOf(uri);
    const model = target && vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === target.model);
    const view = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === uri.toString());
    if (!target || !model || !view) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.mirror("templateToCompiled", target, view, model.selection), 120);
  }

  private async fetch(uri: vscode.Uri): Promise<string> {
    const target = targetOf(uri);
    if (!target) return "";
    const model = vscode.Uri.parse(target.model);
    const server = this.projects.forUri(model);
    if (!server) return "-- This file is not part of a dbt project in this workspace.\n";
    try {
      const params: CompiledSqlParams = { textDocument: { uri: target.model }, variant: target.variant };
      const compiled = await server.request<CompiledSql | null>(COMPILED_SQL, params);
      if (!compiled) return "-- This model has no full-refresh version: only incremental models have one.\n";
      this.variants.set(target.model, compiled.variants);
      this.updateContext(vscode.window.activeTextEditor);
      return compiled.sql;
    } catch (error) {
      if (error instanceof NotRunning) return "-- The dbt S2 server is not running. Run dbt S2: Restart Server.\n";
      const noLineage = noLineageOf(error);
      if (noLineage) return asComment(noLineage.message);
      return asComment(`${(error as Error).message}\nRun dbt S2: Open Compiled SQL again to retry.`);
    }
  }

  private async open(uri?: vscode.Uri): Promise<void> {
    const model = uri ?? vscode.window.activeTextEditor?.document.uri;
    if (!model || model.scheme !== "file" || !this.projects.forUri(model)) {
      void vscode.window.showInformationMessage("dbt S2: open a model of the project first.");
      return;
    }
    try {
      const doc = await vscode.workspace.openTextDocument(compiledUri(model, "normal"));
      await vscode.languages.setTextDocumentLanguage(doc, "sql");
      await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preserveFocus: true, preview: false });
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private async switchVersion(): Promise<void> {
    const editor = vscode.window.activeTextEditor;
    const target = editor && editor.document.uri.scheme === COMPILED_SCHEME ? targetOf(editor.document.uri) : undefined;
    if (!editor || !target) return;
    const next: RenderVariantName = target.variant === "normal" ? "fullRefresh" : "normal";
    const doc = await vscode.workspace.openTextDocument(compiledUri(vscode.Uri.parse(target.model), next));
    await vscode.languages.setTextDocumentLanguage(doc, "sql");
    await vscode.window.showTextDocument(doc, { viewColumn: editor.viewColumn, preview: false });
    vscode.window.setStatusBarMessage(next === "fullRefresh" ? "Showing the full-refresh version" : "Showing the normal version", 2500);
  }

  private updateContext(editor: vscode.TextEditor | undefined): void {
    const target = editor && editor.document.uri.scheme === COMPILED_SCHEME ? targetOf(editor.document.uri) : undefined;
    const many = target ? (this.variants.get(target.model)?.length ?? 0) > 1 : false;
    void vscode.commands.executeCommand("setContext", "dbtS2.compiledHasVariants", many);
  }

  private onSelection(event: vscode.TextEditorSelectionChangeEvent): void {
    // Only selections the user made; ours would bounce back and forth.
    if (event.kind !== vscode.TextEditorSelectionChangeKind.Mouse && event.kind !== vscode.TextEditorSelectionChangeKind.Keyboard) return;
    const source = event.textEditor;
    const sourceUri = source.document.uri;
    let direction: MapDirection;
    let target: Target | undefined;
    let other: vscode.TextEditor | undefined;
    if (sourceUri.scheme === COMPILED_SCHEME) {
      target = targetOf(sourceUri);
      if (!target) return;
      direction = "compiledToTemplate";
      other = vscode.window.visibleTextEditors.find((e) => e.document.uri.toString() === target!.model);
    } else if (sourceUri.scheme === "file") {
      direction = "templateToCompiled";
      const model = sourceUri.toString();
      other = vscode.window.visibleTextEditors.find(
        (e) => e.document.uri.scheme === COMPILED_SCHEME && targetOf(e.document.uri)?.model === model,
      );
      if (other) target = targetOf(other.document.uri);
    } else return;
    if (!other || !target) return;
    const selection = source.selection;
    const found = { direction, target, other, selection };
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.mirror(found.direction, found.target, found.other, found.selection), 120);
  }

  private async mirror(direction: MapDirection, target: Target, other: vscode.TextEditor, selection: vscode.Selection): Promise<void> {
    const seq = ++this.sequence;
    const server = this.projects.forUri(vscode.Uri.parse(target.model));
    if (!server?.running) return;
    const params: MapRangeParams = {
      textDocument: { uri: target.model },
      variant: target.variant,
      direction,
      range: {
        start: { line: selection.start.line, character: selection.start.character },
        end: { line: selection.end.line, character: selection.end.character },
      },
    };
    let mapped: MappedRanges;
    try {
      mapped = await server.request<MappedRanges>(MAP_RANGE, params);
    } catch {
      return;
    }
    if (seq !== this.sequence) return;
    const ranges = mapped.ranges.map(
      (r) => new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character),
    );
    const exact = mapped.exact && !selection.isEmpty;
    if (exact && ranges.length > 0) other.selections = ranges.map((r) => new vscode.Selection(r.start, r.end));
    other.setDecorations(this.highlight, exact ? ranges : []);
    other.setDecorations(this.lineHighlight, exact ? [] : ranges);
    if (ranges.length > 0) other.revealRange(ranges[0], vscode.TextEditorRevealType.InCenterIfOutsideViewport);
  }

  dispose(): void {
    clearTimeout(this.timer);
    for (const d of this.disposables) d.dispose();
    this.changed.dispose();
  }
}
