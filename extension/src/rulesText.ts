// The six settings that name rules and values, sent to the server scope by scope. No `vscode` import: unit-tested.

import type { RulesOptions } from "./generated/RulesOptions";

/** The settings the server reads as places; every other setting stays with the editor. */
export const RULE_SETTINGS = [
  "dbtS2.rules",
  "dbtS2.style.finalCte",
  "dbtS2.style.imports",
  "dbtS2.style.removeCommentsStartingWith",
  "dbtS2.style.avoidFunctions",
  "dbtS2.lint.disabledRules",
] as const;

/** What `WorkspaceConfiguration.inspect` says of one setting, as far as the scopes go. */
export interface ScopedValues {
  globalValue?: unknown;
  workspaceValue?: unknown;
  workspaceFolderValue?: unknown;
}

/**
 * What each scope holds, apart, never the merged value. The folder's settings are a place
 * of their own only in a workspace opened from a `.code-workspace` file; in a folder opened
 * on its own they are the workspace's settings.
 */
export function rulesOptions(inspect: (setting: string) => ScopedValues | undefined, workspaceFile: boolean): RulesOptions {
  const user: Record<string, unknown> = {};
  const workspace: Record<string, unknown> = {};
  const folder: Record<string, unknown> = {};
  for (const setting of RULE_SETTINGS) {
    const values = inspect(setting);
    if (values?.globalValue !== undefined) user[setting] = values.globalValue;
    if (values?.workspaceValue !== undefined) workspace[setting] = values.workspaceValue;
    if (values?.workspaceFolderValue !== undefined) folder[setting] = values.workspaceFolderValue;
  }
  return workspaceFile ? { user, workspace, folder } : { user, workspace };
}
