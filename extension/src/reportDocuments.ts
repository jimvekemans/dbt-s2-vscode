// Read-only Markdown documents shown in a preview tab, and read-only texts beside the editor.

import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { openableLinks } from "./reports";

const TEXT_SCHEME = "dbt-s2-text";

/**
 * Reports are written as files under the extension's storage and previewed from there:
 * the Markdown preview opens relative links from a file, but renders `file:` links
 * and links from virtual documents as plain text or not at all.
 */
export class ReportDocuments implements vscode.TextDocumentContentProvider, vscode.Disposable {
  private readonly texts = new Map<string, string>();
  private readonly changed = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.changed.event;
  private readonly provider: vscode.Disposable;

  constructor(private readonly storageDir: string) {
    this.provider = vscode.workspace.registerTextDocumentContentProvider(TEXT_SCHEME, this);
  }

  /** A read-only document beside the editor; its tab reads `name`. */
  async showText(name: string, text: string): Promise<void> {
    const uri = vscode.Uri.from({ scheme: TEXT_SCHEME, path: `/${name}` });
    this.texts.set(uri.toString(), text);
    this.changed.fire(uri);
    const doc = await vscode.workspace.openTextDocument(uri);
    await vscode.languages.setTextDocumentLanguage(doc, "markdown");
    await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preview: false });
  }

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.texts.get(uri.toString()) ?? "";
  }

  /**
   * `projectDir`: where the report's project-relative and `file:` links point. A document with
   * texts of the project in it (`openLinks: false`) is shown as it is: no text of it is a link.
   */
  async show(title: string, markdown: string, projectDir: string, options: { openLinks: boolean } = { openLinks: true }): Promise<void> {
    const dir = path.join(this.storageDir, "reports");
    await fs.promises.mkdir(dir, { recursive: true });
    const file = path.join(dir, `${title.replace(/\s*[\\/:*?"<>|]+\s*/g, " ")}.md`);
    await fs.promises.writeFile(file, options.openLinks ? openableLinks(markdown, projectDir, dir) : markdown);
    await vscode.commands.executeCommand("markdown.showPreview", vscode.Uri.file(file));
    // A preview that is open already shows the text it had, though the file changed.
    await vscode.commands.executeCommand("markdown.preview.refresh");
  }

  dispose(): void {
    this.provider.dispose();
    this.changed.dispose();
  }
}

export function errorText(error: unknown): string {
  const message = (error as Error)?.message ?? String(error);
  return /^dbt S2\b/.test(message) ? message : `dbt S2: ${message}`;
}
