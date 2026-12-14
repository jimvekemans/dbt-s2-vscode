// Waiting for the server to read the project again after files were saved: a conversion right after new sources
// are saved would still see the old project.

import * as vscode from "vscode";
import type { StatusParams } from "./generated/StatusParams";
import type { ProjectServer } from "./projects";
import { READ_TIMEOUT_MS, READING_SOURCES, readSince, type ReadOutcome } from "./sourcesText";

/**
 * Resolves when the server reports the project read again: a status that is not `before`, the one it had when the files
 * were saved, and says ready. Failed when the new reading is stale or in error, or the server stopped; `timeout` when it
 * says nothing in `timeoutMs`.
 */
export function waitForRead(server: ProjectServer, before: StatusParams | undefined, timeoutMs = READ_TIMEOUT_MS): Promise<ReadOutcome> {
  return new Promise((resolve) => {
    const finish = (outcome: ReadOutcome) => {
      listener.dispose();
      clearTimeout(timer);
      resolve(outcome);
    };
    const check = () => {
      const state = readSince(before, server.status);
      if (state !== "waiting") finish(state);
      else if (server.state.kind === "failed" || server.state.kind === "missing") finish("failed");
    };
    const listener = server.onDidChange(check);
    const timer = setTimeout(() => finish("timeout"), timeoutMs);
    check();
  });
}

/** The wait, shown in the status bar while it lasts. */
export function waitForReadWithProgress(server: ProjectServer, before: StatusParams | undefined): Thenable<ReadOutcome> {
  return vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: READING_SOURCES }, () => waitForRead(server, before));
}
