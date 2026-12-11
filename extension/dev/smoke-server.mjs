// Talks to a real `dbt-s2 lsp` over a pipe, the way the extension does, and prints what it answers.
// Usage: node dev/smoke-server.mjs <dbt-s2 binary> <project dir> [model file relative to the project]
import { spawn } from "node:child_process";
import * as fs from "node:fs";
import * as path from "node:path";
import { pathToFileURL } from "node:url";
import { createClientPipeTransport, createMessageConnection, generateRandomPipeName } from "vscode-jsonrpc/node.js";

const [binary, projectArg, modelArg] = process.argv.slice(2);
if (!binary || !projectArg) {
  console.error("usage: node dev/smoke-server.mjs <dbt-s2> <projectDir> [models/x.sql]");
  process.exit(1);
}
const projectDir = path.resolve(projectArg);
const pipe = generateRandomPipeName();
const transport = await createClientPipeTransport(pipe);
const child = spawn(binary, ["lsp", `--pipe=${pipe}`], {
  cwd: projectDir,
  env: { ...process.env, DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "true" },
  stdio: ["ignore", "pipe", "pipe"],
});
const logDir = process.env.SMOKE_LOG_DIR ?? ".";
fs.mkdirSync(logDir, { recursive: true });
const log = fs.createWriteStream(path.join(logDir, "smoke-server.log"));
child.stdout.pipe(log);
child.stderr.pipe(log);
const [reader, writer] = await transport.onConnected();
const connection = createMessageConnection(reader, writer);
const statuses = [];
let ready;
const isReady = new Promise((resolve) => (ready = resolve));
connection.onNotification("dbtS2/status", (status) => {
  statuses.push(`${status.phase}: ${status.message}`);
  if (status.phase === "ready" || status.phase === "error" || status.phase === "packagesMissing") ready(status);
});
connection.listen();

const timed = async (label, run) => {
  const start = performance.now();
  try {
    const value = await run();
    console.log(`\n## ${label} (${Math.round(performance.now() - start)} ms)\n${JSON.stringify(value, null, 1).slice(0, 2500)}`);
    return value;
  } catch (error) {
    console.log(`\n## ${label}: error ${error.code}: ${error.message}${error.data ? `\n${JSON.stringify(error.data)}` : ""}`);
    return undefined;
  }
};

await connection.sendRequest("initialize", {
  processId: process.pid,
  rootUri: pathToFileURL(projectDir).href,
  capabilities: {},
  initializationOptions: { projectDir },
});
connection.sendNotification("initialized", {});
await timed("neighbourhood before ready", () =>
  connection.sendRequest("dbtS2/neighbourhood", { node: "anything", upstream: 1, downstream: 1 }),
);
const started = performance.now();
const status = await Promise.race([isReady, new Promise((r) => setTimeout(() => r(null), 180_000))]);
console.log(`\n## status after ${Math.round(performance.now() - started)} ms\n${statuses.join("\n")}\n${JSON.stringify(status)}`);

const model = modelArg ?? fs.readdirSync(path.join(projectDir, "models"), { recursive: true }).find((f) => String(f).endsWith(".sql"));
const uri = pathToFileURL(path.join(projectDir, String(model))).href;
const graph = await timed(`neighbourhood of ${model}`, () =>
  connection.sendRequest("dbtS2/neighbourhood", { textDocument: { uri }, upstream: 1, downstream: 1 }),
);
const column = graph?.nodes.find((n) => n.id === graph.centre)?.columns[0]?.name;
if (column) {
  await timed(`neighbourhood of ${model} column ${column}`, () =>
    connection.sendRequest("dbtS2/neighbourhood", { node: graph.centre, column, upstream: 1, downstream: 1 }),
  );
  const ref = { node: graph.centre, display: "", column };
  await timed("traceLevel upstream", () => connection.sendRequest("dbtS2/traceLevel", { column: ref, direction: "upstream" }));
  await timed("impactReport", () => connection.sendRequest("dbtS2/impactReport", { column: ref }));
}
await timed("neighbourhood of a non-model file", () =>
  connection.sendRequest("dbtS2/neighbourhood", { textDocument: { uri: pathToFileURL(path.join(projectDir, "dbt_project.yml")).href } }),
);
await timed("compiledSql", () => connection.sendRequest("dbtS2/compiledSql", { textDocument: { uri } }));
await timed("coverage", () => connection.sendRequest("dbtS2/coverage"));
await connection.sendRequest("shutdown");
connection.sendNotification("exit");
setTimeout(() => {
  child.kill();
  process.exit(0);
}, 500);
