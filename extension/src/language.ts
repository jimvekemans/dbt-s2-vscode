// Opens the .sql files of a dbt project's models, macros, tests, analyses and snapshots as Jinja SQL.

import * as fs from "node:fs";
import * as path from "node:path";
import * as vscode from "vscode";
import { AUTO_LANGUAGE_SETTING, JINJA_SQL, packageDir, shouldSwitchToJinjaSql, sqlFolders } from "./jinjaSql";
import type { Projects } from "./projects";

export class JinjaSqlLanguage implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[] = [];
  private readonly byHand = new Set<string>();
  /** Closed as Jinja SQL in this turn: VS Code changes a language by closing and opening at once. */
  private readonly closingJinja = new Set<string>();
  private readonly folders = new Map<string, { mtimeMs: number; folders: string[] }>();

  constructor(private readonly projects: Projects) {
    this.disposables.push(
      vscode.workspace.onDidCloseTextDocument((doc) => {
        if (doc.languageId !== JINJA_SQL) return;
        const key = doc.uri.toString();
        this.closingJinja.add(key);
        setTimeout(() => this.closingJinja.delete(key), 0);
      }),
      vscode.workspace.onDidOpenTextDocument((doc) => {
        const key = doc.uri.toString();
        if (this.closingJinja.has(key) && doc.languageId !== JINJA_SQL) this.byHand.add(key);
        void this.consider(doc);
      }),
      vscode.workspace.onDidChangeConfiguration((event) => {
        if (event.affectsConfiguration(AUTO_LANGUAGE_SETTING)) this.considerAll();
      }),
      // Files opened before the projects were found.
      projects.onDidChange((server) => {
        if (!server) this.considerAll();
      }),
    );
    this.considerAll();
  }

  private considerAll(): void {
    for (const doc of vscode.workspace.textDocuments) void this.consider(doc);
  }

  private async consider(doc: vscode.TextDocument): Promise<void> {
    if (doc.uri.scheme !== "file" || doc.languageId !== "sql") return;
    const server = this.projects.forUri(doc.uri);
    if (!server) return;
    const projectDir = packageDir(doc.uri.fsPath, server.projectDir) ?? server.projectDir;
    const switchIt = shouldSwitchToJinjaSql({
      file: doc.uri.fsPath,
      projectDir,
      folders: this.foldersOf(projectDir),
      languageId: doc.languageId,
      auto: vscode.workspace.getConfiguration(undefined, doc.uri).get<boolean>(AUTO_LANGUAGE_SETTING) ?? true,
      byHand: this.byHand.has(doc.uri.toString()),
    });
    if (!switchIt) return;
    try {
      await vscode.languages.setTextDocumentLanguage(doc, JINJA_SQL);
    } catch {
      // Closed in the meantime.
    }
  }

  /** Read again when dbt_project.yml changes. */
  private foldersOf(projectDir: string): string[] {
    const file = path.join(projectDir, "dbt_project.yml");
    let mtimeMs = -1;
    try {
      mtimeMs = fs.statSync(file).mtimeMs;
    } catch {
      // No dbt_project.yml: dbt's default folders.
    }
    const known = this.folders.get(projectDir);
    if (known && known.mtimeMs === mtimeMs) return known.folders;
    let text: string | undefined;
    try {
      text = mtimeMs >= 0 ? fs.readFileSync(file, "utf8") : undefined;
    } catch {
      text = undefined;
    }
    const folders = sqlFolders(text);
    this.folders.set(projectDir, { mtimeMs, folders });
    return folders;
  }

  dispose(): void {
    for (const d of this.disposables) d.dispose();
  }
}
