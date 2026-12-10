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

/** The statement log (`<cache>/dbt-s2/projects/<project>/live/statements.sql`) is dbt S2's own output, no one's SQL to run. */
const STATEMENT_LOG = /[\\/]dbt-s2[\\/]projects[\\/][^\\/]+[\\/]live[\\/]statements\.sql$/;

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
export function routeOf(doc: DocumentPlace, projects: readonly ProjectPlace[], yaml = PROJECT_YAML_TO_SERVER): Route | undefined {
  if (doc.scheme === "untitled") {
    const first = inWindowOrder(projects)[0];
    return first && SCRATCH_LANGUAGES.includes(doc.languageId) ? { projectDir: first.projectDir, scratch: true } : undefined;
  }
  const sql = isSqlFile(doc);
  if (!sql && !(yaml && isYamlFile(doc))) return undefined;
  if (STATEMENT_LOG.test(doc.file)) return undefined;
  let deepest: ProjectPlace | undefined;
  for (const p of projects) {
    if (isInside(doc.file, p.projectDir) && (!deepest || p.projectDir.length > deepest.projectDir.length)) deepest = p;
  }
  if (deepest) return { projectDir: deepest.projectDir, scratch: false };
  // YAML outside every project is no one's.
  if (!sql) return undefined;
  const nearest = nearestProject(doc.file, projects);
  return nearest ? { projectDir: nearest.projectDir, scratch: true } : undefined;
}

/**
 * The document selector of a project's server: what `routeOf` sends it. A project inside another
 * project is the exception: both get its files, as a glob cannot leave out a folder.
 *
 * A glob cannot say "nearest" either. Of the loose files, a folder with one project gives them whole;
 * the others come by the folders `looseDirs` names, where the loose files that were opened live.
 */
export function syncFilters(
  projectDir: string,
  projects: readonly ProjectPlace[],
  folders: readonly string[],
  yaml = PROJECT_YAML_TO_SERVER,
  looseDirs: readonly string[] = [],
): SyncFilter[] {
  const filters: SyncFilter[] = [{ scheme: "file", under: projectDir, files: "sql" }];
  if (yaml) filters.push({ scheme: "file", under: projectDir, files: "yaml" });
  const wholeFolders = folders.filter((folder) => looseOwner(folder, projects) === projectDir);
  for (const folder of wholeFolders) filters.push({ scheme: "file", under: folder, files: "sql" });
  const given = (directory: string) => [projectDir, ...wholeFolders].some((under) => directory === under || isInside(directory, under));
  for (const directory of [...new Set(looseDirs)].sort()) {
    const route = routeOf({ scheme: "file", file: path.join(directory, "x.sql"), languageId: "sql" }, projects, yaml);
    if (route?.scratch && route.projectDir === projectDir && !given(directory)) filters.push({ scheme: "file", under: directory, files: "sqlDirectly" });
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
