// How lineage labels read in the UI. Shared by the host and the webview.

const LABELS: Record<string, string> = {
  "group key": "grouped by",
  "sort key": "sorted by",
  having: "group filter",
  condition: "condition",
};

/** A server label (copied, renamed, join key, ...) as the UI shows it. */
export function labelWords(label: string): string {
  const plain = label.trim().toLowerCase().replace(/[_-]+/g, " ");
  return LABELS[plain] ?? plain;
}

/** Labels that describe how rows are chosen or combined, not where a value comes from. */
export function isRowUse(label: string): boolean {
  return ["filter", "join key", "group key", "sort key", "having", "condition"].includes(label.trim().toLowerCase());
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}
