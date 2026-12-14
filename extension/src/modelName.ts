// dbt S2: Copy Model Name: the name `ref()` takes for the file, on the clipboard.

import * as vscode from "vscode";
import { uriOf } from "./commandUri";
import { NODE_OF_FILE } from "./generated/methods";
import type { NodeOfFile } from "./generated/NodeOfFile";
import type { NodeOfFileParams } from "./generated/NodeOfFileParams";
import { copied, NOT_A_NODE, stemOf } from "./modelNameText";
import type { ProjectServer, Projects } from "./projects";
import { errorText } from "./reportDocuments";

/**
 * The server knows the name of a versioned model and of a snapshot, which the file's name does not
 * say. While the project is being read it cannot answer, and the file's own name is the name then.
 */
async function nameOf(server: ProjectServer, uri: vscode.Uri): Promise<string | undefined> {
  let found: NodeOfFile | null;
  try {
    found = await server.request<NodeOfFile | null>(NODE_OF_FILE, { uri: uri.toString() } satisfies NodeOfFileParams);
  } catch {
    return stemOf(uri.fsPath);
  }
  return found?.name;
}

export function registerModelName(projects: Projects): vscode.Disposable {
  return vscode.commands.registerCommand("dbtS2.copyModelName", async (arg: unknown) => {
    try {
      const uri = uriOf(arg);
      const server = uri?.scheme === "file" ? projects.forUri(uri) : undefined;
      const name = uri && server ? await nameOf(server, uri) : undefined;
      if (name === undefined) {
        void vscode.window.showInformationMessage(NOT_A_NODE);
        return;
      }
      await vscode.env.clipboard.writeText(name);
      vscode.window.setStatusBarMessage(copied(name), 3000);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  });
}
