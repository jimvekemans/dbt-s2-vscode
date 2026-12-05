// The `initializationOptions` a server starts with, from the settings. No `vscode` import: unit-tested.

import type { InitializationOptions } from "./generated/InitializationOptions";
import type { LintOptions } from "./generated/LintOptions";
import { expandPath } from "./serverPath";

/** `diagnostics` is hand-written until the server's protocol export holds it. */
export type StartOptions = InitializationOptions & { diagnostics: { asYouType: boolean } };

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
  const options: StartOptions = { projectDir, lint, diagnostics: { asYouType: settings.asYouType ?? true } };
  const profilesDir = settings.profilesDir?.trim();
  if (profilesDir) options.profilesDir = expandPath(profilesDir, workspaceDir, home);
  const target = settings.target?.trim();
  if (target) options.target = target;
  const vars = settings.vars?.trim();
  if (vars) options.vars = vars;
  return options;
}
