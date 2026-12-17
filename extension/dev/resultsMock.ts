// A stand-in for the VS Code webview API: answers the Results app with golden pages and texts.
// URL parameters: theme=light|dark|hc, state=<one of STATES below>, bench=1 scrolls the grid and logs frame times,
// binary=text as if dbtS2.live.binaryFormat said text. The states of QUERY_SETS hold several queries, as the host's list does.

import type { PreviewResult } from "../src/generated/PreviewResult";
import type { ResultCell } from "../src/generated/ResultCell";
import type { ResultColumn } from "../src/generated/ResultColumn";
import type { ResultPage } from "../src/generated/ResultPage";
import { endStateOf, type QueriesView, type QueryTab } from "../src/queries";
import { goesOn, type ResultsHostMessage, type ResultsView, type ResultsWebviewMessage } from "../src/results";
import { stateOf, type RunEntry, type RunView } from "../src/scratchRun";
import messages from "../../server/fixtures/live/goldens/messages.md";
import probeJson from "../../server/fixtures/live/goldens/result_page_type_probe.json";

const probe = probeJson as unknown as ResultPage;
const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;
const log = (...args: unknown[]) => console.log("[mock]", ...args);

/** The fenced text under `## <name>` in the goldens. */
function golden(name: string): string {
  const section = messages.split(/^## /m).find((s) => s.startsWith(`${name}\n`));
  const match = section && /```\n([\s\S]*?)\n```/.exec(section);
  if (!match) throw new Error(`no golden ${name}`);
  return match[1];
}

/** A generated page: every kind, some NULLs and empty strings, a few long values. */
function generated(rows: number, cols: number): ResultPage {
  const kinds: ResultColumn[] = [
    { name: "id", type: "bigint", kind: "number" },
    { name: "amount", type: "decimal(18,2)", kind: "number" },
    { name: "status", type: "varchar(20)", kind: "text" },
    { name: "created_at", type: "datetime(6)", kind: "time" },
    { name: "payload", type: "json", kind: "json" },
    { name: "hash", type: "binary(8)", kind: "binary" },
    { name: "note", type: "text", kind: "text" },
  ];
  const columns = Array.from({ length: cols }, (_, c) => {
    const base = kinds[c % kinds.length];
    return { ...base, name: c < kinds.length ? base.name : `${base.name}_${Math.floor(c / kinds.length)}` };
  });
  const statuses = ["paid", "open", "refunded", "shipped"];
  const cell = (r: number, c: number): ResultCell => {
    if ((r * 7 + c) % 23 === 0) return null;
    if ((r * 5 + c) % 41 === 0) return "";
    switch (c % kinds.length) {
      case 0:
        return String(r + 1);
      case 1:
        return `${(r * 37 + c) % 100000}.${String((r + c) % 100).padStart(2, "0")}`;
      case 2:
        return statuses[(r + c) % 4];
      case 3:
        return `2026-12-${String((r % 28) + 1).padStart(2, "0")} ${String(r % 24).padStart(2, "0")}:14:03.123456`;
      case 4:
        return `{"row":${r},"tags":["a","b"],"ok":${r % 2 === 0}}`;
      case 5:
        return `0x${(r * 2654435761 + c).toString(16).padStart(16, "0").slice(-16)}`;
      default:
        return r % 97 === 0 ? { text: "A long note. ".repeat(160), length: 5000 } : `note ${r}-${c}`;
    }
  };
  return { columns, rows: Array.from({ length: rows }, (_, r) => Array.from({ length: cols }, (_, c) => cell(r, c))) };
}

function result(overrides: Partial<PreviewResult>): PreviewResult {
  return {
    resultId: 1,
    outcome: "rows",
    header: golden("result-header-model"),
    model: "order_payments",
    node: "model.live_shop.order_payments",
    cte: null,
    target: "default",
    variant: "normal",
    variants: ["normal"],
    rowLimit: 200,
    page: probe,
    moreRows: false,
    problem: null,
    sql: "select\n  o.order_id,\n  sum(p.paid_amount) as paid\nfrom dbt_s2_fixture.stg_orders o\njoin dbt_s2_fixture.stg_payments p using (order_id)\ngroup by 1",
    ...overrides,
  };
}

const hexOf = (text: string) => `0x${[...new TextEncoder().encode(text)].map((b) => b.toString(16).padStart(2, "0")).join("")}`;

/** Binary values of every sort: UTF-8 text, a byte that is not UTF-8, control characters, empty, NULL, a long one. */
const LONG_BINARY = hexOf("A long payload, again and again. ".repeat(60));

function binaries(): ResultPage {
  const long = LONG_BINARY;
  const rows: ResultCell[][] = [
    [hexOf("Hello, SingleStore"), hexOf("héllo wörld ✓"), "0x00"],
    [hexOf("line one\nline two\ttab"), "0xff48656c6c6f", "0x"],
    [hexOf("esc\u001b[31m red"), null, hexOf("café")],
    [{ text: long.slice(0, 2000), length: long.length }, "0xdeadbeef", hexOf("2026-12-15")],
  ];
  const columns: ResultColumn[] = [
    { name: "payload", type: "blob", kind: "binary" },
    { name: "token", type: "varbinary(64)", kind: "binary" },
    { name: "code", type: "binary(10)", kind: "binary" },
  ];
  return { columns, rows };
}

const firstLine = (text: string) => text.split("\n")[0];
const secondLine = (text: string) => text.split("\n").slice(1).join("\n") || null;

const STATES: Record<string, () => ResultsView> = {
  idle: () => ({ kind: "idle", live: false }),
  idleLive: () => ({ kind: "idle", live: true }),
  offline: () => ({ kind: "offline", message: golden("preview-offline") }),
  running: () => ({ kind: "running", what: "Previewing paid in order_payments…", startedAt: Date.now() - 3400 }),
  error: () => ({ kind: "error", message: "No lineage for macros/cents.sql: it is not a model, seed or snapshot of the project." }),
  probe: () => ({ kind: "result", result: result({ header: "type_probe · default · 3 rows · 0.1 s", node: null, model: "type_probe" }) }),
  detailJson: () => STATES.probe(),
  detailText: () => STATES.probe(),
  selection: () => STATES.probe(),
  wide50: () => ({
    kind: "result",
    result: result({ header: golden("result-header-cte-capped").replace("200 rows", "5,000 rows"), cte: "paid", node: null, page: generated(5000, 50), moreRows: true }),
  }),
  wide300: () => ({ kind: "result", result: result({ header: "wide_model · default · 5,000 rows, more exist · 2.9 s", page: generated(5000, 300), moreRows: true }) }),
  cancelling: () => STATES.running(),
  narrow: () => ({
    kind: "result",
    result: result({ header: golden("result-header-cte-capped"), cte: "paid", node: null, page: generated(200, 7), moreRows: true }),
  }),
  incrementalEmpty: () => ({
    kind: "result",
    result: result({
      header: "orders_incremental · default · incremental run · 0 rows · 0.3 s · last saved version",
      model: "orders_incremental",
      node: "model.live_shop.orders_incremental",
      variants: ["normal", "fullRefresh"],
      page: { columns: generated(1, 6).columns, rows: [] },
    }),
  }),
  traceIcon: () => ({ kind: "result", result: result({ page: generated(37, 7) }) }),
  binary: () => ({ kind: "result", result: result({ header: "Untitled-1 · line 1 · default · 4 rows · 0.0 s", node: null, model: "Untitled-1", page: binaries() }) }),
  zero: () => ({ kind: "result", result: result({ header: golden("result-header-empty"), model: "stg_payments", page: { columns: probe.columns, rows: [] } }) }),
  incremental: () => ({
    kind: "result",
    result: result({ header: golden("result-header-incremental"), model: "orders_incremental", variants: ["normal", "fullRefresh"], page: generated(12, 6) }),
  }),
  notSent: () => ({
    kind: "result",
    result: result({
      outcome: "notSent",
      header: golden("result-header-not-sent"),
      model: "customer_orders",
      page: null,
      problem: { message: golden("refused-statement"), code: null, command: null },
      sql: "select 1; select 2",
    }),
  }),
  tableMissing: () => ({
    kind: "result",
    result: result({
      outcome: "tableMissing",
      header: golden("result-header-not-sent"),
      model: "customer_orders",
      page: null,
      problem: { message: firstLine(golden("upstream-missing")), code: null, command: secondLine(golden("upstream-missing")) },
    }),
  }),
  sourceMissing: () => ({
    kind: "result",
    result: result({
      outcome: "tableMissing",
      header: "stg_orders · default · not sent",
      model: "stg_orders",
      page: null,
      problem: { message: golden("source-missing"), code: null, command: null },
    }),
  }),
  rejected: () => ({
    kind: "result",
    result: result({
      outcome: "rejected",
      header: golden("result-header-rejected"),
      page: null,
      problem: { message: golden("diagnostic-unknown-column"), code: 1054, command: null },
    }),
  }),
  cancelled: () => ({ kind: "result", result: result({ outcome: "cancelled", header: golden("result-header-cancelled"), page: null }) }),
  timedOut: () => ({
    kind: "result",
    result: result({
      outcome: "timedOut",
      header: golden("result-header-time-limit"),
      model: "customer_orders",
      page: null,
      problem: { message: golden("preview-time-limit"), code: null, command: null },
    }),
  }),
  connectionLost: () => ({
    kind: "result",
    result: result({
      outcome: "connectionLost",
      header: golden("result-header-connection-lost"),
      page: null,
      problem: { message: "The connection to 127.0.0.1:3306 was lost while the statement ran. dbt S2 is offline now.", code: null, command: null },
    }),
  }),
  sizeLimit: () => ({
    kind: "result",
    result: result({
      header: golden("result-header-size-limit"),
      model: "stg_customers",
      page: generated(1204, 9),
      moreRows: true,
      problem: { message: "Stopped at 16 MB of rows: the page shows the rows read until then.", code: null, command: null },
    }),
  }),
};

/** What a statement of a fixture run ended as: its entry and its result. */
type Planned = { line: number; excerpt: string; ends: "rows" | "zero" | "failed" | "refused" | "running" | "waiting" | "cancelled" | "lost" | "size"; rows?: number };

const RESULTS_OF_RUN = new Map<number, PreviewResult>();

function resultOfStatement(index: number, statement: Planned): PreviewResult | null {
  const header = (end: string) => `checks.sql · line ${statement.line} · default · ${end}`;
  const base = { resultId: 100 + index, model: "checks.sql", node: null, sql: `${statement.excerpt.replace("…", "")}\nfrom dbt_s2_fixture.stg_orders limit 201` };
  switch (statement.ends) {
    case "rows":
      return result({ ...base, header: header("200 rows, more exist · 0.4 s"), page: generated(200, 7), moreRows: true });
    case "zero":
      return result({ ...base, header: header("0 rows · 0.1 s"), page: { columns: generated(1, 7).columns, rows: [] } });
    case "failed":
      return result({ ...base, outcome: "rejected", header: header("failed after 0.1 s"), page: null, problem: { message: golden("diagnostic-unknown-column"), code: 1054, command: null } });
    case "refused":
      return result({ ...base, outcome: "notSent", header: header("not sent"), page: null, problem: { message: "Not sent: this statement starts with CREATE. dbt S2 only sends SELECT.", code: null, command: null } });
    case "cancelled":
      return result({ ...base, outcome: "cancelled", header: header("cancelled after 2.1 s"), page: null });
    case "lost":
      return result({ ...base, outcome: "connectionLost", header: header("connection lost after 0.3 s"), page: null, problem: { message: "The connection to 127.0.0.1:3306 was lost while the statement ran.", code: null, command: null } });
    case "size":
      return result({ ...base, outcome: "notRun", header: header("not run"), page: null, problem: { message: "Not run: this run already holds 64 MiB of results.", code: null, command: null } });
    default:
      return null;
  }
}

/** A run as the panel shows it; `open` is the entry that is chosen. */
function fixtureRun(statements: Planned[], elapsedMs: number | undefined, open = 0): ResultsView {
  RESULTS_OF_RUN.clear();
  const entries: RunEntry[] = statements.map((statement, index) => {
    const found = resultOfStatement(index, statement);
    if (found) RESULTS_OF_RUN.set(index, found);
    const state = found ? stateOf(found.outcome) : statement.ends === "running" ? "running" : "waiting";
    return { state, line: statement.line, excerpt: statement.excerpt, rows: found?.page?.rows.length, startedAt: statement.ends === "running" ? Date.now() - 2300 : undefined };
  });
  return { kind: "run", run: { file: "checks.sql", target: "default", entries, open, elapsedMs, shown: RESULTS_OF_RUN.get(open) ?? null } };
}

const SIX: Planned[] = [
  { line: 3, excerpt: "select customer_id, count(*)…", ends: "rows" },
  { line: 9, excerpt: "select * from dbt_s2_fixture.stg_payments where paid_amount < 0", ends: "zero" },
  { line: 12, excerpt: "select o.statuss, count(*)…", ends: "failed" },
  { line: 17, excerpt: "create table audit_copy as select * from orders", ends: "refused" },
  { line: 19, excerpt: "select region, sum(amount)…", ends: "running" },
  { line: 24, excerpt: "select max(ordered_at) from dbt_s2_fixture.stg_orders", ends: "waiting" },
];

const SIX_DONE: Planned[] = SIX.map((statement, index): Planned => (index < 4 ? statement : { ...statement, ends: "rows" }));

/** Six statements that all returned rows. */
const SIX_OK: Planned[] = SIX.map((statement): Planned => ({ ...statement, ends: "rows" }));

/** A hundred statements: mostly rows, a failure now and then, and the run stopped when the connection was lost at the 91st. */
const HUNDRED: Planned[] = Array.from({ length: 100 }, (_, index) => ({
  line: index * 3 + 1,
  excerpt: `select count(*) from dbt_s2_fixture.stg_orders where order_id > ${index * 10}…`,
  ends: index === 90 ? "lost" : index > 90 ? "size" : index % 17 === 5 ? "failed" : index % 29 === 7 ? "refused" : index % 11 === 3 ? "zero" : "rows",
}));

STATES.run = () => fixtureRun(SIX, undefined, 0);
STATES.runFailedOpen = () => fixtureRun(SIX, undefined, 2);
STATES.runRefusedOpen = () => fixtureRun(SIX, undefined, 3);
STATES.runRunningOpen = () => fixtureRun(SIX, undefined, 4);
STATES.runWaitingOpen = () => fixtureRun(SIX, undefined, 5);
STATES.runDone = () => fixtureRun(SIX_DONE, 2400, 0);
/** A run of a selection that is over, and the file was edited since: its Rerun is disabled. */
STATES.runSelectionChanged = () => fixtureRun(SIX_DONE, 2400, 0);
STATES.run100 = () => fixtureRun(HUNDRED, 14_200, 41);

// The queries of the panel

/** What the host keeps of one query: its tab, what it shows, and when its time limit stops it. */
interface MockQuery {
  tab: QueryTab;
  view: ResultsView;
  stopsAt: number | null;
}

const ago = (seconds: number) => Date.now() - seconds * 1000;

function mockQuery(id: string, title: string, view: ResultsView, tab: Partial<QueryTab> = {}): MockQuery {
  const run = view.kind === "run" ? view.run : undefined;
  const startedAt = tab.startedAt ?? (view.kind === "running" ? view.startedAt : ago(3));
  const state = goesOn(view) ? "running" : endStateOf(view);
  const statements = run?.entries.length ?? 0;
  const at = run && run.elapsedMs === undefined ? run.entries.findIndex((entry) => entry.state === "running") + 1 : 0;
  const query: MockQuery = { tab: { id, title, state, startedAt, statements, at, keepAlive: false, unseen: false, ...tab }, view, stopsAt: null };
  // The limit of a run of statements counts from the statement that runs.
  const since = run?.entries.find((entry) => entry.state === "running")?.startedAt ?? startedAt;
  query.stopsAt = state === "running" && !query.tab.keepAlive ? since + 60_000 : null;
  return query;
}

const model = (name: string, header: string, overrides: Partial<PreviewResult> = {}): ResultsView => ({ kind: "result", result: result({ header, model: name, page: generated(40, 7), ...overrides }) });
const rejected = (name: string): ResultsView => ({
  kind: "result",
  result: result({ outcome: "rejected", header: golden("result-header-rejected"), model: name, page: null, problem: { message: golden("diagnostic-unknown-column"), code: 1054, command: null } }),
});

/** The states with several queries: the queries, and which one is open. */
const QUERY_SETS: Record<string, () => { queries: MockQuery[]; open: string }> = {
  queries2: () => ({
    queries: [mockQuery("q1", "type_probe", STATES.probe()), mockQuery("q2", "customer_orders", rejected("customer_orders"))],
    open: "q1",
  }),
  queriesRunning: () => ({
    queries: [
      mockQuery("q1", "order_payments.paid", { kind: "running", what: "Previewing paid in order_payments…", startedAt: ago(12.4) }),
      mockQuery("q2", "checks.sql", fixtureRun(SIX, undefined, 4), { startedAt: ago(31) }),
      mockQuery("q3", "stg_orders", model("stg_orders", "stg_orders · default · 40 rows · 0.4 s"), { unseen: true }),
    ],
    open: "q1",
  }),
  keepAliveOn: () => ({
    queries: [
      mockQuery("q1", "order_payments", { kind: "running", what: "Previewing order_payments…", startedAt: ago(65.2) }, { keepAlive: true }),
      mockQuery("q2", "stg_orders", model("stg_orders", "stg_orders · default · 40 rows · 0.4 s")),
    ],
    open: "q1",
  }),
  timedOutOffer: () => ({
    queries: [mockQuery("q1", "customer_orders", STATES.timedOut()), mockQuery("q2", "stg_orders", model("stg_orders", "stg_orders · default · 40 rows · 0.4 s"))],
    open: "q1",
  }),
  queries8: () => ({
    queries: [
      mockQuery("q1", "stg_orders", model("stg_orders", "stg_orders · default · 40 rows · 0.4 s")),
      mockQuery("q2", "order_payments.paid", { kind: "running", what: "Previewing paid in order_payments…", startedAt: ago(12.4) }),
      mockQuery("q3", "checks.sql", fixtureRun(SIX_OK, 2400, 0)),
      mockQuery("q4", "customer_orders", STATES.timedOut()),
      mockQuery("q5", "daily_revenue_by_region_and_sales_channel", rejected("daily_revenue_by_region_and_sales_channel")),
      mockQuery("q6", "checks.sql (2)", fixtureRun(SIX, undefined, 4), { startedAt: ago(65) }),
      mockQuery("q7", "stg_payments", STATES.cancelled(), { unseen: true }),
      mockQuery("q8", "Untitled-1:14", model("Untitled-1", "Untitled-1 · line 14 · default · 3 rows · 0.1 s")),
    ],
    open: "q8",
  }),
};

const state = params.get("state") ?? "probe";
let current: ResultsView = (STATES[state] ?? STATES.probe)();
let rowLimit = 200;
/** The list the host would hold: one query for any state that shows one, several for the states of QUERY_SETS. */
let queryList: MockQuery[] = [];
let openId: string | null = null;
const set = QUERY_SETS[state]?.();
if (set) {
  queryList = set.queries;
  openId = set.open;
  current = queryList.find((query) => query.tab.id === openId)!.view;
} else if (current.kind !== "idle" && current.kind !== "offline") {
  queryList = [mockQuery("q1", "order_payments", current)];
  openId = "q1";
}
const openQuery = () => queryList.find((query) => query.tab.id === openId);
const queriesView = (): QueriesView => ({
  tabs: queryList.map((query) => query.tab),
  selected: openId,
  keepAlive: openQuery()?.tab.keepAlive ?? false,
  timeoutSeconds: 60,
  stopsAt: openQuery()?.stopsAt ?? null,
});
const send = (message: ResultsHostMessage) => window.postMessage(message, "*");
const show = (view: ResultsView) => {
  current = view;
  const open = openQuery();
  if (open) {
    open.view = view;
    open.tab.state = goesOn(view) ? "running" : endStateOf(view);
    if (open.tab.state !== "running") open.stopsAt = null;
  }
  send({ type: "view", view, rowLimit, fileChanged: state === "runSelectionChanged", run: 1, binaryFormat: params.get("binary") === "text" ? "text" : "hex", queries: queriesView() });
};

/** One key at a time: React applies each before the next arrives. */
async function keys(names: string[], shiftKey = false): Promise<void> {
  const grid = document.querySelector<HTMLElement>(".grid");
  if (!grid) return;
  grid.focus();
  for (const key of names) {
    grid.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, shiftKey }));
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

/** Drives the grid the way a user would, for the screenshots. */
async function act(): Promise<void> {
  const right = (n: number) => Array.from({ length: n }, () => "ArrowRight");
  if (state === "detailJson") await keys([...right(37), "Enter"]);
  if (state === "detailText") await keys([...right(28), "Enter"]);
  if (state === "selection") {
    await keys(right(9));
    await keys(["ArrowRight", "ArrowRight", "ArrowDown", "ArrowDown"], true);
  }
  if (state === "cancelling") {
    const button = [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Cancel");
    button?.click();
  }
  if (params.get("bench")) await bench();
}

/** Scrolls down and across, and logs how long frames took. */
async function bench(): Promise<void> {
  const body = document.querySelector<HTMLElement>(".grid-body");
  if (!body) return;
  const frames: number[] = [];
  let last = performance.now();
  const steps = 240;
  for (let i = 1; i <= steps; i++) {
    body.scrollTop = (body.scrollHeight - body.clientHeight) * (i / steps);
    body.scrollLeft = (body.scrollWidth - body.clientWidth) * (i / steps);
    await new Promise((resolve) => requestAnimationFrame(resolve));
    const now = performance.now();
    frames.push(now - last);
    last = now;
  }
  frames.sort((a, b) => a - b);
  const p = (q: number) => frames[Math.min(frames.length - 1, Math.floor(q * frames.length))].toFixed(1);
  const cells = document.querySelectorAll(".cell").length;
  const summary = `[bench] ${state}: ${steps} frames, median ${p(0.5)} ms, p95 ${p(0.95)} ms, max ${p(1)} ms, ${cells} cells in the DOM`;
  console.log(summary);
  document.title = summary;
}

(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => ({
  postMessage(message: ResultsWebviewMessage) {
    log(message);
    ((window as unknown as { posted?: ResultsWebviewMessage[] }).posted ??= []).push(message);
    switch (message.type) {
      case "ready":
        setTimeout(() => {
          show(current);
          setTimeout(() => void act(), 200);
        }, 0);
        break;
      case "rerun":
      case "goLive": {
        const again = current;
        show({ kind: "running", what: "Previewing order_payments…", startedAt: Date.now() });
        setTimeout(() => show(again.kind === "result" ? again : STATES.probe()), 900);
        break;
      }
      case "cancel":
        // Shows "Cancelling…" as a slow server would, until it answers.
        if (state === "cancelling") break;
        show({ kind: "result", result: result({ outcome: "cancelled", header: golden("result-header-cancelled"), page: null }) });
        break;
      case "rowLimit":
        rowLimit = message.rowLimit;
        show(current);
        break;
      case "variant":
        if (current.kind === "result") show({ kind: "result", result: { ...current.result, variant: message.variant } });
        break;
      case "copy":
        (window as unknown as { copied: string }).copied = message.text;
        break;
      case "openEntry":
        if (current.kind === "run") show({ kind: "run", run: { ...current.run, open: message.index, shown: RESULTS_OF_RUN.get(message.index) ?? null } as RunView });
        break;
      case "selectQuery": {
        const query = queryList.find((each) => each.tab.id === message.id);
        if (!query) break;
        openId = query.tab.id;
        query.tab.unseen = false;
        show(query.view);
        break;
      }
      case "closeQuery": {
        const at = queryList.findIndex((each) => each.tab.id === message.id);
        if (at < 0) break;
        queryList.splice(at, 1);
        if (openId === message.id) openId = (queryList[at] ?? queryList[at - 1])?.tab.id ?? null;
        show(openQuery()?.view ?? { kind: "idle", live: true });
        break;
      }
      case "keepAlive": {
        const query = openQuery();
        if (!query) break;
        query.tab.keepAlive = message.on;
        // Off: the limit counts from this moment, whatever the run has been through.
        query.stopsAt = query.tab.state === "running" && !message.on ? Date.now() + 60_000 : null;
        show(query.view);
        break;
      }
      case "rerunKeptAlive": {
        const query = openQuery();
        if (!query) break;
        query.tab.keepAlive = true;
        query.tab.startedAt = Date.now();
        show({ kind: "running", what: `Previewing ${query.tab.title}…`, startedAt: query.tab.startedAt });
        break;
      }
      case "cellText": {
        const cell = current.kind === "result" ? current.result.page?.rows[message.row]?.[message.column] : undefined;
        const repeated = cell && typeof cell === "object" ? cell.text.repeat(Math.ceil(cell.length / cell.text.length)).slice(0, cell.length) : null;
        const text = state === "binary" && cell && typeof cell === "object" ? LONG_BINARY : repeated;
        setTimeout(() => send({ type: "cellText", resultId: message.resultId, row: message.row, column: message.column, text }), 150);
        break;
      }
    }
  },
});
