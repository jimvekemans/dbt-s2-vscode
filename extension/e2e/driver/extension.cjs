// Runs the end-to-end suite once the window is up, then quits VS Code. Loaded by e2e/launch.mjs
// for scenarios that click modal dialogs: VS Code refuses dialogs under --extensionTestsPath.
// With E2E_CONTROL_PORT it runs no suite but takes steps one at a time (control.cjs).

const fs = require("node:fs");
const path = require("node:path");
const vscode = require("vscode");

function activate() {
  const out = process.env.E2E_OUT;
  if (process.env.E2E_DRIVER !== "1" || !out) return;
  fs.mkdirSync(out, { recursive: true });
  if (process.env.E2E_CONTROL_PORT) return require("./control.cjs").start();
  setTimeout(async () => {
    let code = 0;
    try {
      await require("../suite.cjs").run();
    } catch (error) {
      fs.appendFileSync(path.join(out, "driver.log"), `[e2e] ${error?.message ?? String(error)}\n`);
      code = 1;
    }
    fs.writeFileSync(path.join(out, "exit-code"), String(code));
    await vscode.commands.executeCommand("workbench.action.quit");
  }, 0);
}

module.exports = { activate };
