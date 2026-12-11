// The six settings that name rules and values, sent to the server scope by scope, and the file that Create dbt_s2.yml
// writes. No `vscode` import: unit-tested.

import * as fs from "node:fs";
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

/** What *Create dbt_s2.yml* did, and the message that says so. */
export interface CreateOutcome {
  /** The file to open: the one written, or the one that was there. */
  open: string;
  message: string;
}

const baseName = (file: string): string => file.slice(Math.max(file.lastIndexOf("/"), file.lastIndexOf("\\")) + 1);

/**
 * Writes the starter file where the server says, and never over a file: a project file under
 * any of its four names is opened instead, and so is one that appeared since the server looked.
 * `writeNew` returns false when the file is there.
 */
export async function createProjectFile(
  starter: { path: string; existing: string | null; text: string },
  writeNew: (path: string, text: string) => Promise<boolean>,
): Promise<CreateOutcome> {
  if (starter.existing !== null) return { open: starter.existing, message: `${baseName(starter.existing)} is already there.` };
  if (!(await writeNew(starter.path, starter.text))) return { open: starter.path, message: `${baseName(starter.path)} is already there.` };
  return { open: starter.path, message: `Created ${baseName(starter.path)}: every rule and value as it is in force now.` };
}

/** Writes `text` to `path` unless a file is there: false then. */
export async function writeNewFile(path: string, text: string): Promise<boolean> {
  try {
    await fs.promises.writeFile(path, text, { flag: "wx" });
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST") return false;
    throw error;
  }
}

/** Where *Turn off* writes the rule: the project file, or the workspace's `dbtS2.rules`. */
export type TurnOffPlace = "projectFile" | "workspace";

export function readTurnOffPlace(argument: unknown): TurnOffPlace | undefined {
  return argument === "projectFile" || argument === "workspace" ? argument : undefined;
}

/**
 * `dbtS2.rules` of the workspace with `rule` off, and every other rule as it was. What the
 * workspace holds that is no object of states is replaced: it was no setting to keep.
 */
export function withRuleOff(workspaceValue: unknown, rule: string): Record<string, unknown> {
  const current = typeof workspaceValue === "object" && workspaceValue !== null && !Array.isArray(workspaceValue) ? workspaceValue : {};
  return { ...current, [rule]: "off" };
}

export const SHOW_RULES_BUTTON = "Show Rules";

/** The server's sentence about a setting that changes nothing, once, with *Show Rules* to say who wins. */
export async function sayThatNothingChanges(
  message: string,
  show: (message: string, ...buttons: string[]) => PromiseLike<string | undefined>,
  showRules: () => PromiseLike<unknown> | void,
): Promise<void> {
  if ((await show(message, SHOW_RULES_BUTTON)) === SHOW_RULES_BUTTON) await showRules();
}
