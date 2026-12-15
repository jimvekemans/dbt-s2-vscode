// Running dbt: the commands, which program runs, one run per project, the rows of
// Show Runs. No `vscode` import: unit-tested.

import type { DbtCommandKind } from "./generated/DbtCommandKind";
import type { DbtRefresh } from "./generated/DbtRefresh";
import type { DbtRunRow } from "./generated/DbtRunRow";
import type { ProjectTaskKind } from "./generated/ProjectTaskKind";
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

/** What *Build with Options…* adds to a build of the model: the models around it, and a full refresh. */
export interface BuildOptions {
  upstream: boolean;
  downstream: boolean;
  fullRefresh: boolean;
}

export type BuildOption = keyof BuildOptions;

export const BUILD_WITH_OPTIONS_COMMAND = "dbtS2.buildWithOptions";

/** The rows of its pick, in order: a label with its icon, and what dbt is told. */
export const BUILD_OPTION_ROWS: readonly { option: BuildOption; label: string; description: string; detail: string }[] = [
  { option: "upstream", label: "$(arrow-up) Upstream", description: "+model", detail: "Builds the models it reads first." },
  { option: "downstream", label: "$(arrow-down) Downstream", description: "model+", detail: "Builds the models that read it afterwards." },
  {
    option: "fullRefresh",
    label: "$(refresh) Full refresh",
    description: "--full-refresh",
    detail: "Rebuilds incremental models and seeds from scratch.",
  },
];

/** Workspace state only: the boxes ticked last time. */
export const BUILD_OPTIONS_KEY = "dbtS2.dbt.buildOptions";

/** The kept boxes; anything that is not `true` is off. */
export function readBuildOptions(value: unknown): BuildOptions {
  const kept = (typeof value === "object" && value !== null ? value : {}) as Record<string, unknown>;
  return { upstream: kept.upstream === true, downstream: kept.downstream === true, fullRefresh: kept.fullRefresh === true };
}

export function optionsOf(picked: readonly BuildOption[]): BuildOptions {
  return { upstream: picked.includes("upstream"), downstream: picked.includes("downstream"), fullRefresh: picked.includes("fullRefresh") };
}

/** The build command that the neighbours choose. */
export function buildKindOf(options: BuildOptions): DbtCommandKind {
  if (options.upstream && options.downstream) return "buildWithBoth";
  if (options.upstream) return "buildWithUpstream";
  if (options.downstream) return "buildWithDownstream";
  return "buildModel";
}

export function refreshOf(options: BuildOptions): DbtRefresh {
  return options.fullRefresh ? "full" : "normal";
}

export interface ProjectTaskEntry {
  /** The VS Code command. */
  id: string;
  task: ProjectTaskKind;
  title: string;
}

/** The commands of dbt that build nothing: no model, no build arguments, no results to read afterwards. */
export const PROJECT_TASKS: ProjectTaskEntry[] = [
  { id: "dbtS2.cleanProject", task: "cleanProject", title: "Clean Project" },
  { id: "dbtS2.generateDocs", task: "generateDocs", title: "Generate dbt Docs" },
  { id: "dbtS2.openDocs", task: "openDocs", title: "Open dbt Docs" },
  { id: "dbtS2.cleanUpWarehouse", task: "cleanUpWarehouse", title: "Clean Up Warehouse" },
];

export const CLEAN_PROJECT_BUTTON = "Clean Project";
export const CLEAN_UP_WAREHOUSE_BUTTON = "Run Cleanup";
export const CREATE_MACRO_BUTTON = "Create Macro";

/** The button of the question before a project task. */
export function taskButton(task: ProjectTaskKind): string {
  return task === "cleanUpWarehouse" ? CLEAN_UP_WAREHOUSE_BUTTON : CLEAN_PROJECT_BUTTON;
}

export const DEFAULT_GRACE_DAYS = 7;
export const MOST_GRACE_DAYS = 3650;

/** `dbtS2.cleanup.graceDays`: a whole number of days from 0 to ten years; anything else is the default. */
export function readGraceDays(value: unknown): number {
  const usable = typeof value === "number" && Number.isInteger(value) && value >= 0;
  return usable ? Math.min(value, MOST_GRACE_DAYS) : DEFAULT_GRACE_DAYS;
}

/** `dbtS2.cleanup.macro` as the server takes it: empty is the default macro, and the server says what it refuses. */
export function readCleanupMacro(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() !== "" ? value.trim() : undefined;
}

/** After a cleanup that ended well: dbt S2 does not know what the macro dropped, its terminal does. */
export function cleanupEnded(macro: string): string {
  return `Clean Up Warehouse ended: the terminal shows what ${macro} dropped.`;
}

/** After the macro file was written: nothing ran yet. */
export function macroWritten(shown: string): string {
  return `dbt S2 wrote ${shown} and dropped nothing. Read it, then run Clean Up Warehouse again.`;
}

/** A file was there already, so it was opened and not written. */
export function macroAlreadyThere(shown: string): string {
  return `${shown} is already there, so dbt S2 did not write it. It is open: once it defines the macro, run Clean Up Warehouse again.`;
}
export const GENERATE_DOCS_BUTTON = "Generate dbt Docs";
export const OPEN_DOCS_BUTTON = "Open dbt Docs";
export const OPEN_ANYWAY_BUTTON = "Open It";

/** The one thing said about a clean or a docs generate: that it failed. */
export function taskFailed(title: string, exitCode: number): string {
  return `${title} failed: dbt ended with exit code ${exitCode}. Its output is in the terminal.`;
}

export function docsGenerated(project: string): string {
  return `The docs of ${project} are generated.`;
}

export function noDocsYet(project: string): string {
  return `dbt has not written the docs of ${project} into its target folder yet. Generate them first?`;
}

/** Something answers at the address before dbt S2 started a server there. */
export function addressTaken(url: string): string {
  return `Something already answers at ${url}, and dbt S2 did not start it in this window. Open it, or set another port in dbtS2.docs.port.`;
}

export function docsNotAnswering(url: string, seconds: number): string {
  return `dbt docs serve did not answer at ${url} within ${seconds} seconds. Its output is in the terminal.`;
}

export function docsServerEnded(url: string): string {
  return `dbt docs serve ended before it answered at ${url}. Its output is in the terminal.`;
}

export const DEFAULT_DOCS_PORT = 8580;

/**
 * The docs server each project folder has running in this window, with the address it was started on. That address is what
 * *Open dbt Docs* shows while the server runs: `dbtS2.docs.port` may say another port by then, and nothing listens there.
 */
export class DocsServers<Handle> {
  private readonly started = new Map<string, { handle: Handle; url: string }>();

  has(project: string): boolean {
    return this.started.has(project);
  }

  /** Where the project's server answers; undefined when none runs. */
  urlOf(project: string): string | undefined {
    return this.started.get(project)?.url;
  }

  add(project: string, handle: Handle, url: string): void {
    this.started.set(project, { handle, url });
  }

  /** The server behind `handle` has ended. */
  end(handle: Handle): void {
    for (const [project, entry] of this.started) {
      if (entry.handle === handle) this.started.delete(project);
    }
  }

  handles(): Handle[] {
    return [...this.started.values()].map((entry) => entry.handle);
  }
}

/** `dbtS2.docs.port`: a whole number a program may listen on without rights of its own; anything else is the default. */
export function readDocsPort(value: unknown): number {
  const usable = typeof value === "number" && Number.isInteger(value) && value >= 1024 && value <= 65535;
  return usable ? value : DEFAULT_DOCS_PORT;
}

/** Asks `probe` up to `tries` times, `pause` between two; true as soon as it says yes, false when `stopped` says so or the tries are used up. */
export async function waitUntil(probe: () => Promise<boolean>, wait: { tries: number; pause: () => Promise<void>; stopped: () => boolean }): Promise<boolean> {
  for (let attempt = 0; attempt < wait.tries; attempt += 1) {
    if (wait.stopped()) return false;
    if (await probe()) return true;
    await wait.pause();
  }
  return false;
}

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
