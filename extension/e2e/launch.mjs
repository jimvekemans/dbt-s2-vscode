// Starts a downloaded VS Code with the unpacked .vsix as the extension under test.
// Run by scripts/e2e.sh inside the e2e container, under xvfb.
import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { downloadAndUnzipVSCode, runTests } from "@vscode/test-electron";

const here = path.dirname(fileURLToPath(import.meta.url));
const need = (name) => process.env[name] ?? (console.error(`${name} is not set`), process.exit(2));
const extension = need("E2E_EXTENSION");
const workspace = need("E2E_WORKSPACE");
const state = need("E2E_STATE");
const port = process.env.E2E_CDP_PORT ?? "9229";

const userData = path.join(state, "user-data");
fs.mkdirSync(path.join(userData, "User"), { recursive: true });
fs.writeFileSync(
  path.join(userData, "User", "settings.json"),
  JSON.stringify({
    "window.newWindowDimensions": "maximized",
    "workbench.startupEditor": "none",
    "workbench.tips.enabled": false,
    "update.mode": "none",
    "telemetry.telemetryLevel": "off",
    "extensions.autoCheckUpdates": false,
    "security.workspace.trust.enabled": false,
    "chat.disableAIFeatures": true,
    "workbench.secondarySideBar.defaultVisibility": "hidden",
  }),
);

const vscodeExecutablePath = await downloadAndUnzipVSCode({
  version: process.env.E2E_VSCODE_VERSION ?? "stable",
  cachePath: need("E2E_VSCODE_CACHE"),
});
const exitCode = await runTests({
  vscodeExecutablePath,
  extensionDevelopmentPath: extension,
  extensionTestsPath: path.join(here, "suite.cjs"),
  launchArgs: [
    workspace,
    `--user-data-dir=${userData}`,
    `--extensions-dir=${path.join(state, "extensions")}`,
    "--disable-gpu",
    `--remote-debugging-port=${port}`,
  ],
  extensionTestsEnv: { E2E_T0: String(Date.now()), E2E_CDP_PORT: port },
}).catch((error) => {
  console.error(error);
  return 1;
});
process.exit(exitCode);
