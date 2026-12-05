// dbt S2: Show Chunk Plan (the chunk lens) and dbt S2: Explain Lint Rule (the light bulb).

import * as vscode from "vscode";
import type { ChunkPlanParams } from "./generated/ChunkPlanParams";
import type { ChunkPlanView } from "./generated/ChunkPlanView";
import type { ExplainRuleParams } from "./generated/ExplainRuleParams";
import { CHUNK_PLAN, EXPLAIN_RULE, EXPLAIN_RULE_COMMAND, SHOW_CHUNK_PLAN_COMMAND } from "./generated/methods";
import type { RuleExplanation } from "./generated/RuleExplanation";
import { chooseRule, chunkPlanPick, ruleItems } from "./lintText";
import type { Projects } from "./projects";
import { errorText, type ReportDocuments } from "./reportDocuments";

const NOT_A_MODEL = "dbt S2: open a model of the project first.";

function uriOf(arg: unknown): vscode.Uri | undefined {
  if (arg instanceof vscode.Uri) return arg;
  if (typeof arg === "string" && arg !== "") return vscode.Uri.parse(arg);
  return vscode.window.activeTextEditor?.document.uri;
}

export function registerLint(extension: vscode.Extension<unknown>, projects: Projects, reports: ReportDocuments): vscode.Disposable {
  const rules = ruleItems(extension.packageJSON);

  async function showChunkPlan(arg: unknown): Promise<void> {
    const uri = uriOf(arg);
    const server = uri?.scheme === "file" ? projects.forUri(uri) : undefined;
    if (!uri || !server) {
      void vscode.window.showInformationMessage(NOT_A_MODEL);
      return;
    }
    const params: ChunkPlanParams = { uri: uri.toString() };
    const view = await server.request<ChunkPlanView | null>(CHUNK_PLAN, params);
    if (!view) {
      void vscode.window.showInformationMessage(NOT_A_MODEL);
      return;
    }
    if (view.notChunked !== null) {
      void vscode.window.showInformationMessage(view.notChunked);
      return;
    }
    if (view.inputs.length === 0) {
      void vscode.window.showInformationMessage(`${view.summary}. ${view.checked}`);
      return;
    }
    const pick = chunkPlanPick(view);
    const picked = await vscode.window.showQuickPick(pick.items, { title: pick.title, placeHolder: pick.placeholder });
    if (!picked) return;
    const input = view.inputs[picked.input];
    const range = new vscode.Range(input.range.start.line, input.range.start.character, input.range.end.line, input.range.end.character);
    const doc = await vscode.workspace.openTextDocument(vscode.Uri.parse(input.uri));
    await vscode.window.showTextDocument(doc, { selection: range, preview: false });
  }

  async function explainRule(arg: unknown): Promise<void> {
    const rule = await chooseRule(arg, rules, (items) =>
      Promise.resolve(vscode.window.showQuickPick(items, { title: "dbt S2: which lint rule?" })),
    );
    if (!rule) return;
    const server = await projects.choose();
    if (!server) return;
    const params: ExplainRuleParams = { rule };
    const explained = await server.request<RuleExplanation>(EXPLAIN_RULE, params);
    await reports.showText(`dbt S2: ${explained.rule}`, explained.text);
  }

  const guarded = (run: (arg: unknown) => Promise<void>) => async (arg: unknown) => {
    try {
      await run(arg);
    } catch (error) {
      void vscode.window.showErrorMessage(errorText(error));
    }
  };
  return vscode.Disposable.from(
    vscode.commands.registerCommand(SHOW_CHUNK_PLAN_COMMAND, guarded(showChunkPlan)),
    vscode.commands.registerCommand(EXPLAIN_RULE_COMMAND, guarded(explainRule)),
  );
}
