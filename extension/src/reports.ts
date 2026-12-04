import * as path from "node:path";
// Markdown shown in preview tabs: the coverage report, and links made openable there.

import type { CoverageSummary } from "./generated/CoverageSummary";
import type { FileLocation } from "./generated/FileLocation";
import type { GapItem } from "./generated/GapItem";
import { plural } from "./words";

/** Project-relative links (`models/a.sql#L12`) become absolute file links, which the preview can open. */
/**
 * Project-relative and `file:` links, rewritten relative to `fromDir` (where the
 * report file is), keeping `#L<line>`: the only form the Markdown preview both
 * renders and opens.
 */
export function openableLinks(markdown: string, projectDir: string, fromDir: string): string {
  return markdown.replace(/\]\(([^)\s]+)\)/g, (whole, target: string) => {
    const [address, fragment] = target.split("#", 2);
    let file: string;
    if (address.startsWith("file://")) file = decodeURI(address.slice("file://".length));
    else if (/^[a-z][a-z0-9+.-]*:/i.test(target) || target.startsWith("#") || target.startsWith("/")) return whole;
    else file = path.join(projectDir, decodeURI(address));
    const relative = path.relative(fromDir, file).split(path.sep).join("/");
    return `](${encodeURI(relative)}${fragment ? `#${fragment}` : ""})`;
  });
}

function cell(text: string): string {
  return text.replace(/\|/g, "\\|").replace(/\n+/g, " ");
}

function link(text: string, location: FileLocation | null): string {
  if (!location) return cell(text);
  return `[${cell(text)}](${location.uri}#L${location.range.start.line + 1})`;
}

function percent(share: number): string {
  return `${(Math.floor(share * 1000) / 10).toFixed(1)}%`;
}

function gapTable(items: GapItem[], withColumn: boolean): string[] {
  const head = withColumn ? ["| Model | Column | Why | What to do |", "|---|---|---|---|"] : ["| Model | Why | What to do |", "|---|---|---|"];
  const rows = items.map((item) =>
    withColumn
      ? `| ${link(item.display, item.location)} | \`${cell(item.column ?? "")}\` | ${cell(item.reason)} | ${cell(item.fix)} |`
      : `| ${link(item.display, item.location)} | ${cell(item.reason)} | ${cell(item.fix)} |`,
  );
  return [...head, ...rows];
}

export function coverageMarkdown(projectName: string, summary: CoverageSummary): string {
  const out: string[] = [];
  out.push(`# Lineage coverage: ${projectName}`, "");
  if (summary.stale) out.push("> Some results are older than your last save; they refresh once the project has been read again.", "");
  out.push(
    `**${percent(summary.tracedShare)} of columns traced** across ${plural(summary.models, "model")} ` +
      `(${summary.compiled.toLocaleString("en-US")} compiled, ${summary.traced.toLocaleString("en-US")} traced).`,
    "",
    "| Columns | Count |",
    "|---|---:|",
    `| Traced with certainty | ${summary.certainColumns.toLocaleString("en-US")} |`,
    `| Traced, more than one possible origin | ${summary.uncertainColumns.toLocaleString("en-US")} |`,
    `| Not traced | ${summary.untracedColumns.toLocaleString("en-US")} |`,
    `| **All columns** | **${summary.columns.toLocaleString("en-US")}** |`,
    "",
  );
  if (summary.modelsNotCompiled.length > 0) {
    out.push(`## Models without lineage (${summary.modelsNotCompiled.length})`, "", ...gapTable(summary.modelsNotCompiled, false), "");
  }
  if (summary.partialSources.length > 0) {
    out.push(
      `## Sources missing column declarations (${summary.partialSources.length})`,
      "",
      "Models read columns these sources do not declare. Declare them in the source YAML, or sync them from the warehouse.",
      "",
      "| Source | Undeclared columns | Read by |",
      "|---|---|---|",
      ...summary.partialSources.map(
        (s) =>
          `| ${link(s.source, s.location)} | ${cell(s.missingColumns.map((c) => `\`${c}\``).join(", "))} | ${cell(s.readBy.join(", "))} |`,
      ),
      "",
    );
  }
  if (summary.untraced.length > 0) {
    const more = summary.untracedColumns > summary.untraced.length ? `, first ${summary.untraced.length}` : "";
    out.push(`## Columns not traced (${summary.untracedColumns.toLocaleString("en-US")}${more})`, "", ...gapTable(summary.untraced, true), "");
  }
  if (summary.untraced.length === 0 && summary.modelsNotCompiled.length === 0 && summary.partialSources.length === 0) {
    out.push("Every column of every model is traced.", "");
  }
  return out.join("\n");
}
