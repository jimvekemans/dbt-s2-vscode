// Live mode against the local test warehouse, over a pipe, the way the extension talks to the server.
// Run only through the wrapper, which sets SINGLESTORE_* and DBT_S2_DRIVER:
//   server/scripts/fixture-warehouse.sh run --as ro -- node dev/smoke-live.mjs <dbt-s2 binary> <project dir>
// Exits 1 on any difference from what the extension expects.
import { spawn } from "node:child_process";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createClientPipeTransport, createMessageConnection, generateRandomPipeName } from "vscode-jsonrpc/node.js";
import { consentPrompt, describeStatus, syncNotice } from "../src/liveText.ts";

const [binary, projectArg] = process.argv.slice(2);
const { SINGLESTORE_HOST, SINGLESTORE_PORT = "3306", SINGLESTORE_USER, SINGLESTORE_PASS, DBT_S2_DRIVER } = process.env;
if (!binary || !projectArg || !SINGLESTORE_HOST || !SINGLESTORE_USER || !SINGLESTORE_PASS || !DBT_S2_DRIVER) {
  console.error("usage (through fixture-warehouse.sh run): node dev/smoke-live.mjs <dbt-s2> <projectDir>");
  process.exit(2);
}
const projectDir = path.resolve(projectArg);
const goldens = fileURLToPath(new URL("../../server/fixtures/live/goldens/", import.meta.url));
const work = fs.mkdtempSync(path.join(process.env.SMOKE_DIR ?? os.tmpdir(), "dbt-s2-smoke-live-"));
const cacheDir = path.join(work, "cache");
const statementLog = path.join(cacheDir, "live", "statements.sql");
const serverLog = path.join(work, "server.log");

const printed = [];
const say = (line) => {
  printed.push(line);
  console.log(line);
};
let failures = 0;
const check = (ok, label, detail) => {
  say(`${ok ? "ok  " : "DIFF"} ${label}`);
  if (!ok) {
    failures++;
    if (detail !== undefined) say(String(detail));
  }
};
/** Line by line, the first difference. */
const sameText = (actual, expected) => {
  const a = actual.split("\n");
  const e = expected.split("\n");
  for (let i = 0; i < Math.max(a.length, e.length); i++) {
    if (a[i] !== e[i]) return `line ${i + 1}:\n  got      ${JSON.stringify(a[i])}\n  expected ${JSON.stringify(e[i])}`;
  }
  return undefined;
};
const golden = (name) => {
  const section = fs.readFileSync(path.join(goldens, "messages.md"), "utf8").split(/^## /m).find((s) => s.startsWith(`${name}\n`));
  return /```\n([\s\S]*?)\n```/.exec(section)[1];
};
// The goldens connect as dbt_s2_dev; the wrapper may run as another user.
const asUser = (text) => text.replaceAll("dbt_s2_dev", SINGLESTORE_USER).replaceAll("127.0.0.1:3306", `${SINGLESTORE_HOST}:${SINGLESTORE_PORT}`);
/** The report without its third line, which holds the time of reading. */
const withoutTime = (report) => report.split("\n").filter((_, i) => i !== 2).join("\n");
const goldenReport = asUser(fs.readFileSync(path.join(goldens, "sync_report.md"), "utf8"));
const statementsSent = () => (fs.existsSync(statementLog) ? fs.readFileSync(statementLog, "utf8") : "");

const pipe = generateRandomPipeName();
const transport = await createClientPipeTransport(pipe);
const child = spawn(binary, ["lsp", `--pipe=${pipe}`], {
  cwd: projectDir,
  env: { ...process.env, DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "true" },
  stdio: ["ignore", "pipe", "pipe"],
});
const log = fs.createWriteStream(serverLog);
child.stdout.pipe(log);
child.stderr.pipe(log);
const [reader, writer] = await transport.onConnected();
const connection = createMessageConnection(reader, writer);
let latest;
const waiters = [];
connection.onNotification("dbtS2/status", (status) => {
  latest = status;
  for (const waiter of [...waiters]) {
    if (waiter.until(status)) {
      waiters.splice(waiters.indexOf(waiter), 1);
      waiter.resolve(status);
    }
  }
});
connection.onNotification("window/logMessage", (params) => log.write(`[log] ${params.message}\n`));
connection.listen();
const waitForStatus = (label, until, ms = 120_000) =>
  latest && until(latest)
    ? Promise.resolve(latest)
    : Promise.race([
        new Promise((resolve) => waiters.push({ until, resolve })),
        new Promise((_, reject) => setTimeout(() => reject(new Error(`no status ${label} within ${ms} ms; last: ${JSON.stringify(latest)}`)), ms)),
      ]);

try {
  await connection.sendRequest("initialize", {
    processId: process.pid,
    rootUri: pathToFileURL(projectDir).href,
    capabilities: {},
    initializationOptions: { projectDir, cacheDir },
  });
  connection.sendNotification("initialized", {});

  say("\n## ready, offline");
  const ready = await waitForStatus("ready", (s) => s.phase === "ready");
  say(describeStatus(ready).text);
  check(ready.connection.phase === "offline", "starts offline", ready.connection.phase);
  check(ready.connection.columnsReadAt === null, "no warehouse columns yet", ready.connection.columnsReadAt);
  check(ready.certainShare < 1, "not every column is certain offline", ready.certainShare);
  check(statementsSent() === "", "nothing was sent");

  say("\n## connectionTarget");
  const target = await connection.sendRequest("dbtS2/connectionTarget");
  check(target.kind === "ready", "the profile is ready", JSON.stringify(target));
  check(
    target.host === SINGLESTORE_HOST && target.port === SINGLESTORE_PORT && target.user === SINGLESTORE_USER,
    `names ${target.host}:${target.port} as ${target.user}`,
  );
  if (target.kind === "ready") {
    const prompt = consentPrompt(target);
    const diff = sameText(`${prompt.message}\n\n${prompt.detail}`, asUser(golden("consent-prompt")));
    check(diff === undefined, "the consent prompt equals the golden", diff);
  }
  check(statementsSent() === "", "still nothing was sent");

  say("\n## goLive");
  const started = performance.now();
  const went = await connection.sendRequest("dbtS2/goLive", { driverPath: DBT_S2_DRIVER });
  say(`answered in ${Math.round(performance.now() - started)} ms: ${went.connection.message}`);
  check(went.connection.phase === "live", "live", went.connection.message);
  check(went.sync !== null, "the first go live reads the warehouse columns", went.syncError);
  if (went.sync) {
    const diff = sameText(withoutTime(went.sync.markdown), withoutTime(goldenReport));
    check(diff === undefined, "the report equals the golden apart from its time line", diff);
    const notice = syncNotice(went.sync);
    say(notice);
    check(
      notice === "Warehouse columns read: 4 of 5 tables found. 100.0% of columns are now traced with certainty (79.4% from YAML alone).",
      "the notice speaks in the report's numbers",
    );
  }
  const live = await waitForStatus("live, every column certain", (s) => s.connection.phase === "live" && s.certainShare === 1);
  const liveView = describeStatus(live);
  say(liveView.text);
  check(liveView.text === `$(check) dbt S2 · ${live.models.toLocaleString("en-US")} models · 100.0% certain · live (default)`, "status bar live (default)");

  say("\n## syncCatalog");
  const sync = await connection.sendRequest("dbtS2/syncCatalog");
  const diff = sameText(withoutTime(sync.markdown), withoutTime(goldenReport));
  check(diff === undefined, "the report equals the golden apart from its time line", diff);
  check(sync.certainWithWarehouse === 1, "every column certain", sync.certainWithWarehouse);

  say("\n## goOffline");
  const off = await connection.sendRequest("dbtS2/goOffline");
  check(off.phase === "offline", "offline", off.phase);
  const kept = await waitForStatus(
    "offline with the columns' age",
    (s) => s.connection.phase === "offline" && typeof s.connection.columnsAgeSeconds === "number",
  );
  const keptView = describeStatus(kept);
  say(keptView.text);
  say(keptView.paragraphs.join("\n"));
  check(kept.certainShare === 1, "offline, the warehouse columns stay", kept.certainShare);
  check(typeof kept.connection.columnsReadAt === "string", "the time they were read is known", kept.connection.columnsReadAt);
  check(keptView.paragraphs.some((p) => p.startsWith("Source columns as of ")), "the tooltip says when they were read");

  const sent = statementsSent();
  say(`\nstatement log: ${sent.split("\n").filter((l) => l.trim() !== "" && !l.startsWith("--")).length} lines`);
} catch (error) {
  check(false, "the run finished", error?.message ?? String(error));
}

try {
  await connection.sendRequest("shutdown");
  connection.sendNotification("exit");
} catch {
  // Already gone.
}
await new Promise((resolve) => setTimeout(resolve, 500));
child.kill();
await new Promise((resolve) => log.end(resolve));

const files = [serverLog, ...fs.readdirSync(cacheDir, { recursive: true }).map((f) => path.join(cacheDir, String(f)))].filter((f) =>
  fs.statSync(f).isFile(),
);
let leaks = printed.join("\n").split(SINGLESTORE_PASS).length - 1;
for (const file of files) leaks += fs.readFileSync(file, "latin1").split(SINGLESTORE_PASS).length - 1;
check(leaks === 0, `the password appears ${leaks} times in this output, the server log and ${files.length - 1} cache files`);
if (failures === 0) {
  say("\nsmoke-live: all checks passed");
  fs.rmSync(work, { recursive: true, force: true });
} else {
  say(`\nsmoke-live: ${failures} differences; the server log and cache are in ${work}`);
}
process.exit(failures === 0 ? 0 : 1);
