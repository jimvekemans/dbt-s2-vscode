// Just enough YAML reading to offer the targets of the project's profile.

import * as fs from "node:fs";
import * as path from "node:path";
import { expandPath } from "./serverPath";

/** The `profile:` of a `dbt_project.yml`. */
export function profileName(projectYml: string): string | undefined {
  const match = /^profile\s*:\s*["']?([^"'\s#]+)/m.exec(projectYml);
  return match?.[1];
}

/** The output names under `<profile>.outputs` and the profile's default `target`. */
export function listTargets(profilesYml: string, profile: string): { targets: string[]; defaultTarget?: string } {
  const lines = profilesYml.replace(/\r\n?/g, "\n").split("\n");
  const key = (line: string) => /^(\s*)["']?([^"':#]+?)["']?\s*:(.*)$/.exec(line);
  const indentOf = (line: string) => line.length - line.trimStart().length;
  const result: { targets: string[]; defaultTarget?: string } = { targets: [] };
  let i = lines.findIndex((line) => {
    const m = key(line);
    return m !== null && m[1] === "" && m[2].trim() === profile;
  });
  if (i < 0) return result;
  let childIndent = -1;
  let outputsIndent = -1;
  let targetIndent = -1;
  for (i++; i < lines.length; i++) {
    const line = lines[i];
    if (line.trim() === "" || line.trimStart().startsWith("#")) continue;
    const indent = indentOf(line);
    if (indent === 0) break;
    const m = key(line);
    if (!m) continue;
    if (childIndent < 0) childIndent = indent;
    if (indent === childIndent) {
      outputsIndent = -1;
      targetIndent = -1;
      const name = m[2].trim();
      if (name === "outputs") outputsIndent = indent;
      if (name === "target") {
        const value = m[3].trim().replace(/^["']|["']$/g, "");
        if (value !== "" && !value.includes("{{")) result.defaultTarget = value;
      }
      continue;
    }
    if (outputsIndent >= 0 && indent > outputsIndent) {
      if (targetIndent < 0) targetIndent = indent;
      if (indent === targetIndent) result.targets.push(m[2].trim());
    }
  }
  return result;
}

/**
 * The targets of the project's profile, from the `profiles.yml` dbt reads: in `profilesDir` (the setting, `~`
 * and `${workspaceFolder}` expanded), else in the project, then in `~/.dbt`. None when it cannot be read.
 */
export function readProfileTargets(
  projectDir: string,
  profilesDir: string | undefined,
  folderDir: string,
  home: string,
): { targets: string[]; defaultTarget?: string } {
  try {
    const profile = profileName(fs.readFileSync(path.join(projectDir, "dbt_project.yml"), "utf8"));
    if (!profile) return { targets: [] };
    const setting = profilesDir?.trim();
    const dirs = [setting ? expandPath(setting, folderDir, home) : projectDir, path.join(home, ".dbt")];
    for (const dir of dirs) {
      const file = path.join(dir, "profiles.yml");
      if (fs.existsSync(file)) return listTargets(fs.readFileSync(file, "utf8"), profile);
    }
  } catch {
    // Fall through to typing a target name.
  }
  return { targets: [] };
}
