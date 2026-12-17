// A run of a selection or a whole scratch file in the Results panel: what each statement is, and the lines that
// say so. Shared by both bundles: no `vscode` import here.

import type { PlannedStatement } from "./generated/PlannedStatement";
import type { PreviewOutcome } from "./generated/PreviewOutcome";
import type { PreviewResult } from "./generated/PreviewResult";
import type { ScratchRunEnd } from "./generated/ScratchRunEnd";
import type { ScratchRunStep } from "./generated/ScratchRunStep";
import type { TextRange } from "./generated/TextRange";
import { elapsedText, rowsWord, type ResultsView } from "./results";

/** What the strip says of a statement. */
export type EntryState = "waiting" | "running" | "rows" | "failed" | "cancelled" | "notSent" | "notRun";

/** One statement of the run, as the strip shows it. */
export interface RunEntry {
  state: EntryState;
  /** The line its first word is on, from 1. */
  line: number;
  /** Its first line, as the server cut it. */
  excerpt: string;
  /** What it returned, when it returned rows. */
  rows: number | undefined;
  /** When it was sent, while it runs. */
  startedAt: number | undefined;
}

/** What the webview shows of a run of two statements or more; the rows of the others stay with the host. */
export interface RunView {
  file: string;
  target: string;
  entries: RunEntry[];
  /** The entry the user chose; the first until then. */
  open: number;
  /** Absent while the run goes on. */
  elapsedMs: number | undefined;
  /** The result of the open entry, when it has one. */
  shown: PreviewResult | null;
}

/** The most of a statement's first line a tooltip shows is cut by the server; this is the whole tooltip. */
export function stripTooltip(entry: Pick<RunEntry, "line" | "excerpt">): string {
  return `line ${entry.line}: ${entry.excerpt}`;
}

/** The word, or the rows, after the number. */
export function stateWords(entry: Pick<RunEntry, "state" | "rows">): string {
  switch (entry.state) {
    case "rows":
      return rowsWord(entry.rows ?? 0);
    case "failed":
      return "failed";
    case "cancelled":
      return "cancelled";
    case "notSent":
      return "not sent";
    case "notRun":
      return "not run";
    case "running":
      return "running";
    case "waiting":
      return "waiting";
  }
}

/** `3 · failed`: numbered from 1. */
export function stripLabel(index: number, entry: Pick<RunEntry, "state" | "rows">): string {
  return `${index + 1} · ${stateWords(entry)}`;
}

/** What a screen reader says of an entry. */
export function stripSpoken(index: number, total: number, entry: Pick<RunEntry, "state" | "rows" | "line">): string {
  return `Statement ${index + 1} of ${total}, line ${entry.line}: ${stateWords(entry)}`;
}

/** How a statement ended, from its result. */
export function stateOf(outcome: PreviewOutcome): EntryState {
  switch (outcome) {
    case "rows":
      return "rows";
    case "notSent":
    case "tableMissing":
      return "notSent";
    case "notRun":
      return "notRun";
    case "cancelled":
      return "cancelled";
    default:
      return "failed";
  }
}

const count = (entries: readonly RunEntry[], state: EntryState) => entries.filter((entry) => entry.state === state).length;

/** The statement a run that goes on is at, from 1: the one that runs, else the one after those that ended. */
export function statementAt(entries: readonly Pick<RunEntry, "state">[]): number {
  const running = entries.findIndex((entry) => entry.state === "running");
  const finished = entries.filter((entry) => entry.state !== "waiting" && entry.state !== "running").length;
  return running >= 0 ? running + 1 : Math.min(finished + 1, entries.length);
}

/**
 * The run's header. Done: file, statements, target, how many succeeded (also when 0), then how many failed, were
 * cancelled, were not sent (the guard refused them) and were not run (the run stopped before them), each only above
 * 0, and the time. Running: the statement it is at.
 */
export function summaryLine(run: Pick<RunView, "file" | "target" | "entries" | "elapsedMs">): string {
  const { entries } = run;
  if (run.elapsedMs === undefined) return [run.file, `statement ${statementAt(entries)} of ${entries.length}`, run.target].join(" · ");
  const parts = [run.file, `${entries.length} statements`, run.target, `${count(entries, "rows")} succeeded`];
  for (const [state, word] of [["failed", "failed"], ["cancelled", "cancelled"], ["notSent", "not sent"], ["notRun", "not run"]] as const) {
    const n = count(entries, state);
    if (n > 0) parts.push(`${n} ${word}`);
  }
  parts.push(elapsedText(run.elapsedMs));
  return parts.join(" · ");
}

/** What the host keeps of a run while it goes on: every result, and which entry is open. */
export class ScratchRun {
  private readonly results = new Map<number, PreviewResult>();
  private readonly entries: RunEntry[];
  private ranges: TextRange[];
  private opened = 0;
  private elapsedMs: number | undefined;

  constructor(
    private readonly file: string,
    private readonly target: string,
    planned: readonly PlannedStatement[],
  ) {
    this.ranges = planned.map((statement) => statement.range);
    this.entries = planned.map((statement) => ({
      state: "waiting",
      line: statement.range.start.line + 1,
      excerpt: statement.excerpt,
      rows: undefined,
      startedAt: undefined,
    }));
  }

  get size(): number {
    return this.entries.length;
  }

  get ended(): boolean {
    return this.elapsedMs !== undefined;
  }

  /** The statement's place in the file, to show it in the editor; none once the file changed. */
  rangeOf(index: number): TextRange | undefined {
    return this.ranges[index];
  }

  /** The file was edited: the places of its statements no longer fit. */
  fileChanged(): void {
    this.ranges = [];
  }

  resultOf(index: number): PreviewResult | undefined {
    return this.results.get(index);
  }

  get open(): number {
    return this.opened;
  }

  /** When the statement that runs was sent; none while no statement runs. The time limit counts from it. */
  get runningSince(): number | undefined {
    return this.entries.find((entry) => entry.state === "running")?.startedAt;
  }

  /** Only the user changes it. */
  choose(index: number): void {
    if (index >= 0 && index < this.entries.length) this.opened = index;
  }

  apply(step: ScratchRunStep, now: number): void {
    if (step.kind === "running") {
      const entry = this.entries[step.index];
      if (entry) Object.assign(entry, { state: "running", startedAt: now });
    } else if (step.kind === "done") {
      const entry = this.entries[step.index];
      if (!entry) return;
      this.results.set(step.index, step.result);
      Object.assign(entry, { state: stateOf(step.result.outcome), rows: step.result.page?.rows.length, startedAt: undefined });
    }
  }

  end(end: ScratchRunEnd): void {
    this.elapsedMs = end.elapsedMs;
  }

  /** One statement is shown as a single result is; two or more get the strip. */
  view(now: number): ResultsView {
    const only = this.entries[0];
    if (this.entries.length === 1) {
      const result = this.results.get(0);
      if (result) return { kind: "result", result };
      return { kind: "running", what: `Running line ${only.line} of ${this.file}${this.target ? ` on ${this.target}` : ""}…`, startedAt: only.startedAt ?? now };
    }
    const shown = this.results.get(this.opened) ?? null;
    return {
      kind: "run",
      run: { file: this.file, target: this.target, entries: this.entries.map((entry) => ({ ...entry })), open: this.opened, elapsedMs: this.elapsedMs, shown },
    };
  }
}
