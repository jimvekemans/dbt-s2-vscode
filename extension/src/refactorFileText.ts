// Refactor File's words that the extension writes itself; the server writes the rest.

export const SHOW_REPORT = "Show Report";

export const NOT_A_MODEL = "Refactor File works on a model of the project.";

/** The line of the preview that stands for the whole change. */
export const PREVIEW_NOTE = "This line changes nothing: the checked edits are the refactoring.";

/** `Refactor File · models/marts/orders.sql` becomes the tab's name, `dbt S2: Refactor File · orders.sql`. */
export function reportName(report: string): string {
  const first = report.split("\n", 1)[0] ?? "";
  const [what, file] = first.split(" · ");
  const base = (file ?? "").split("/").pop() ?? "";
  return base === "" ? `dbt S2: ${what || "Refactor File"}` : `dbt S2: ${what} · ${base}`;
}

/** The report *Show Report* opens with an answer that changed nothing; empty for none. */
export function reportToOffer(result: { outcome: string; report: string }): string {
  return result.report;
}
