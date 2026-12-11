// Which project server gets an open SQL document, scratch SQL included. No `vscode` import: unit-tested.

import * as path from "node:path";

/** The project's YAML goes to its server (completion and hover), once the server reads it as YAML. */
export const PROJECT_YAML_TO_SERVER = true;

/** Untitled documents in these languages are scratch SQL. */
export const SCRATCH_LANGUAGES = ["sql", "jinja-sql"];

export interface ProjectPlace {
  projectDir: string;
  /** The workspace folder the project was found in: its path and its place in the window. */
  folderDir: string;
  folderIndex: number;
}

export interface DocumentPlace {
  scheme: string;
  /** The file path; empty for an untitled document. */
  file: string;
  languageId: string;
}

/**
 * What a server's document selector holds: `.sql` or YAML files under a folder, the `.sql` files directly in a
 * folder, or untitled documents of a language.
 */
export type SyncFilter = { scheme: "file"; under: string; files: "sql" | "yaml" | "sqlDirectly" } | { scheme: "untitled"; language: string };

export interface Route {
  projectDir: string;
  /** SQL that is no file of a dbt project; its names come from this project. */
  scratch: boolean;
}

function isInside(file: string, dir: string): boolean {
  const relative = path.relative(dir, file);
  return relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
}

/** Where a server started with this environment keeps its statement logs, as it finds its cache: `$XDG_CACHE_HOME`, else `~/.cache`. */
export function statementLogsFolder(env: { XDG_CACHE_HOME?: string; HOME?: string }, tempDir: string): string {
  const cache = env.XDG_CACHE_HOME ?? (env.HOME !== undefined ? path.join(env.HOME, ".cache") : tempDir);
  return path.join(cache, "dbt-s2", "projects");
}

/** The statement log (`<logs folder>/<project>/live/statements.sql`) is dbt S2's own output, no one's SQL to run. */
function isStatementLog(file: string, logsFolders: readonly string[]): boolean {
  return logsFolders.some((folder) => {
    const parts = path.relative(folder, file).split(path.sep);
    return isInside(file, folder) && parts.length === 3 && parts[1] === "live" && parts[2] === "statements.sql";
  });
}

/** What `routeOf` needs besides the document and the projects. */
export interface RouteRules {
  /** The project's YAML goes to its server; default `PROJECT_YAML_TO_SERVER`. */
  yaml?: boolean;
  /** The folders the servers keep their statement logs in (`statementLogsFolder`). */
  statementLogsIn?: readonly string[];
}

const isSqlFile = (doc: DocumentPlace) => doc.scheme === "file" && doc.file.endsWith(".sql");
const isYamlFile = (doc: DocumentPlace) => doc.scheme === "file" && (doc.file.endsWith(".yml") || doc.file.endsWith(".yaml"));

/** By workspace folder, then by path. */
export function inWindowOrder(projects: readonly ProjectPlace[]): ProjectPlace[] {
  return [...projects].sort((a, b) => a.folderIndex - b.folderIndex || (a.projectDir < b.projectDir ? -1 : a.projectDir > b.projectDir ? 1 : 0));
}

/** The project that gets every loose `.sql` file of a folder: the only project under it. */
function looseOwner(folder: string, projects: readonly ProjectPlace[]): string | undefined {
  const under = projects.filter((p) => p.projectDir === folder || isInside(p.projectDir, folder));
  return under.length === 1 ? under[0].projectDir : undefined;
}

function segmentsOf(dir: string): string[] {
  return dir.split(path.sep).filter((segment) => segment !== "");
}

/** How many leading folders two paths share. */
function sharedDepth(a: string[], b: string[]): number {
  let depth = 0;
  while (depth < a.length && depth < b.length && a[depth] === b[depth]) depth++;
  return depth;
}

/** The project a loose file shares the longest path with; of equals, the first in window order. */
function nearestProject(file: string, projects: readonly ProjectPlace[]): ProjectPlace | undefined {
  const here = segmentsOf(path.dirname(file));
  let nearest: ProjectPlace | undefined;
  let nearestDepth = -1;
  for (const project of inWindowOrder(projects)) {
    const depth = sharedDepth(here, segmentsOf(project.projectDir));
    if (depth > nearestDepth) {
      nearest = project;
      nearestDepth = depth;
    }
  }
  return nearest;
}

/** The one project server a document goes to, or none. */
export function routeOf(doc: DocumentPlace, projects: readonly ProjectPlace[], rules: RouteRules = {}): Route | undefined {
  if (doc.scheme === "untitled") {
    const first = inWindowOrder(projects)[0];
    return first && SCRATCH_LANGUAGES.includes(doc.languageId) ? { projectDir: first.projectDir, scratch: true } : undefined;
  }
  const sql = isSqlFile(doc);
  if (!sql && !((rules.yaml ?? PROJECT_YAML_TO_SERVER) && isYamlFile(doc))) return undefined;
  let deepest: ProjectPlace | undefined;
  for (const p of projects) {
    if (isInside(doc.file, p.projectDir) && (!deepest || p.projectDir.length > deepest.projectDir.length)) deepest = p;
  }
  if (deepest) return { projectDir: deepest.projectDir, scratch: false };
  // YAML outside every project is no one's.
  if (!sql || isStatementLog(doc.file, rules.statementLogsIn ?? [])) return undefined;
  const nearest = nearestProject(doc.file, projects);
  return nearest ? { projectDir: nearest.projectDir, scratch: true } : undefined;
}

/** A project, or a folder with one in it or around it. */
const holdsOrIsInProject = (dir: string, projects: readonly ProjectPlace[]) =>
  projects.some((p) => p.projectDir === dir || isInside(p.projectDir, dir) || isInside(dir, p.projectDir));

/**
 * The folders whose sub-folders the selectors list: each workspace folder, and each folder on the way from one down to a
 * project. A file below such a folder, outside the projects, is a loose file the selectors know before it is opened.
 */
export function regionFolders(projects: readonly ProjectPlace[], folders: readonly string[]): string[] {
  const found = new Set<string>();
  for (const folder of folders) {
    if (projects.some((p) => p.projectDir === folder || isInside(folder, p.projectDir))) continue;
    found.add(folder);
    for (const project of projects) {
      for (let dir = path.dirname(project.projectDir); isInside(dir, folder); dir = path.dirname(dir)) {
        if (!projects.some((p) => p.projectDir === dir || isInside(dir, p.projectDir))) found.add(dir);
      }
    }
  }
  return [...found].sort();
}

/**
 * The document selector of a project's server: what `routeOf` sends it. A project inside another
 * project is the exception: both get its files, as a glob cannot leave out a folder.
 *
 * A glob cannot say "nearest" either. Of the loose files, a folder with one project gives them whole; in the folders
 * of `regionFolders` each sub-folder that holds no project, and the folder's own files, go to the project `routeOf`
 * names, as `listDirs` finds them on disk; and the folders `looseDirs` names, where loose files were opened, make up
 * for a folder that was not there when the selectors were built.
 */
export function syncFilters(
  projectDir: string,
  projects: readonly ProjectPlace[],
  folders: readonly string[],
  yaml = PROJECT_YAML_TO_SERVER,
  looseDirs: readonly string[] = [],
  listDirs: (dir: string) => readonly string[] = () => [],
): SyncFilter[] {
  const filters: SyncFilter[] = [{ scheme: "file", under: projectDir, files: "sql" }];
  if (yaml) filters.push({ scheme: "file", under: projectDir, files: "yaml" });
  for (const folder of folders.filter((f) => looseOwner(f, projects) === projectDir)) filters.push({ scheme: "file", under: folder, files: "sql" });
  const mine = (directory: string) => {
    const route = routeOf({ scheme: "file", file: path.join(directory, "x.sql"), languageId: "sql" }, projects, { yaml });
    return route?.scratch === true && route.projectDir === projectDir;
  };
  const given = (directory: string) => filters.some((f) => filterMatches(f, { scheme: "file", file: path.join(directory, "x.sql"), languageId: "sql" }));
  const add = (filter: SyncFilter & { scheme: "file" }) => {
    if (!given(filter.under)) filters.push(filter);
  };
  for (const dir of regionFolders(projects, folders)) {
    if (mine(dir)) add({ scheme: "file", under: dir, files: "sqlDirectly" });
    for (const sub of listDirs(dir)) if (!holdsOrIsInProject(sub, projects) && mine(sub)) add({ scheme: "file", under: sub, files: "sql" });
  }
  for (const directory of [...new Set(looseDirs)].sort()) {
    if (mine(directory)) add({ scheme: "file", under: directory, files: "sqlDirectly" });
  }
  if (inWindowOrder(projects)[0]?.projectDir === projectDir) {
    for (const language of SCRATCH_LANGUAGES) filters.push({ scheme: "untitled", language });
  }
  return filters;
}

/** As VS Code matches a filter of `syncFilters` (a `<under>/**\/*.sql`, `*.{yml,yaml}` or `<directory>/*.sql` pattern, or scheme and language). */
export function filterMatches(filter: SyncFilter, doc: DocumentPlace): boolean {
  if (filter.scheme === "untitled") return doc.scheme === "untitled" && doc.languageId === filter.language;
  if (!(filter.files === "yaml" ? isYamlFile(doc) : isSqlFile(doc))) return false;
  return filter.files === "sqlDirectly" ? path.dirname(doc.file) === filter.under : isInside(doc.file, filter.under);
}

/** The status bar tooltip's line while a scratch file is in front. */
export function scratchLine(projectName: string): string {
  return `Scratch SQL: names come from the project ${projectName}.`;
}
