// dbt S2: Show Column Impact.

import * as vscode from "vscode";
import { columnAtCursor, pickOneColumn } from "./cursor";
import type { ImpactReport } from "./generated/ImpactReport";
import type { ImpactReportParams } from "./generated/ImpactReportParams";
import { IMPACT_REPORT } from "./generated/methods";
import type { Projects } from "./projects";
import { errorText, type ReportDocuments } from "./reportDocuments";
import { absolutiseLinks } from "./reports";
import { plural } from "./words";

export function registerImpact(projects: Projects, reports: ReportDocuments): vscode.Disposable {
  let last: string | undefined;
  const show = vscode.commands.registerCommand("dbtS2.showColumnImpact", async () => {
    try {
      const found = await columnAtCursor(projects, vscode.window.activeTextEditor);
      if (found?.noLineage) {
        void vscode.window.showInformationMessage(`dbt S2: ${found.noLineage.message}`);
        return;
      }
      if (!found) {
        void vscode.window.showInformationMessage("dbt S2: put the cursor on a column name in a model to see what a change to it affects.");
        return;
      }
      const column = await pickOneColumn(found.at, "which one?");
      if (!column) return;
      const report = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Window, title: `dbt S2: impact of ${column.display}.${column.column}` },
        () => found.server.request<ImpactReport>(IMPACT_REPORT, { column } satisfies ImpactReportParams),
      );
      last = report.markdown;
      await vscode.commands.executeCommand("setContext", "dbtS2.hasImpactReport", true);
      const stale = report.stale ? "> Some results are older than your last save; they refresh once the project has been read again.\n\n" : "";
      await reports.show(`Impact ${column.display}.${column.column}`, stale + absolutiseLinks(report.markdown, found.server.projectDir));
      const copy = "Copy as Markdown";
      const answer = await vscode.window.showInformationMessage(
        `${column.display}.${column.column} feeds ${plural(report.valueFlowColumns, "column")} in ${plural(report.valueFlowModels, "model")}; ` +
          `${plural(report.rowUseModels, "model")} ${report.rowUseModels === 1 ? "filters or joins" : "filter or join"} on it.`,
        copy,
      );
      if (answer === copy) await copyLast();
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  });
  const copyLast = async () => {
    if (!last) return;
    await vscode.env.clipboard.writeText(last);
    vscode.window.setStatusBarMessage("$(check) Impact report copied, with project-relative links", 3000);
  };
  const copy = vscode.commands.registerCommand("dbtS2.copyImpactReport", copyLast);
  return vscode.Disposable.from(show, copy);
}
