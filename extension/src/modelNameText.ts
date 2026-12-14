// Copy Model Name's words, and the name a file has while the project is not read yet.
// No `vscode` import: unit-tested.

export const NOT_A_NODE = "dbt S2: Copy Model Name works on a model, snapshot or seed of the project.";

/** The status bar's line once the name is on the clipboard. */
export function copied(name: string): string {
  return `$(check) Copied ${name}`;
}

/**
 * The name dbt gives a file by default: its name without the folders and the last extension.
 * `undefined` for a file that is no `.sql` or `.csv`, or that has only an extension.
 */
export function stemOf(fsPath: string): string | undefined {
  const base = fsPath.split(/[\\/]/).pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0) return undefined;
  const extension = base.slice(dot + 1).toLowerCase();
  return extension === "sql" || extension === "csv" ? base.slice(0, dot) : undefined;
}
