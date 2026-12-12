// The state folder of the Modified tab, as a path. Host only.

import * as path from "node:path";

/** The state folder as dbt is given it, and as it is saved: relative to the project when inside it. */
export function writeStatePath(projectDir: string, picked: string): string {
  const relative = path.relative(projectDir, picked);
  const inside = relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
  if (relative === "") return ".";
  return inside ? relative.split(path.sep).join("/") : picked;
}

export function manifestPathOf(projectDir: string, statePath: string): string {
  return path.resolve(projectDir, statePath, "manifest.json");
}
