// Folder events the `*.sql` / `*.yml` watcher cannot see.

import * as path from "node:path";

const SKIPPED = new Set([".git", "target", "logs", "node_modules", "dbt_packages", "dbt_internal_packages", ".venv", "venv"]);

/**
 * A folder created or deleted inside the project, such as `models/wide` when a git
 * checkout removes it with all its models: the file watcher then reports the folder
 * alone, which its `**\/*.sql` pattern does not match.
 */
export function isProjectFolderEvent(projectDir: string, file: string): boolean {
  const relative = path.relative(projectDir, file);
  if (relative === "" || relative.startsWith("..") || path.isAbsolute(relative)) return false;
  const parts = relative.split(path.sep);
  if (parts.some((part) => SKIPPED.has(part) || part.startsWith("."))) return false;
  return !path.basename(file).includes(".");
}
