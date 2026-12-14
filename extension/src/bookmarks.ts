// dbt S2: Bookmark Query and Show Bookmarks: a statement the Results panel shows, kept under a name.

import * as crypto from "node:crypto";
import * as vscode from "vscode";
import {
  BOOKMARK_ACTIONS,
  COPY_SQL,
  DELETE,
  NAME_NEEDED,
  NAME_PROMPT,
  NOTHING_TO_BOOKMARK,
  OPEN,
  RENAME,
  addBookmark,
  bookmarkDocument,
  bookmarkPickItems,
  bookmarked,
  defaultName,
  deleteQuestion,
  noBookmarks,
  parseStored,
  prepareBookmark,
  removeBookmark,
  renameBookmark,
  standardizeName,
  withBookmarks,
  type Bookmark,
} from "./bookmarksText";
import type { PreviewResult } from "./generated/PreviewResult";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

/** Workspace state only: a bookmark is one person's, and a repository carries none. */
const STORE_KEY = "dbtS2.bookmarks";

/** What the Results panel shows, for the one who bookmarks it. */
export type ShownStatement = () => { server: ProjectServer; result: PreviewResult } | undefined;

export class Bookmarks implements vscode.Disposable {
  private readonly disposables: vscode.Disposable[];

  constructor(
    private readonly projects: Projects,
    private readonly workspaceState: vscode.Memento,
    private readonly shown: ShownStatement,
  ) {
    this.disposables = [
      vscode.commands.registerCommand("dbtS2.bookmarkQuery", () => this.guard(() => this.bookmark())),
      vscode.commands.registerCommand("dbtS2.showBookmarks", () => this.guard(() => this.showBookmarks())),
    ];
  }

  private async guard(run: () => Promise<void>): Promise<void> {
    try {
      await run();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  }

  private list(server: ProjectServer): Bookmark[] {
    return parseStored(this.workspaceState.get(STORE_KEY))[server.projectDir] ?? [];
  }

  private async keep(server: ProjectServer, bookmarks: Bookmark[]): Promise<void> {
    const store = parseStored(this.workspaceState.get(STORE_KEY));
    await this.workspaceState.update(STORE_KEY, withBookmarks(store, server.projectDir, bookmarks));
  }

  private askName(value: string): Thenable<string | undefined> {
    return vscode.window.showInputBox({
      title: "dbt S2: Bookmark Query",
      prompt: NAME_PROMPT,
      value,
      validateInput: (typed) => (standardizeName(typed) === undefined ? NAME_NEEDED : undefined),
    });
  }

  private async bookmark(): Promise<void> {
    const shown = this.shown();
    const sql = shown?.result.sql;
    if (!shown || sql === null || sql === undefined) {
      void vscode.window.showInformationMessage(NOTHING_TO_BOOKMARK);
      return;
    }
    const name = standardizeName((await this.askName(defaultName(shown.result))) ?? "");
    if (name === undefined) return;
    const bookmark = prepareBookmark({ ...shown.result, sql }, name, crypto.randomUUID(), new Date());
    const added = addBookmark(this.list(shown.server), bookmark, shown.server.name);
    if (added.kind === "refused") {
      void vscode.window.showWarningMessage(added.reason);
      return;
    }
    await this.keep(shown.server, added.bookmarks);
    vscode.window.setStatusBarMessage(bookmarked(name), 3000);
  }

  private async showBookmarks(): Promise<void> {
    const server = await this.projects.choose();
    if (!server) return;
    const items = bookmarkPickItems(this.list(server));
    if (items.length === 0) {
      void vscode.window.showInformationMessage(noBookmarks(server.name));
      return;
    }
    const picked = await vscode.window.showQuickPick(items, {
      title: `dbt S2: the bookmarked queries of ${server.name}`,
      matchOnDescription: true,
      matchOnDetail: true,
    });
    if (!picked) return;
    const action = await vscode.window.showQuickPick([...BOOKMARK_ACTIONS], { title: picked.label });
    if (action === OPEN) await this.open(picked.bookmark);
    if (action === COPY_SQL) await vscode.env.clipboard.writeText(picked.bookmark.sql);
    if (action === RENAME) await this.rename(server, picked.bookmark);
    if (action === DELETE) await this.remove(server, picked.bookmark);
  }

  /** An untitled SQL document is scratch SQL: Ctrl+Enter sends the statement again, through the read-only guard. */
  private async open(bookmark: Bookmark): Promise<void> {
    const document = await vscode.workspace.openTextDocument({ language: "sql", content: bookmarkDocument(bookmark) });
    await vscode.window.showTextDocument(document, { preview: false });
  }

  private async rename(server: ProjectServer, bookmark: Bookmark): Promise<void> {
    const name = standardizeName((await this.askName(bookmark.name)) ?? "");
    if (name !== undefined) await this.keep(server, renameBookmark(this.list(server), bookmark.id, name));
  }

  private async remove(server: ProjectServer, bookmark: Bookmark): Promise<void> {
    const answer = await vscode.window.showWarningMessage(deleteQuestion(bookmark.name), { modal: true }, DELETE);
    if (answer === DELETE) await this.keep(server, removeBookmark(this.list(server), bookmark.id));
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
  }
}
