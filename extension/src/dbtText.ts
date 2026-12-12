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

/** The commands of the Modified tab (`modifiedBuild` ... `modifiedClone`): their state mode and folder are not kept, so they are not run again. */
export function isModifiedKind(kind: DbtCommandKind): boolean {
  return kind.startsWith("modified");
}

/** What Show Runs offers for a run: Run Again only where the command can be composed again. */
export function runActions(kind: DbtCommandKind): string[] {
  return isModifiedKind(kind) ? [SHOW_PROBLEMS] : [RUN_AGAIN, SHOW_PROBLEMS];
}

/** Runs the steps in order, and stops after the first that does not exit 0 (a clone that failed leaves nothing to run on). Gives the exit codes of the steps that ran. */
export async function runSteps<Step>(steps: readonly Step[], run: (step: Step) => Promise<number>): Promise<number[]> {
  const codes: number[] = [];
  for (const step of steps) {
    const code = await run(step);
    codes.push(code);
    if (code !== 0) break;
  }
  return codes;
}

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

/** The value of the last `--target` or `-t`: apart, with `=`, or right after `-t`. As the server reads it. */
export function readTargetFlag(args: readonly string[]): string | undefined {
  let found: string | undefined;
  for (const [index, arg] of args.entries()) {
    if (arg === "--target" || arg === "-t") found = args[index + 1];
    else if (arg.startsWith("--target=")) found = arg.slice("--target=".length);
    else if (arg.startsWith("-t") && !arg.startsWith("--")) found = arg.slice(arg.startsWith("-t=") ? 3 : 2);
  }
  return found;
}

/** What `inspect()` gives of `dbtS2.dbt.buildArgs`. */
export interface InspectedBuildArgs {
  globalValue?: unknown;
  workspaceValue?: unknown;
  workspaceFolderValue?: unknown;
}

function targetAnswerKey(folder: string, target: string): string {
  return JSON.stringify([folder, target]);
}

/** What is remembered of a yes: one entry per workspace folder and target. */
export function withTargetAnswer(accepted: readonly string[], folder: string, target: string): string[] {
  const key = targetAnswerKey(folder, target);
  return accepted.includes(key) ? [...accepted] : [...accepted, key];
}

/**
 * The target to ask about before dbt runs in `folder`: the value that applies comes from the
 * workspace (the folder's, else the workspace's; never the user's own) and names a target nobody
 * said yes to.
 */
export function targetToConfirm(
  inspected: InspectedBuildArgs | undefined,
  accepted: readonly string[],
  folder: string,
): string | undefined {
  const value = inspected?.workspaceFolderValue !== undefined ? inspected.workspaceFolderValue : inspected?.workspaceValue;
  const target = readTargetFlag(readBuildArgs(value));
  if (target === undefined || target === "" || accepted.includes(targetAnswerKey(folder, target))) return undefined;
  return target;
}

export function targetQuestion(target: string): { message: string; button: string } {
  return {
    message: `The settings of this workspace add --target ${target} to every dbt command that dbt S2 starts. Run dbt with target ${target}?`,
    button: `Run with target ${target}`,
  };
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
