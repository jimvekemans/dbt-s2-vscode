// The `initializationOptions` a server starts with, from the settings. No `vscode` import: unit-tested.

import type { InitializationOptions } from "./generated/InitializationOptions";
import type { RulesOptions } from "./generated/RulesOptions";
import type { EditorOptions } from "./generated/EditorOptions";
import { expandPath } from "./serverPath";

/** What the extension always sends: `diagnostics.asYouType` and the `editor` options. */
export type StartOptions = InitializationOptions & { diagnostics: { asYouType: boolean }; editor: EditorOptions };

export interface StartSettings {
  profilesDir?: string;
  target?: string;
  vars?: string;
  asYouType?: boolean;
  /** The names of the variables the extension set from env files and settings. */
  environmentNames?: string[];
}

/** The settings that reach a running server without a restart, under `dbtS2.`. */
export const EDITOR_SETTINGS = ["completion.modelsAsRef", "format.sqlfmtPath", "format.sqlfmtArgs", "inlayHints.starColumns", "style.enabled"];

export interface EditorSettings {
  modelsAsRef?: boolean;
  sqlfmtPath?: string;
  sqlfmtArgs?: string[];
  starColumns?: boolean;
  styleEnabled?: boolean;
}

export function editorOptions(settings: EditorSettings, workspaceDir: string, home: string): EditorOptions {
  const sqlfmtPath = settings.sqlfmtPath?.trim() ?? "";
  return {
    completion: { modelsAsRef: settings.modelsAsRef ?? true },
    format: {
      sqlfmtPath: sqlfmtPath === "" ? "" : expandPath(sqlfmtPath, workspaceDir, home),
      sqlfmtArgs: (settings.sqlfmtArgs ?? []).filter((arg) => typeof arg === "string"),
    },
    inlayHints: { starColumns: settings.starColumns ?? true },
    style: { enabled: settings.styleEnabled ?? true },
  };
}

export function initializationOptions(
  projectDir: string,
  rules: RulesOptions,
  settings: StartSettings,
  editor: EditorOptions,
  workspaceDir: string,
  home: string,
): StartOptions {
  const options: StartOptions = { projectDir, rules, diagnostics: { asYouType: settings.asYouType ?? true }, editor };
  const profilesDir = settings.profilesDir?.trim();
  if (profilesDir) options.profilesDir = expandPath(profilesDir, workspaceDir, home);
  const target = settings.target?.trim();
  if (target) options.target = target;
  const vars = settings.vars?.trim();
  if (vars) options.vars = vars;
  if (settings.environmentNames) options.environmentNames = settings.environmentNames;
  return options;
}
