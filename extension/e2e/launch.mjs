// Starts a downloaded VS Code with the unpacked .vsix as the extension under test, or, with
// E2E_INSTALL_VSIX, with that .vsix installed into the fresh profile.
// Run by scripts/e2e.sh inside the e2e container, under xvfb.
import { spawn, spawnSync } from "node:child_process";
import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { downloadAndUnzipVSCode, resolveCliArgsFromVSCodeExecutablePath, runTests } from "@vscode/test-electron";
import { serve } from "./serve.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const need = (name) => process.env[name] ?? (console.error(`${name} is not set`), process.exit(2));
const vsix = process.env.E2E_INSTALL_VSIX;
const extension = vsix ? undefined : need("E2E_EXTENSION");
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
    // A scenario's own settings, e.g. dialogs in the DOM so a test can read and click them.
    ...JSON.parse(process.env.E2E_SETTINGS || "{}"),
  }),
);

const vscodeExecutablePath = await downloadAndUnzipVSCode({
  version: process.env.E2E_VSCODE_VERSION ?? "stable",
  cachePath: need("E2E_VSCODE_CACHE"),
});

if (vsix) {
  const [cli, ...cliArgs] = resolveCliArgsFromVSCodeExecutablePath(vscodeExecutablePath);
  const installed = spawnSync(cli, [...cliArgs, `--user-data-dir=${userData}`, `--extensions-dir=${path.join(state, "extensions")}`, "--install-extension", vsix], {
    encoding: "utf8",
  });
  const said = (installed.stdout + installed.stderr).trim();
  console.log(`[e2e] install ${path.basename(vsix)}: ${said.split("\n").filter((line) => /installed/i.test(line)).pop() ?? said.split("\n").pop()}`);
  if (installed.status !== 0) {
    console.error(said);
    process.exit(1);
  }
}
if (process.env.E2E_SERVE) {
  await serve({
    root: process.env.E2E_SERVE,
    port: Number(process.env.E2E_SERVE_PORT ?? 8765),
    delayMs: Number(process.env.E2E_SERVE_DELAY_MS ?? 0),
    log: path.join(need("E2E_OUT"), "requests.log"),
  });
}
if (process.env.E2E_DRIVER === "1") process.exit(await runWithDriver());

/**
 * The suite runs from a second development extension instead of --extensionTestsPath, so the
 * window shows modal dialogs (VS Code refuses them in extension tests). The driver writes the
 * suite's log and exit code into E2E_OUT, then quits VS Code.
 */
async function runWithDriver() {
  const out = need("E2E_OUT");
  const args = [
    workspace,
    `--user-data-dir=${userData}`,
    `--extensions-dir=${path.join(state, "extensions")}`,
    "--disable-gpu",
    `--remote-debugging-port=${port}`,
    "--no-sandbox",
    "--disable-gpu-sandbox",
    "--disable-updates",
    "--skip-welcome",
    "--skip-release-notes",
    "--disable-workspace-trust",
    ...(extension ? [`--extensionDevelopmentPath=${extension}`] : []),
    `--extensionDevelopmentPath=${path.join(here, "driver")}`,
  ];
  const child = spawn(vscodeExecutablePath, args, {
    env: { ...process.env, E2E_T0: String(Date.now()), E2E_CDP_PORT: port, E2E_DRIVER: "1" },
    stdio: ["ignore", "ignore", "ignore"],
  });
  const limit = Number(process.env.E2E_TIMEOUT_S ?? 900) * 1000;
  const timer = setTimeout(() => child.kill("SIGKILL"), limit);
  await new Promise((resolve) => child.on("exit", resolve));
  clearTimeout(timer);
  const log = path.join(out, "driver.log");
  if (fs.existsSync(log)) process.stdout.write(fs.readFileSync(log, "utf8"));
  const code = path.join(out, "exit-code");
  if (!fs.existsSync(code)) {
    console.error("[e2e] VS Code exited before the suite finished");
    return 1;
  }
  return Number(fs.readFileSync(code, "utf8"));
}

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
