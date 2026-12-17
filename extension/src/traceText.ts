// The trace under the Trace Column row: its rows in words, and the ids that keep them in place. No `vscode` import: unit-tested.

import type { ColumnAt } from "./generated/ColumnAt";
import type { ColumnRef } from "./generated/ColumnRef";
import type { TraceDirection } from "./generated/TraceDirection";
import type { TraceItem } from "./generated/TraceItem";
import type { TraceLevel } from "./generated/TraceLevel";
import { isRowUse, labelWords } from "./words";

/** What the row below Trace Column says while nothing is traced. */
export const TRACE_WELCOME = "Put the cursor on a column in a model to see where it comes from and what it feeds.";
/** What it says when Trace Column was run with the cursor off a column. */
export const TRACE_NO_COLUMN = "Put the cursor on a column name in a model, then run Trace Column again.";
export const TRACE_STALE = "Older than your last save";
export const TRACE_STALE_TOOLTIP = "This refreshes after the project is read again.";

/** How a message row is coloured: `muted` for a hint, `warning` and `error` for what went wrong. */
export type Tone = "plain" | "muted" | "warning" | "error";

/** A row of the trace. Its `id` is built from the path to it, so that the same column on two paths is two rows. */
export type TraceNode =
  | { kind: "group"; id: string; direction: TraceDirection; columns: ColumnRef[]; parent: undefined }
  | { kind: "item"; id: string; direction: TraceDirection; item: TraceItem; parent: TraceNode }
  | { kind: "message"; id: string; text: string; tooltip: string | undefined; icon: string; tone: Tone; parent: TraceNode | undefined };

/** What one more level of the trace needs: the columns a step is built from, which are known, or the server's answer. */
export type Ask = { kind: "columns"; columns: ColumnRef[] } | { kind: "level"; column: ColumnRef; direction: TraceDirection };

export const columnName = (column: ColumnRef) => `${column.display}.${column.column}`;

/** What the Trace Column row says while a trace is held. */
export function traceDescription(at: ColumnAt): string {
  // The column first: a narrow side bar cuts the end off, and the column is what the user looks for.
  return at.kind === "step" ? `${at.name}, inside this model` : `${at.columns[0].column} · ${at.columns[0].display}`;
}

/** Whether two lookups are one trace: the same word, naming the same columns. */
export function sameTrace(a: ColumnAt, b: ColumnAt): boolean {
  return a.name === b.name && a.columns.map(columnName).join() === b.columns.map(columnName).join();
}

function message(id: string, text: string, parent: TraceNode | undefined, look: { icon: string; tone: Tone; tooltip?: string }): TraceNode {
  return { kind: "message", id, text, tooltip: look.tooltip, icon: look.icon, tone: look.tone, parent };
}

/** The hint shown while nothing is traced. */
export const welcomeNode = (base: string): TraceNode => message(`${base}/welcome`, TRACE_WELCOME, undefined, { icon: "info", tone: "muted", tooltip: TRACE_WELCOME });

/** A sentence in place of a trace: why there is none. */
export const noteNode = (base: string, text: string): TraceNode => message(`${base}/note`, text, undefined, { icon: "info", tone: "plain", tooltip: text });

/** The rows right below Trace Column: what comes from and what feeds, with a note first when the answer is older than the last save. */
export function rootNodes(base: string, at: ColumnAt): TraceNode[] {
  const group = (direction: TraceDirection, id: string): TraceNode => ({ kind: "group", id: `${base}/${id}`, direction, columns: at.columns, parent: undefined });
  const nodes = [group("upstream", "up")];
  // A step inside a model feeds nothing outside it.
  if (at.kind !== "step") nodes.push(group("downstream", "down"));
  if (at.stale) nodes.unshift(message(`${base}/stale`, TRACE_STALE, undefined, { icon: "history", tone: "plain", tooltip: TRACE_STALE_TOOLTIP }));
  return nodes;
}

/** The column a row of the trace stands for, to trace one level further. */
function columnOf(item: TraceItem): ColumnRef | undefined {
  return item.column === null ? undefined : { node: item.node, display: item.model, column: item.column };
}

/** What a row needs to open: nothing for a message or a row use, the columns of a step, or one level from the server. */
export function askFor(node: TraceNode): Ask | undefined {
  if (node.kind === "message") return undefined;
  if (node.kind === "item") {
    const column = columnOf(node.item);
    return column && { kind: "level", column, direction: node.direction };
  }
  if (node.direction === "upstream" && node.columns.length > 1) return { kind: "columns", columns: node.columns };
  return { kind: "level", column: node.columns[0], direction: node.direction };
}

/** The model columns a step inside the model is built from, each to be traced on. */
export function columnNodes(parent: TraceNode, columns: readonly ColumnRef[]): TraceNode[] {
  return columns.map((column, index) => ({
    kind: "item",
    id: `${parent.id}/${index}`,
    direction: "upstream",
    parent,
    item: { node: column.node, model: column.display, column: column.column, layer: null, how: "", note: null, location: null, expandable: true },
  }));
}

/** One level of the server's answer, with a line that says why when it is empty or cut short. */
export function levelNodes(parent: TraceNode, direction: TraceDirection, level: TraceLevel): TraceNode[] {
  const nodes: TraceNode[] = level.items.map((item, index) => ({ kind: "item", id: `${parent.id}/${index}`, direction, item, parent }));
  if (level.gap) nodes.push(message(`${parent.id}/note`, level.gap, parent, { icon: "warning", tone: "warning", tooltip: level.gap }));
  else if (nodes.length === 0) {
    const text = direction === "upstream" ? "Nothing further upstream" : "Not used by any other model";
    nodes.push(message(`${parent.id}/note`, text, parent, { icon: "circle-slash", tone: "plain" }));
  }
  return nodes;
}

/** In place of a level the server could not give. */
export const failedNode = (parent: TraceNode, text: string): TraceNode => message(`${parent.id}/error`, text, parent, { icon: "error", tone: "error" });

/** What an item of the trace looks like: its words, its icon and its tooltip as Markdown. */
export interface ItemLook {
  label: string;
  description: string;
  icon: string;
  /** The icon is a warning, which is coloured. */
  warns: boolean;
  tooltip: string;
  /** What a screen reader reads. */
  speech: string;
  opens: boolean;
}

export function itemLook(item: TraceItem): ItemLook {
  const rowUse = item.column === null || isRowUse(item.how);
  const words = item.how ? labelWords(item.how) : "";
  const label = item.column ?? item.model;
  const details = [item.column === null ? "" : item.model, words, item.note ?? ""].filter((part) => part !== "");
  let tooltip = item.column === null ? `**${item.model}**` : `**${item.model}.${item.column}**`;
  if (words) tooltip += ` · ${words}`;
  if (item.layer) tooltip += `\n\nIn ${item.layer}`;
  if (item.column === null) tooltip += `\n\n${item.model} uses this column to choose or combine its rows (${words || "filter or join"}).`;
  if (item.note) tooltip += `\n\n$(warning) ${item.note}`;
  return {
    label,
    description: details.join(" · "),
    icon: item.note ? "warning" : rowUse ? "filter" : "symbol-field",
    warns: Boolean(item.note),
    tooltip,
    speech: [label, ...details].join(", "),
    opens: item.expandable && item.column !== null,
  };
}
