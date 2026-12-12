// The getting-started tour: VS Code's own walkthrough (`contributes.walkthroughs`), opened once per machine on the
// first start and at any time by *dbt S2: Get Started*. The decision is in gettingStartedText.ts.

import * as vscode from "vscode";
import {
  OPEN_ON_FIRST_START_SETTING,
  SHOWN_KEY,
  isForced,
  shouldOpenGettingStarted,
  underTest,
  walkthroughTarget,
} from "./gettingStartedText";

const OPEN_COMMAND = "dbtS2.openGettingStarted";

export function registerGettingStarted(context: vscode.ExtensionContext): vscode.Disposable {
  const target = walkthroughTarget(context.extension.packageJSON);
  const open = async (): Promise<void> => {
    if (target) await vscode.commands.executeCommand("workbench.action.openWalkthrough", target, false);
  };
  const first = async (): Promise<void> => {
    const shouldOpen = shouldOpenGettingStarted({
      alreadyShown: context.globalState.get<boolean>(SHOWN_KEY, false),
      setting: vscode.workspace.getConfiguration("dbtS2").get<boolean>(OPEN_ON_FIRST_START_SETTING, true),
      underTest: underTest(process.env, context.extensionMode === vscode.ExtensionMode.Test),
      forced: isForced(process.env),
    });
    if (!shouldOpen || !target) return;
    await context.globalState.update(SHOWN_KEY, true);
    await open();
  };
  // Never lets a failure of the tour reach the activation.
  void first().catch(() => undefined);
  return vscode.commands.registerCommand(OPEN_COMMAND, open);
}
