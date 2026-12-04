// Read-only Markdown documents shown in a preview tab.

import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { openableLinks } from "./reports";

/**
 * Reports are written as files under the extension's storage and previewed from there:
 * the Markdown preview opens relative links from a file, but renders `file:` links
 * and links from virtual documents as plain text or not at all.
 */
export class ReportDocuments implements vscode.Disposable {
  constructor(private readonly storageDir: string) {}

  /** `projectDir`: where the report's project-relative and `file:` links point. */
  async show(title: string, markdown: string, projectDir: string): Promise<void> {
    const dir = path.join(this.storageDir, "reports");
    await fs.promises.mkdir(dir, { recursive: true });
    const file = path.join(dir, `${title.replace(/\s*[\\/:*?"<>|]+\s*/g, " ")}.md`);
    await fs.promises.writeFile(file, openableLinks(markdown, projectDir, dir));
    await vscode.commands.executeCommand("markdown.showPreview", vscode.Uri.file(file));
  }

  dispose(): void {}
}

export function errorText(error: unknown): string {
  const message = (error as Error)?.message ?? String(error);
  return /^dbt S2\b/.test(message) ? message : `dbt S2: ${message}`;
}
