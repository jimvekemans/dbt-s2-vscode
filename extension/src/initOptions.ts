// The `initializationOptions` a server starts with, from the settings. No `vscode` import: unit-tested.

import type { InitializationOptions } from "./generated/InitializationOptions";
import type { LintOptions } from "./generated/LintOptions";
import { expandPath } from "./serverPath";

/**
 * Hand-written until the server's protocol export holds the setting: the brief names it
 * `diagnosticsAsYouType`, the server reads `diagnostics.asYouType`. Both are sent until one is settled.
 */
export type StartOptions = InitializationOptions & { diagnosticsAsYouType: boolean; diagnostics: { asYouType: boolean } };

export interface StartSettings {
  profilesDir?: string;
  target?: string;
  vars?: string;
  asYouType?: boolean;
}

export function initializationOptions(
  projectDir: string,
  lint: LintOptions,
  settings: StartSettings,
  workspaceDir: string,
  home: string,
): StartOptions {
  const asYouType = settings.asYouType ?? true;
  const options: StartOptions = { projectDir, lint, diagnosticsAsYouType: asYouType, diagnostics: { asYouType } };
  const profilesDir = settings.profilesDir?.trim();
  if (profilesDir) options.profilesDir = expandPath(profilesDir, workspaceDir, home);
  const target = settings.target?.trim();
  if (target) options.target = target;
  const vars = settings.vars?.trim();
  if (vars) options.vars = vars;
  return options;
}
