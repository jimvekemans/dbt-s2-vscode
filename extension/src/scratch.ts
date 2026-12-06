// Which project server gets an open SQL document, scratch SQL included. No `vscode` import: unit-tested.

import * as path from "node:path";

/** The project's YAML goes to its server (completion and hover), once the server reads it as YAML. */
export const PROJECT_YAML_TO_SERVER = false;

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

/** What a server's document selector holds: `.sql` or YAML files under a folder, or untitled documents of a language. */
export type SyncFilter = { scheme: "file"; under: string; files: "sql" | "yaml" } | { scheme: "untitled"; language: string };

export interface Route {
  projectDir: string;
  /** SQL that is no file of a dbt project; its names come from this project. */
  scratch: boolean;
}

function isInside(file: string, dir: string): boolean {
  const relative = path.relative(dir, file);
  return relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
}

const isSqlFile = (doc: DocumentPlace) => doc.scheme === "file" && doc.file.endsWith(".sql");
const isYamlFile = (doc: DocumentPlace) => doc.scheme === "file" && (doc.file.endsWith(".yml") || doc.file.endsWith(".yaml"));

/** By workspace folder, then by path. */
export function inWindowOrder(projects: readonly ProjectPlace[]): ProjectPlace[] {
  return [...projects].sort((a, b) => a.folderIndex - b.folderIndex || (a.projectDir < b.projectDir ? -1 : a.projectDir > b.projectDir ? 1 : 0));
}

/** The project that gets the loose `.sql` files of a folder: the only project under it. */
function looseOwner(folder: string, projects: readonly ProjectPlace[]): string | undefined {
  const under = projects.filter((p) => p.projectDir === folder || isInside(p.projectDir, folder));
  return under.length === 1 ? under[0].projectDir : undefined;
}

/** The one project server a document goes to, or none. */
export function routeOf(
  doc: DocumentPlace,
  projects: readonly ProjectPlace[],
  folders: readonly string[],
  yaml = PROJECT_YAML_TO_SERVER,
): Route | undefined {
  if (doc.scheme === "untitled") {
    const first = inWindowOrder(projects)[0];
    return first && SCRATCH_LANGUAGES.includes(doc.languageId) ? { projectDir: first.projectDir, scratch: true } : undefined;
  }
  const sql = isSqlFile(doc);
  if (!sql && !(yaml && isYamlFile(doc))) return undefined;
  let deepest: ProjectPlace | undefined;
  for (const p of projects) {
    if (isInside(doc.file, p.projectDir) && (!deepest || p.projectDir.length > deepest.projectDir.length)) deepest = p;
  }
  if (deepest) return { projectDir: deepest.projectDir, scratch: false };
  // YAML outside every project is no one's.
  if (!sql) return undefined;
  // Nested workspace folders agree: a folder holding the owner of an inner one holds no other project.
  const owners = new Set(folders.filter((f) => isInside(doc.file, f)).map((f) => looseOwner(f, projects)));
  owners.delete(undefined);
  const [owner] = owners;
  return owners.size === 1 && owner ? { projectDir: owner, scratch: true } : undefined;
}

/**
 * The document selector of a project's server: what `routeOf` sends it. A project inside another
 * project is the exception: both get its files, as a glob cannot leave out a folder.
 */
export function syncFilters(
  projectDir: string,
  projects: readonly ProjectPlace[],
  folders: readonly string[],
  yaml = PROJECT_YAML_TO_SERVER,
): SyncFilter[] {
  const filters: SyncFilter[] = [{ scheme: "file", under: projectDir, files: "sql" }];
  if (yaml) filters.push({ scheme: "file", under: projectDir, files: "yaml" });
  for (const folder of folders) {
    if (looseOwner(folder, projects) === projectDir) filters.push({ scheme: "file", under: folder, files: "sql" });
  }
  if (inWindowOrder(projects)[0]?.projectDir === projectDir) {
    for (const language of SCRATCH_LANGUAGES) filters.push({ scheme: "untitled", language });
  }
  return filters;
}

/** As VS Code matches a filter of `syncFilters` (a `<under>/**\/*.sql` or `*.{yml,yaml}` pattern, or scheme and language). */
export function filterMatches(filter: SyncFilter, doc: DocumentPlace): boolean {
  if (filter.scheme === "untitled") return doc.scheme === "untitled" && doc.languageId === filter.language;
  return (filter.files === "sql" ? isSqlFile(doc) : isYamlFile(doc)) && isInside(doc.file, filter.under);
}

/** The status bar tooltip's line while a scratch file is in front. */
export function scratchLine(projectName: string): string {
  return `Scratch SQL: names come from the project ${projectName}.`;
}
