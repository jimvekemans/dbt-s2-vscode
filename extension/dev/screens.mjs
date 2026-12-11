// Screenshots of the Lineage webview harness with a headless system Chrome.
// Usage: node dev/screens.mjs [outDir] [state,state,...] [theme,theme,...]
import { execFileSync, spawnSync } from "node:child_process";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { pathToFileURL } from "node:url";

const cacheRoot = process.env.DBT_S2_CACHE ?? path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache"), "dbt-s2");
const outDir = process.argv[2] ?? process.env.SCREENS_OUT ?? path.join(cacheRoot, "reports", "screens");
const states = (process.argv[3] ?? "model,column,indexing,orphan,packages,serverError").split(",");
const themes = (process.argv[4] ?? "light,dark,hc").split(",");
const size = process.env.SCREEN_SIZE ?? "1280,440";
const scale = process.env.SCREEN_SCALE ?? "1";

const chrome = ["google-chrome-stable", "chromium", "chromium-browser", "google-chrome"].find(
  (bin) => spawnSync("which", [bin]).status === 0,
);
if (!chrome) {
  console.error("No headless Chrome found (google-chrome-stable or chromium).");
  process.exit(1);
}

execFileSync(process.execPath, ["esbuild.mjs", "--dev", "--once"], { stdio: "inherit" });
fs.mkdirSync(outDir, { recursive: true });
const page = pathToFileURL(path.resolve("out/dev/index.html")).href;
const problems = [];
for (const state of states) {
  for (const theme of themes) {
    const file = path.join(outDir, `${state}-${theme}.png`);
    const args = [
      "--headless=new",
      "--disable-gpu",
      "--hide-scrollbars",
      "--allow-file-access-from-files",
      `--force-device-scale-factor=${scale}`,
      `--window-size=${size}`,
      "--virtual-time-budget=4000",
      "--enable-logging=stderr",
      "--v=0",
      `--screenshot=${file}`,
    ];
    // Virtual time can stop the fit-view animation halfway; reduced motion makes it instant.
    if (process.env.MOTION !== "full") args.push("--force-prefers-reduced-motion");
    const run = spawnSync(chrome, [...args, `${page}?theme=${theme}&state=${state}`], { encoding: "utf8" });
    const lines = (run.stderr ?? "").split("\n").filter((l) => /CONSOLE|Content Security Policy|Uncaught|Refused/i.test(l) && !/INFO:CONSOLE/.test(l));
    if (lines.length) problems.push(`${state}-${theme}:\n  ${lines.join("\n  ")}`);
    console.log(file);
  }
}
if (problems.length) {
  console.log("\nConsole problems:\n" + problems.join("\n"));
  process.exitCode = 2;
}
