// What a plan step reads like on a card of the diagram, and in its details. No `vscode`, no
// React: unit-tested. The words are those of `plan-diagram` in the goldens of sentences.

import type { FileLocation } from "./generated/FileLocation";
import type { PlanField } from "./generated/PlanField";
import type { PlanStep } from "./generated/PlanStep";

export type Category = "read" | "join" | "group" | "shape" | "move" | "other";

/** What a step does, by the engine's name for it. */
export const OPERATOR_WORDS: Record<string, string> = {
  Gather: "Gather rows from the leaves",
  GatherMerge: "Gather sorted rows from the leaves",
  Repartition: "Regroup rows across leaves",
  Broadcast: "Copy rows to every leaf",
  ColumnStoreScan: "Read a columnstore table",
  TableScan: "Read a table",
  IndexRangeScan: "Read a range of an index",
  IndexSeek: "Look rows up in an index",
  HashJoin: "Join rows with a hash table",
  NestedLoopJoin: "Join rows one by one",
  MergeJoin: "Join two sorted inputs",
  HashTableBuild: "Build the hash table",
  HashTableProbe: "Look rows up in the hash table",
  HashGroupBy: "Group rows with a hash table",
  StreamingGroupBy: "Group rows that arrive sorted",
  ShuffleGroupBy: "Group rows (shuffle group by)",
  Aggregate: "Aggregate rows",
  Distinct: "Remove duplicate rows",
  Project: "Choose and compute columns",
  Filter: "Keep the rows that match",
  Sort: "Sort rows",
  TopSort: "Sort rows and keep the first",
  Top: "Keep the first rows",
  Limit: "Keep the first rows",
  Window: "Compute window functions",
  UnionAll: "Stack results",
  Union: "Combine results without duplicates",
};

/** The diagram's other sentences; `{model}`, `{n}` and `{file}` are filled in by `fillText`. */
export const PLAN_TEXT = {
  title: "Query Plan · {model}",
  none: "Choose Explain above a model or a scratch SQL statement to see SingleStore's plan here.",
  explaining: "Explaining…",
  profiling: "Profiling…",
  moves: "{n} steps move rows between leaves",
  "moves-one": "1 step moves rows between leaves",
  profile: "Profile…",
  "profile-hint": "Run the whole statement and show what each step did",
  raw: "Open raw plan",
  details: "Details of the step",
  close: "Close details",
  "open-model": "Open {file}",
  "all-values": "Every value SingleStore gave for this step",
  "legend-read": "Reads tables",
  "legend-join": "Joins",
  "legend-group": "Groups",
  "legend-shape": "Shapes rows",
  "legend-move": "Moves rows between leaves",
  diagram: "Query plan",
  help: "The up, down, left and right keys move between steps: up to the step it feeds, down to a step that feeds it, left and right along a row. Enter shows the step's details.",
} as const;

export const MOVES_BANNER = "Moves rows between leaves";
const RESULT_TITLE = "Read an intermediate result";

export function fillText(template: string, values: Record<string, string | number>): string {
  return template.replace(/\{(\w+)\}/g, (whole, name: string) => (name in values ? String(values[name]) : whole));
}

/** How many steps move rows between leaves, in the words of the diagram. */
export function describeMoves(count: number): string {
  return count === 1 ? PLAN_TEXT["moves-one"] : fillText(PLAN_TEXT.moves, { n: count });
}

export interface StepAt {
  /** Child indexes from a root: `[0, 1]`. */
  path: number[];
  key: string;
  depth: number;
  step: PlanStep;
}

export const stepKey = (path: readonly number[]): string => path.join(".");

/** Every step, parents before their children, as the plan lists them. */
export function gatherSteps(steps: readonly PlanStep[]): StepAt[] {
  const found: StepAt[] = [];
  const visit = (step: PlanStep, path: number[]) => {
    found.push({ path, key: stepKey(path), depth: path.length - 1, step });
    step.children.forEach((child, index) => visit(child, [...path, index]));
  };
  steps.forEach((step, index) => visit(step, [index]));
  return found;
}

const MOVING = new Set(["Gather", "GatherMerge", "Repartition", "Broadcast"]);
const SHAPING = new Set(["Project", "Filter", "Sort", "TopSort", "Top", "Limit", "Window", "UnionAll", "Union"]);

export function categoryOf(operator: string): Category {
  if (MOVING.has(operator)) return "move";
  if (operator.endsWith("Scan") || operator === "IndexSeek") return "read";
  if (operator.endsWith("Join") || operator.startsWith("HashTable")) return "join";
  if (operator.endsWith("GroupBy") || operator === "Aggregate" || operator === "Distinct") return "group";
  return SHAPING.has(operator) ? "shape" : "other";
}

/** `QuantumFold` reads as `Quantum fold`. */
export function operatorWords(operator: string): string {
  const listed = OPERATOR_WORDS[operator];
  if (listed) return listed;
  const [first, ...rest] = operator.replace(/([a-z0-9])([A-Z])/g, "$1 $2").split(" ");
  return [first, ...rest.map((word) => word.toLowerCase())].join(" ");
}

/** 0 to 1, by step key: each step's own time over every step's time. None without time. */
export function timeShares(steps: readonly PlanStep[]): Map<string, number> {
  const timed = gatherSteps(steps).filter((at) => at.step.actualMillis !== null);
  const total = timed.reduce((sum, at) => sum + (at.step.actualMillis ?? 0), 0);
  if (total <= 0) return new Map();
  return new Map(timed.map((at) => [at.key, (at.step.actualMillis ?? 0) / total]));
}

/** What a step's rows are: counted, else the engine's estimate. */
const rowsOf = (step: PlanStep): number | null => step.actualRows ?? estimateOf(step);

/** 0 to 1, by step key, on a scale of digits: a link draws as heavy as the rows it carries. */
export function rowWeights(steps: readonly PlanStep[]): Map<string, number> {
  const counted = gatherSteps(steps).flatMap((at) => (rowsOf(at.step) === null ? [] : [{ key: at.key, rows: rowsOf(at.step)! }]));
  const most = Math.max(0, ...counted.map((each) => each.rows));
  if (most <= 0) return new Map();
  return new Map(counted.map((each) => [each.key, Math.log1p(each.rows) / Math.log1p(most)]));
}

const grouped = (n: number) => n.toLocaleString("en-US");
const rowsWord = (n: number) => `${grouped(n)} ${n === 1 ? "row" : "rows"}`;

/** `999.7 KB`: thousands, as the engine counts them. */
export function formatBytes(bytes: number): string {
  if (bytes < 1000) return `${grouped(bytes)} ${bytes === 1 ? "byte" : "bytes"}`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1000;
  let unit = 0;
  while (Number(value.toFixed(1)) >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

const percentOf = (share: number): string => {
  const percent = Math.round(share * 100);
  return percent < 1 ? "less than 1%" : `${percent}%`;
};

const tableName = (step: PlanStep): string | null => {
  const table = step.table;
  if (!table) return null;
  return table.database ? `${table.database}.${table.table}` : table.table;
};

const fieldOf = (step: PlanStep, name: string): string | null => step.fields.find((field) => field.name === name)?.value ?? null;

/** The rows the engine thinks a step produces; a scan of a table has its size to go by. */
const estimateOf = (step: PlanStep): number | null => step.estimatedRows ?? step.table?.estimatedRows ?? null;

function titleOf(step: PlanStep): string {
  return step.operator === "TableScan" && !step.table ? RESULT_TITLE : operatorWords(step.operator);
}

export interface Card {
  title: string;
  engine: string;
  category: Category;
  /** Rows travel between leaves here. */
  moves: boolean;
  table: string | null;
  alias: string | null;
  detail: string | null;
  join: string | null;
  rows: string | null;
  estimate: string | null;
  time: { text: string; share: number } | null;
  sent: string | null;
  banner: string | null;
}

/** `share`: this step's part of every step's time, when the plan has times. */
export function describeCard(step: PlanStep, share: number | null): Card {
  const category = categoryOf(step.operator);
  const estimated = estimateOf(step);
  const counted = step.actualRows !== null;
  const alias = step.table?.alias && step.table.alias !== step.table.table ? step.table.alias : null;
  const kind = fieldOf(step, "type");
  const portion = share ?? 0;
  return {
    title: titleOf(step),
    engine: step.operator,
    category,
    moves: category === "move",
    table: tableName(step),
    alias,
    detail: step.table ? null : step.detail,
    join: kind && step.operator.endsWith("Join") ? `${kind} join` : null,
    rows: step.actualRows === null ? null : rowsWord(step.actualRows),
    estimate: estimated === null ? null : counted ? `estimated ${grouped(estimated)}` : `${rowsWord(estimated)} (estimated)`,
    time:
      step.actualMillis === null
        ? null
        : { text: `${grouped(step.actualMillis)} ms${portion > 0 ? ` · ${percentOf(portion)} of the time` : ""}`, share: portion },
    sent: category === "move" && step.networkBytes ? `${formatBytes(step.networkBytes)} sent over the network` : null,
    banner: step.flag ? MOVES_BANNER : null,
  };
}

export interface Details {
  title: string;
  engine: string;
  category: Category;
  /** The sentence of a flagged step. */
  finding: string | null;
  facts: { label: string; value: string }[];
  /** Every value the engine gave, as it named them. */
  fields: PlanField[];
  location: FileLocation | null;
}

export function describeDetails(step: PlanStep, share: number | null): Details {
  const facts: { label: string; value: string }[] = [];
  const add = (label: string, value: string | null) => value !== null && facts.push({ label, value });
  const name = tableName(step);
  add("Table", name && step.table?.alias && step.table.alias !== step.table.table ? `${name} AS ${step.table.alias}` : name);
  add("Rows in the table (estimated)", step.table?.estimatedRows == null ? null : grouped(step.table.estimatedRows));
  add("Rows (estimated)", step.estimatedRows === null ? null : grouped(step.estimatedRows));
  add("Rows", step.actualRows === null ? null : grouped(step.actualRows));
  add("Time", step.actualMillis === null ? null : `${grouped(step.actualMillis)} ms`);
  add("Share of the time", share ? percentOf(share) : null);
  add("Sent over the network", step.networkBytes ? formatBytes(step.networkBytes) : null);
  add("Cost (estimated)", step.estimatedCost === null ? null : grouped(step.estimatedCost));
  return {
    title: titleOf(step),
    engine: step.operator,
    category: categoryOf(step.operator),
    finding: step.finding,
    facts,
    fields: step.fields,
    location: step.location,
  };
}
