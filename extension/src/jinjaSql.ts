// Which files open as Jinja SQL, and the note about dbt Power User. No `vscode` import: unit-tested.

import * as path from "node:path";

export const JINJA_SQL = "jinja-sql";
export const AUTO_LANGUAGE_SETTING = "dbtS2.language.auto";

/** The dbt_project.yml keys of folders whose .sql files are Jinja, with dbt's defaults. */
const FOLDER_KEYS: [key: string, fallback: string][] = [
  ["model-paths", "models"],
  ["macro-paths", "macros"],
  ["test-paths", "tests"],
  ["analysis-paths", "analyses"],
  ["snapshot-paths", "snapshots"],
];

function unquote(text: string): string {
  return text.trim().replace(/^(["'])(.*)\1$/, "$2");
}

/** A top-level list in `dbt_project.yml`, flow (`[a, b]`) or block (`- a`); undefined when absent. */
function topLevelList(yml: string, key: string): string[] | undefined {
  const lines = yml.replace(/\r\n?/g, "\n").split("\n");
  const at = lines.findIndex((line) => new RegExp(`^["']?${key}["']?\\s*:`).test(line));
  if (at < 0) return undefined;
  const rest = lines[at].slice(lines[at].indexOf(":") + 1).replace(/\s#.*$/, "").trim();
  if (rest.startsWith("[")) {
    return rest
      .replace(/^\[|\]$/g, "")
      .split(",")
      .map(unquote)
      .filter((item) => item !== "");
  }
  if (rest !== "") return [unquote(rest)];
  const items: string[] = [];
  for (const line of lines.slice(at + 1)) {
    if (line.trim() === "" || line.trimStart().startsWith("#")) continue;
    const item = /^\s*-\s*(.*?)\s*(#.*)?$/.exec(line);
    if (!item) break;
    items.push(unquote(item[1]));
  }
  return items;
}

/** The folders, relative to the project, whose .sql files are models, macros, tests, analyses or snapshots. */
export function sqlFolders(projectYml: string | undefined): string[] {
  const yml = projectYml ?? "";
  return FOLDER_KEYS.flatMap(([key, fallback]) => {
    const legacy = key === "model-paths" ? topLevelList(yml, "source-paths") : undefined;
    return topLevelList(yml, key) ?? legacy ?? [fallback];
  });
}

/** The folders of the project's models, relative to it: `model-paths` (or the older `source-paths`), else `models`. */
export function modelFolders(projectYml: string | undefined): string[] {
  const yml = projectYml ?? "";
  const folders = topLevelList(yml, "model-paths") ?? topLevelList(yml, "source-paths") ?? [];
  return folders.length > 0 ? folders : ["models"];
}

function isInside(file: string, dir: string): boolean {
  const relative = path.relative(dir, file);
  return relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
}

/** The installed package a file belongs to: `<project>/dbt_packages/<name>`. */
export function packageDir(file: string, projectDir: string): string | undefined {
  const parts = path.relative(projectDir, file).split(path.sep);
  return parts.length > 2 && parts[0] === "dbt_packages" ? path.join(projectDir, parts[0], parts[1]) : undefined;
}

export interface LanguageCase {
  /** Absolute path of the file. */
  file: string;
  /** The project (or installed package) the file is in, and its folders from `sqlFolders`. */
  projectDir: string;
  folders: string[];
  languageId: string;
  /** The `dbtS2.language.auto` setting. */
  auto: boolean;
  /** The user gave this file another language after it opened as Jinja SQL. */
  byHand: boolean;
}

/** Whether a document that just opened should switch to Jinja SQL. */
export function shouldSwitchToJinjaSql(c: LanguageCase): boolean {
  if (!c.auto || c.byHand || c.languageId !== "sql" || !c.file.toLowerCase().endsWith(".sql")) return false;
  return c.folders.some((folder) => isInside(c.file, path.resolve(c.projectDir, folder)));
}

export const POWER_USER_ID = "innoverio.vscode-dbt-power-user";
export const POWER_USER_NOTE = "dbt Power User is also active here: lists and formatting may double. Disable it for this workspace.";

/** The status bar's extra line when dbt Power User is enabled; `enabledIds` lists the enabled extensions. */
export function powerUserNote(enabledIds: readonly string[]): string | undefined {
  return enabledIds.some((id) => id.toLowerCase() === POWER_USER_ID) ? POWER_USER_NOTE : undefined;
}
