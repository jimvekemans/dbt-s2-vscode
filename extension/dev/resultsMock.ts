// A stand-in for the VS Code webview API: answers the Results app with golden pages and texts.
// URL parameters: theme=light|dark|hc, state=<one of STATES below>, bench=1 scrolls the grid and logs frame times.

import type { PreviewResult } from "../src/generated/PreviewResult";
import type { ResultCell } from "../src/generated/ResultCell";
import type { ResultColumn } from "../src/generated/ResultColumn";
import type { ResultPage } from "../src/generated/ResultPage";
import type { ResultsHostMessage, ResultsView, ResultsWebviewMessage } from "../src/results";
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
    stale: false,
    ...overrides,
  };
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
  stale: () => ({ kind: "result", result: result({ stale: true, page: generated(37, 7) }) }),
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
      problem: { message: "Stopped after 60 s, the time limit in dbtS2.live.timeoutSeconds. The query was stopped on the server too.", code: null, command: null },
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

const state = params.get("state") ?? "probe";
let current: ResultsView = (STATES[state] ?? STATES.probe)();
let rowLimit = 200;
const send = (message: ResultsHostMessage) => window.postMessage(message, "*");
const show = (view: ResultsView) => {
  current = view;
  send({ type: "view", view, rowLimit });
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
      case "cellText": {
        const cell = current.kind === "result" ? current.result.page?.rows[message.row]?.[message.column] : undefined;
        const text = cell && typeof cell === "object" ? cell.text.repeat(Math.ceil(cell.length / cell.text.length)).slice(0, cell.length) : null;
        setTimeout(() => send({ type: "cellText", resultId: message.resultId, row: message.row, column: message.column, text }), 150);
        break;
      }
    }
  },
});
