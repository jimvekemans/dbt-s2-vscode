// Running dbt: the commands, which program runs, one run per project, the rows of
// Show Runs. No `vscode` import: unit-tested.

import type { DbtCommandKind } from "./generated/DbtCommandKind";
import type { DbtRunRow } from "./generated/DbtRunRow";
import { expandPath } from "./serverPath";

export interface DbtCommandEntry {
  /** The VS Code command. */
  id: string;
  kind: DbtCommandKind;
  title: string;
}

export const DBT_COMMANDS: DbtCommandEntry[] = [
  { id: "dbtS2.buildModel", kind: "buildModel", title: "Build Model" },
  { id: "dbtS2.buildWithUpstream", kind: "buildWithUpstream", title: "Build with Upstream" },
  { id: "dbtS2.buildWithDownstream", kind: "buildWithDownstream", title: "Build with Downstream" },
  { id: "dbtS2.buildWithBoth", kind: "buildWithBoth", title: "Build with Both" },
  { id: "dbtS2.runModel", kind: "runModel", title: "Run Model" },
  { id: "dbtS2.testModel", kind: "testModel", title: "Test Model" },
  { id: "dbtS2.buildProject", kind: "buildProject", title: "Build Project" },
];

export const SHOW_RUNS_BUTTON = "Show Runs";
export const BUILD_PROJECT_BUTTON = "Build Project";
export const RUN_AGAIN = "Run Again";
export const SHOW_PROBLEMS = "Show Problems";
export const NOT_A_MODEL = "dbt S2: open a model of the project first.";

/** `dbtS2.dbt.path`: a path, expanded; a name without a `/`, for the PATH; empty: `dbt`. */
export function chooseDbtProgram(setting: string | undefined, workspaceDir: string, home: string): string {
  const trimmed = setting?.trim() ?? "";
  if (trimmed === "") return "dbt";
  const isPath = trimmed.includes("/") || trimmed === "~" || trimmed.includes("${workspaceFolder}");
  return isPath ? expandPath(trimmed, workspaceDir, home) : trimmed;
}

/** `dbtS2.dbt.buildArgs`: strings only. */
export function readBuildArgs(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((arg): arg is string => typeof arg === "string") : [];
}

/** Local `HH:MM`. */
export function timeOfDay(at: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(at.getHours())}:${two(at.getMinutes())}`;
}

/** A Ctrl+C or Terminate Task that leaves no exit code is a stop. */
export function exitCodeOf(code: number | undefined): number {
  return code ?? 130;
}

export interface RunningDbt {
  title: string;
  since: Date;
}

/** One run at a time per project: a second is refused, not queued. */
export class RunLock {
  private readonly running = new Map<string, RunningDbt>();

  /** `undefined` when the run may start; else the refusal to show. */
  claim(project: string, key: string, run: RunningDbt): string | undefined {
    const busy = this.running.get(key);
    if (busy) return alreadyRunning(project, busy);
    this.running.set(key, run);
    return undefined;
  }

  release(key: string): void {
    this.running.delete(key);
  }

  isRunning(key: string): boolean {
    return this.running.has(key);
  }
}

export function alreadyRunning(project: string, run: RunningDbt): string {
  return `dbt is already running for ${project} (${run.title}, since ${timeOfDay(run.since)}). Wait for it, or stop it in its terminal.`;
}

export interface RunPickItem {
  label: string;
  description: string;
  detail: string;
  row: DbtRunRow;
}

export function runPickItems(rows: DbtRunRow[]): RunPickItem[] {
  return rows.map((row) => ({ label: row.label, description: row.description, detail: row.detail, row }));
}
