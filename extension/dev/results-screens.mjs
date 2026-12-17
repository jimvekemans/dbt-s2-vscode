// Screenshots, DOM checks and a scroll benchmark of the Results harness, with headless Chrome over CDP.
// Usage: node dev/results-screens.mjs [outDir] [state,state,...] [theme,theme,...]
// Exits 1 when a check fails or the page logs an error.
import { spawn, spawnSync, execFileSync } from "node:child_process";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { pathToFileURL } from "node:url";

const ALL = "probe,narrow,cancelling,incrementalEmpty,traceIcon,detailJson,detailText,selection,zero,incremental,wide50,wide300,sizeLimit,idle,idleLive,offline,running,error,notSent,tableMissing,sourceMissing,rejected,cancelled,timedOut,connectionLost,run,runFailedOpen,runRefusedOpen,runRunningOpen,runWaitingOpen,runDone,runSelectionChanged,run100,queries2,queriesRunning,keepAliveOn,timedOutOffer,queries8";
const cacheRoot = process.env.DBT_S2_CACHE ?? path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache"), "dbt-s2");
const outDir = path.resolve(process.argv[2] ?? process.env.RESULTS_SCREENS_OUT ?? path.join(cacheRoot, "reports", "results-screens"));
const states = (process.argv[3] ?? ALL).split(",");
const themes = (process.argv[4] ?? "light,dark").split(",");
const [width, height] = (process.env.SCREEN_SIZE ?? "1280,420").split(",").map(Number);

const chrome = ["google-chrome-stable", "chromium", "chromium-browser", "google-chrome"].find((bin) => spawnSync("which", [bin]).status === 0);
if (!chrome) {
  console.error("No headless Chrome found (google-chrome-stable or chromium).");
  process.exit(1);
}
execFileSync(process.execPath, ["esbuild.mjs", "--dev", "--once"], { stdio: "ignore" });
fs.mkdirSync(outDir, { recursive: true });
const page = pathToFileURL(path.resolve("out/dev/results.html")).href;

const profile = fs.mkdtempSync(path.join(os.tmpdir(), "dbt-s2-results-chrome-"));
const browser = spawn(chrome, ["--headless=new", "--disable-gpu", "--hide-scrollbars", "--allow-file-access-from-files", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--force-prefers-reduced-motion", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const wsUrl = await new Promise((resolve, reject) => {
  let text = "";
  browser.stderr.on("data", (chunk) => {
    text += chunk;
    const match = /DevTools listening on (ws:\/\/\S+)/.exec(text);
    if (match) resolve(match[1]);
  });
  setTimeout(() => reject(new Error("Chrome did not start")), 15000);
});
const port = new URL(wsUrl).port;
const target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((t) => t.type === "page");

const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve) => (ws.onopen = resolve));
let next = 1;
const pending = new Map();
const consoleLines = [];
ws.onmessage = (event) => {
  const msg = JSON.parse(event.data);
  if (msg.id && pending.has(msg.id)) {
    const { resolve, reject } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
  } else if (msg.method === "Runtime.consoleAPICalled") {
    consoleLines.push({ level: msg.params.type, text: msg.params.args.map((a) => a.value ?? a.description ?? "").join(" ") });
  } else if (msg.method === "Runtime.exceptionThrown") {
    consoleLines.push({ level: "error", text: msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text });
  } else if (msg.method === "Log.entryAdded" && msg.params.entry.level === "error") {
    consoleLines.push({ level: "error", text: msg.params.entry.text });
  }
};
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
/** The cell's element, after scrolling across until the grid renders it. */
const CELL = `window.cellAt = async (r, c) => {
  const body = document.querySelector('.grid-body');
  for (let x = 0; x <= body.scrollWidth; x += 300) {
    const el = document.getElementById('r1-' + r + '-' + c);
    if (el) return el;
    body.scrollLeft = x;
    await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
  }
  return document.getElementById('r1-' + r + '-' + c);
};`;
const evaluate = async (expression) => (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result.value;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

await send("Runtime.enable");
await send("Log.enable");
await send("Page.enable");
await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });

let failures = 0;
const check = (ok, label, detail) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${label}${!ok && detail !== undefined ? `: ${detail}` : ""}`);
  if (!ok) failures++;
};

// DOM checks per state, run in the page after it settled. A fourth element "after" runs a check after the screenshot, "keyboard" too, after a real Tab key.
const CHECKS = {
  probe: [
    ["header is the server's text", `document.querySelector('.header').textContent`, (v) => v === "type_probe · default · 3 rows · 0.1 s"],
    ["the largest bigint unsigned keeps every digit", `(await cellAt(0, 10)).textContent`, (v) => v === "18446744073709551615"],
    ["a 30-digit decimal keeps every digit", `(await cellAt(0, 15)).textContent`, (v) => v === "123456789012345678901234567890.12345678"],
    ["NULL, empty string and the text NULL look different", `[(await cellAt(1, 25)).className, (await cellAt(2, 25)).className].join('|')`, (v) => /look-null/.test(v) && /look-empty/.test(v)],
    ["numbers are right-aligned in tabular figures", `(async () => { const s = getComputedStyle(await cellAt(0, 9)); return s.textAlign + ' ' + s.fontVariantNumeric; })()`, (v) => v === "right tabular-nums"],
    ["text is left-aligned", `getComputedStyle(await cellAt(0, 26)).textAlign`, (v) => v === "left" || v === "start"],
    ["headers show name and type", `(await cellAt(0, 10), document.querySelector('[role=columnheader][aria-colindex="11"]')?.innerText ?? "")`, (v) => String(v).replace(/\s+/g, " ") === "c_bigint_unsigned bigint unsigned"],
    ["a preview without a model node has no trace icon", `document.querySelectorAll('.trace-button').length`, (v) => v === 0],
    ["the grid is a table to a screen reader", `(() => { const g = document.querySelector('[role=grid]'); return g.getAttribute('aria-rowcount') + ',' + g.getAttribute('aria-colcount'); })()`, (v) => v === "4,43"],
  ],
  detailJson: [
    ["JSON is pretty in the detail pane", `document.querySelector('.detail-value').textContent`, (v) => String(v).startsWith('{\n  "a": 1,\n  "b": [\n    true,')],
    ["Escape closes the detail pane", `(() => { document.querySelector('.grid').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); return new Promise(r => setTimeout(() => r(!document.querySelector('.detail')), 50)); })()`, (v) => v === true, "after"],
  ],
  detailText: [["the whole 10,000-character value is shown", `document.querySelector('.detail-value').textContent.length`, (v) => v === 10000]],
  zero: [
    ["zero rows keep their headers", `document.querySelectorAll('[role=columnheader]').length`, (v) => v > 5],
    ["zero rows say so", `document.querySelector('.no-rows').textContent`, (v) => v === "No rows."],
  ],
  wide50: [["5,000 × 50: only the cells in view are in the DOM", `document.querySelectorAll('.cell').length`, (v) => v > 0 && v < 1500]],
  wide300: [["5,000 × 300: only the cells in view are in the DOM", `document.querySelectorAll('.cell').length`, (v) => v > 0 && v < 1500]],
  narrow: [
    ["at 600 px the header is whole: not cut, wrapped if needed", `(() => { const h = document.querySelector('.header'); return JSON.stringify([h.innerText, h.scrollWidth <= h.clientWidth, document.documentElement.clientWidth]); })()`, (v) => v === JSON.stringify(["paid · order_payments · default · 200 rows, more exist · 1.8 s", true, 600])],
  ],
  cancelling: [
    ["Cancel shows Cancelling… at once, disabled", `[...document.querySelectorAll('button')].filter(b => b.textContent === 'Cancelling…').map(b => b.disabled).join(',')`, (v) => v === "true,true"],
    ["the running line says Cancelling…", `document.querySelector('.elapsed').textContent`, (v) => String(v).startsWith("Cancelling… · ")],
  ],
  incrementalEmpty: [
    ["the empty incremental run says what it shows", `document.querySelector('.stale span').textContent`, (v) => v === "This is what the next incremental run would add to orders_incremental. Preview the full refresh to see the whole model."],
    ["Preview full refresh asks for the full refresh", `(() => { [...document.querySelectorAll('button')].find(b => b.textContent === 'Preview full refresh').click(); return JSON.stringify(window.posted.at(-1)); })()`, (v) => v === '{"type":"variant","variant":"fullRefresh"}', "after"],
  ],
  traceIcon: [
    ["the trace icon names the column", `document.querySelectorAll('.head-cell .trace-button')[1].getAttribute('title')`, (v) => v === "Trace amount to its sources and uses"],
    ["the trace icon posts the column's index", `(() => { document.querySelectorAll('.head-cell .trace-button')[1].click(); return JSON.stringify(window.posted.at(-1)); })()`, (v) => v === '{"type":"trace","column":1}'],
  ],
  run: [
    ["the header says which statement the run is at", `document.querySelector('.header').textContent`, (v) => v === "checks.sql · statement 5 of 6 · default"],
    ["each state has its word in the strip", `[...document.querySelectorAll('[role=tab]')].map(t => t.textContent).join('|')`, (v) => v === "1 · 200 rows|2 · 0 rows|3 · failed|4 · not sent|5 · running|6 · waiting"],
    ["an entry's tooltip is its line and its first line", `document.querySelector('[role=tab]').getAttribute('title')`, (v) => v === "line 3: select customer_id, count(*)…"],
    ["the first entry is open: its own header and its grid", `JSON.stringify([document.querySelector('[role=tab][aria-selected=true]').id, document.querySelector('.entry-header').textContent, !!document.querySelector('[role=grid]')])`, (v) => v === JSON.stringify(["entry-0", "checks.sql · line 3 · default · 200 rows, more exist · 0.4 s", true])],
    ["Cancel is offered while it runs", `[...document.querySelectorAll('button')].some(b => b.textContent === 'Cancel')`, (v) => v === true],
    ["only the open entry is a tab stop", `document.querySelectorAll('[role=tab][tabindex="0"]').length + '/' + document.querySelectorAll('[role=tab][tabindex="-1"]').length`, (v) => v === "1/5"],
    ["a click on the failed entry shows SingleStore's answer with its code and asks the host to show the statement", `(async () => { document.querySelectorAll('[role=tab]')[2].click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.problem').innerText, document.querySelector('[role=tab][aria-selected=true]').textContent]); })()`, (v) => v === JSON.stringify([{ type: "openEntry", index: 2 }, "Unknown column 'o.statuss' in 'field list' (SingleStore 1054)", "3 · failed"]), "after"],
  ],
  runFailedOpen: [
    ["the failed statement shows its message and no grid", `JSON.stringify([document.querySelector('.problem').innerText, !!document.querySelector('[role=grid]')])`, (v) => v === JSON.stringify(["Unknown column 'o.statuss' in 'field list' (SingleStore 1054)", false])],
  ],
  runRefusedOpen: [
    ["the refused statement says why it was not sent", `document.querySelector('.problem').innerText`, (v) => v === "Not sent: this statement starts with CREATE. dbt S2 only sends SELECT."],
  ],
  runRunningOpen: [
    ["the running statement shows that it runs", `document.querySelector('.entry-panel .elapsed').textContent.startsWith('Running · ')`, (v) => v === true],
  ],
  runWaitingOpen: [
    ["a statement that waits says so", `document.querySelector('.entry-panel').innerText`, (v) => v === "Waiting for the statements before it."],
  ],
  runDone: [
    ["the done header is the golden's", `document.querySelector('.header').textContent`, (v) => v === "checks.sql · 6 statements · default · 4 succeeded · 1 failed · 1 not sent · 2.4 s"],
    ["the run that ended offers Rerun and no Cancel", `[...document.querySelectorAll('.toolbar button')].map(b => b.textContent).filter(t => t === 'Rerun' || t === 'Cancel').join(',')`, (v) => v === "Rerun"],
  ],
  runSelectionChanged: [
    ["Rerun is disabled, and says why", `(() => { const b = [...document.querySelectorAll('.toolbar button')].find(b => b.textContent === 'Rerun'); return JSON.stringify([b.disabled, b.title]); })()`, (v) => v === JSON.stringify([true, "The file changed since this run. Press Shift+Enter to run again."])],
    ["a click on it sends nothing", `(() => { const before = window.posted.length; [...document.querySelectorAll('.toolbar button')].find(b => b.textContent === 'Rerun').click(); return window.posted.length === before; })()`, (v) => v === true],
    ["the Rows selector is disabled with the same words", `(() => { const l = document.querySelector('.toolbar .limit'); return JSON.stringify([l.querySelector('select').disabled, l.title]); })()`, (v) => v === JSON.stringify([true, "The file changed since this run. Press Shift+Enter to run again."])],
  ],
  run100: [
    ["a hundred entries are a hundred tabs", `document.querySelectorAll('[role=tab]').length`, (v) => v === 100],
    ["a refused statement is not sent, one the run never reached is not run", `(() => { const t = [...document.querySelectorAll('[role=tab]')]; return t[7].textContent + '|' + t[91].textContent; })()`, (v) => v === "8 · not sent|92 · not run"],
    ["the strip scrolls sideways and stays one row", `(() => { const s = document.querySelector('.strip'); return JSON.stringify([s.scrollWidth > s.clientWidth * 4, s.getBoundingClientRect().height < 50]); })()`, (v) => v === "[true,true]"],
    ["the rows keep room under the strip", `(() => { const g = document.querySelector('.grid, .no-rows, .problem'); return g ? Math.round(g.getBoundingClientRect().height) : 0; })()`, (v) => v > 100],
    ["the open entry is in view in the strip", `(() => { const s = document.querySelector('.strip').getBoundingClientRect(); const t = document.querySelector('[role=tab][aria-selected=true]').getBoundingClientRect(); return t.left >= s.left - 1 && t.right <= s.right + 1; })()`, (v) => v === true],
    ["the arrow keys move between entries and Enter opens one", `(async () => { const t = document.querySelector('[role=tab][aria-selected=true]'); t.focus(); t.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })); await new Promise(r => setTimeout(r, 50)); const next = document.activeElement; next.click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([next.id, window.posted.at(-1)]); })()`, (v) => v === JSON.stringify(["entry-42", { type: "openEntry", index: 42 }]), "after"],
  ],
  queries2: [
    ["two queries show the row of tabs: a tab each, the title and how it stands", `[...document.querySelectorAll('.query-tabs [role=tab]')].map(t => t.textContent).join('|')`, (v) => v === "type_probe · done|customer_orders · failed"],
    ["the open tab is the first, and the only tab stop of the row", `JSON.stringify([document.querySelector('.query-tabs [role=tab][aria-selected=true]').id, document.querySelectorAll('.query-tabs [role=tab][tabindex="0"]').length, document.querySelectorAll('.query-tabs [role=tab][tabindex="-1"]').length])`, (v) => v === JSON.stringify(["query-q1", 1, 1])],
    ["the tabs are one row, in a tab list that has a name and a panel", `(() => { const l = document.querySelector('.query-tabs'); const p = document.querySelector('.query-panel'); return JSON.stringify([l.getAttribute('role'), l.getAttribute('aria-label'), l.getBoundingClientRect().height < 40, p.getAttribute('role'), p.getAttribute('aria-labelledby')]); })()`, (v) => v === JSON.stringify(["tablist", "Queries", true, "tabpanel", "query-q1"])],
    ["each tab has a close button with a name", `[...document.querySelectorAll('.qtab-close')].map(b => b.getAttribute('aria-label')).join('|')`, (v) => v === "Close type_probe|Close customer_orders"],
    ["a tab says in words how it stands, and its screen reader name says which one of how many", `JSON.stringify([document.querySelectorAll('.query-tabs [role=tab]')[1].getAttribute('title'), document.querySelectorAll('.query-tabs [role=tab]')[1].getAttribute('aria-label')])`, (v) => v === JSON.stringify(["customer_orders: failed", "Query 2 of 2, customer_orders: failed"])],
    ["Keep alive is a switch of its own, off, with the title of the plan and the real limit", `(() => { const b = document.querySelector('.toolbar [role=switch]'); return JSON.stringify([b.tagName, b.getAttribute('aria-checked'), b.textContent, b.title]); })()`, (v) => v === JSON.stringify(["BUTTON", "false", "Keep alive", "Not stopped at the time limit (60 s). It runs until it ends, you cancel it, or dbt S2 goes offline."])],
    ["the switch shows a ring when the keyboard has the focus on it", `(() => { const b = document.querySelector('.toolbar [role=switch]'); b.focus(); const s = getComputedStyle(b); return [s.outlineStyle, s.outlineWidth].join(' '); })()`, (v) => v === "solid 1px", "keyboard"],
    ["a click on the second tab asks the host to show it, and its failure appears", `(async () => { document.querySelectorAll('.query-tabs [role=tab]')[1].click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.problem').innerText, document.querySelector('.query-tabs [role=tab][aria-selected=true]').id]); })()`, (v) => v === JSON.stringify([{ type: "selectQuery", id: "q2" }, "Unknown column 'o.statuss' in 'field list' (SingleStore 1054)", "query-q2"]), "after"],
    ["the switch flips and posts its new state", `(async () => { const b = document.querySelector('.toolbar [role=switch]'); b.click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.toolbar [role=switch]').getAttribute('aria-checked')]); })()`, (v) => v === JSON.stringify([{ type: "keepAlive", on: true }, "true"]), "after"],
    ["closing the open tab asks the host, which opens the neighbour; with one query left the row is gone", `(async () => { document.querySelector('.qtab.open .qtab-close').click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelectorAll('.query-tabs').length, document.querySelector('.header').textContent.startsWith('type_probe')]); })()`, (v) => v === JSON.stringify([{ type: "closeQuery", id: "q2" }, 0, true]), "after"],
  ],
  queriesRunning: [
    ["the running tabs carry a ring, the one that ended unseen a dot", `[...document.querySelectorAll('.query-tabs .qtab')].map(t => t.querySelector('.spin') ? 'ring' : t.querySelector('.dot') ? 'dot' : 'none').join(',')`, (v) => v === "ring,ring,dot"],
    ["a tab counts its seconds, a run of statements says which one it is at", `[...document.querySelectorAll('.query-tabs [role=tab]')].map(t => t.textContent).join('|')`, (v) => /^order_payments\.paid · 1\d s\|checks\.sql · 5 of 6 · 3\d s\|stg_orders · done$/.test(v)],
    ["a query that ended while another was open says so until it is opened", `(() => { const t = document.querySelectorAll('.query-tabs .qtab')[2]; return JSON.stringify([t.classList.contains('unseen'), t.querySelector('[role=tab]').getAttribute('aria-label')]); })()`, (v) => v === JSON.stringify([true, "Query 3 of 3, stg_orders: done, not looked at since it ended"])],
    ["the running line says that the limit stops it, and when", `document.querySelector('.query-panel .state .elapsed').textContent`, (v) => /^Running · 1\d s · stops at 60 s$/.test(v)],
    ["Cancel is offered, and Keep alive is off", `JSON.stringify([[...document.querySelectorAll('.toolbar button')].some(b => b.textContent === 'Cancel'), document.querySelector('.toolbar [role=switch]').getAttribute('aria-checked')])`, (v) => v === JSON.stringify([true, "false"])],
    ["Keep alive on, while it runs, posts at once and the line says it is kept alive", `(async () => { document.querySelector('.toolbar [role=switch]').click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.query-panel .state .elapsed').textContent.replace(/\\d+ s/, 'N s')]); })()`, (v) => v === JSON.stringify([{ type: "keepAlive", on: true }, "Running · N s · kept alive"]), "after"],
    ["Keep alive off again counts the limit from now: the line shows the moment it really stops, later than 60 s", `(async () => { document.querySelector('.toolbar [role=switch]').click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.query-panel .state .elapsed').textContent]); })()`, (v) => { const [message, line] = JSON.parse(v); return message.on === false && /^Running · 1\d s · stops at 7\d s$/.test(line); }, "after"],
  ],
  keepAliveOn: [
    ["a query kept alive says so beside its time", `document.querySelector('.query-panel .state .elapsed').textContent`, (v) => /^Running · 1 min 0[5-9] s · kept alive$/.test(v)],
    ["the switch is on", `document.querySelector('.toolbar [role=switch]').getAttribute('aria-checked')`, (v) => v === "true"],
    ["its tab counts a minute and more, and carries the ring", `JSON.stringify([document.querySelector('.query-tabs [role=tab]').textContent.replace(/0\\d s/, '0N s'), !!document.querySelector('.query-tabs .qtab .spin')])`, (v) => v === JSON.stringify(["order_payments · 1 min 0N s", true])],
    ["Keep alive off: the limit counts from the switch, so the line says 125 s or so, not 60 s", `(async () => { document.querySelector('.toolbar [role=switch]').click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.query-panel .state .elapsed').textContent]); })()`, (v) => { const [message, line] = JSON.parse(v); return message.on === false && /^Running · 1 min 0\d s · stops at 12\d s$/.test(line); }, "after"],
  ],
  timedOutOffer: [
    ["the problem says what stopped it and how to run it without the limit", `document.querySelector('.problem p').textContent`, (v) => v === "Stopped after 60 s, the time limit in dbtS2.live.timeoutSeconds. The statement was cancelled on the server. Switch Keep alive on in the Results panel to run it without the limit."],
    ["the tab says that it timed out", `document.querySelector('.query-tabs [role=tab]').textContent`, (v) => v === "customer_orders · timed out"],
    ["the offer is a button of the problem", `[...document.querySelectorAll('.problem button')].map(b => b.textContent + ':' + b.disabled).join('|')`, (v) => v === "Run again without the time limit:false"],
    ["the switch is off before it is used", `document.querySelector('.toolbar [role=switch]').getAttribute('aria-checked')`, (v) => v === "false"],
    ["the offer asks the host to run it again without the limit, and the run is kept alive", `(async () => { [...document.querySelectorAll('.problem button')].find(b => b.textContent === 'Run again without the time limit').click(); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([window.posted.at(-1), document.querySelector('.toolbar [role=switch]').getAttribute('aria-checked'), document.querySelector('.query-panel .state .elapsed').textContent.replace(/[\\d.]+ s/, 'N s')]); })()`, (v) => v === JSON.stringify([{ type: "rerunKeptAlive" }, "true", "Running · N s · kept alive"]), "after"],
  ],
  queries8: [
    ["eight queries are eight tabs, each with its word", `[...document.querySelectorAll('.query-tabs [role=tab]')].map(t => t.textContent.replace(/ · (\\d+ min \\d+ s|[\\d.]+ s)$/, ' · T')).join('|')`, (v) => v === "stg_orders · done|order_payments.paid · T|checks.sql · 6 statements · done|customer_orders · timed out|daily_revenue_by_region_and_sales_channel · failed|checks.sql (2) · 5 of 6 · T|stg_payments · cancelled|Untitled-1:14 · done"],
    ["the row is one line that scrolls sideways", `(() => { const r = document.querySelector('.query-tabs'); const tops = new Set([...r.querySelectorAll('.qtab')].map(t => Math.round(t.getBoundingClientRect().top))); return JSON.stringify([r.scrollWidth > r.clientWidth * 1.5, r.getBoundingClientRect().height < 40, tops.size]); })()`, (v) => v === JSON.stringify([true, true, 1])],
    ["the open tab, the last, is in view", `(() => { const r = document.querySelector('.query-tabs').getBoundingClientRect(); const t = document.querySelector('.qtab.open').getBoundingClientRect(); return t.left >= r.left - 1 && t.right <= r.right + 1; })()`, (v) => v === true],
    ["a long name is cut at the tab's width, and its tooltip still says it whole", `(() => { const t = document.querySelectorAll('.query-tabs [role=tab]')[4]; const w = t.closest('.qtab').getBoundingClientRect().width; return JSON.stringify([w <= 281, t.getAttribute('title')]); })()`, (v) => v === JSON.stringify([true, "daily_revenue_by_region_and_sales_channel: failed"])],
    ["every running tab has a ring, and only those", `[...document.querySelectorAll('.query-tabs .qtab')].map(t => (t.querySelector('.spin') ? 1 : 0) + ':' + (t.classList.contains('state-running') ? 1 : 0)).join(',')`, (v) => v === "0:0,1:1,0:0,0:0,0:0,1:1,0:0,0:0"],
    ["the toolbar and the rows keep room in a panel this low", `Math.round(document.querySelector('.query-panel').getBoundingClientRect().height)`, (v) => v > 150],
    ["the arrow keys move between tabs and Delete closes the one that has the focus", `(async () => { const t = document.querySelector('.query-tabs [role=tab][aria-selected=true]'); t.focus(); t.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true })); await new Promise(r => setTimeout(r, 50)); const prev = document.activeElement; prev.dispatchEvent(new KeyboardEvent('keydown', { key: 'Delete', bubbles: true })); await new Promise(r => setTimeout(r, 200)); return JSON.stringify([prev.id, window.posted.at(-1)]); })()`, (v) => v === JSON.stringify(["query-q7", { type: "closeQuery", id: "q7" }]), "after"],
  ],
  tableMissing: [["the command is in a copyable block", `document.querySelector('.command code').textContent`, (v) => v === "dbt run --select stg_customers"]],
  incremental: [["the variant toggle shows both versions", `[...document.querySelectorAll('.segmented .button')].map(b => b.textContent).join('|')`, (v) => v === "incremental run|full refresh"]],
};

const SIZES = { narrow: [600, 420], queriesRunning: [900, 300], queries8: [600, 260] };
const files = [];
for (const state of states) {
  for (const theme of themes) {
    consoleLines.length = 0;
    const [w, h] = SIZES[state] ?? [width, height];
    await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: false });
    await send("Page.navigate", { url: `${page}?theme=${theme}&state=${state}` });
    await sleep(state.startsWith("wide") ? 1500 : state.startsWith("detail") || state === "selection" ? 1200 : 700);
    await evaluate(CELL);
    const checks = CHECKS[state] ?? [];
    // Checks that change the page run after the screenshot.
    for (const [label, expression, ok, when] of checks) {
      if (when === "after" || when === "keyboard" || theme !== themes[0]) continue;
      const value = await evaluate(`(async () => ${expression})()`);
      check(ok(value), `${state}: ${label}`, JSON.stringify(value)?.slice(0, 200));
      if (expression.includes("cellAt")) await evaluate("document.querySelector('.grid-body').scrollLeft = 0");
    }
    const shot = await send("Page.captureScreenshot", { format: "png" });
    const file = path.join(outDir, `${state}-${theme}.png`);
    fs.writeFileSync(file, Buffer.from(shot.data, "base64"));
    files.push(file);
    for (const [label, expression, ok, when] of checks) {
      if ((when !== "after" && when !== "keyboard") || theme !== themes[0]) continue;
      // The page must have seen the keyboard for :focus-visible to show a ring on a script's focus: press a real Tab.
      if (when === "keyboard") {
        for (const type of ["keyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
        await sleep(50);
      }
      const value = await evaluate(expression);
      check(ok(value), `${state}: ${label}`, JSON.stringify(value));
    }
    const errors = consoleLines.filter((l) => l.level === "error" || l.level === "warning");
    check(errors.length === 0, `${state}-${theme}: no console errors`, errors.map((e) => e.text).join("\n"));
  }
}

// The Lineage view, 600 px wide, a model without neighbours: the note must not cover the node.
await send("Emulation.setDeviceMetricsOverride", { width: 600, height: 420, deviceScaleFactor: 1, mobile: false });
for (const theme of themes) {
  consoleLines.length = 0;
  await send("Page.navigate", { url: `${pathToFileURL(path.resolve("out/dev/index.html")).href}?theme=${theme}&state=lonely` });
  await sleep(1500);
  const overlap = await evaluate(`(() => {
    const note = document.querySelector('.lonely');
    if (!note) return 'no note';
    const n = note.getBoundingClientRect();
    const hit = [...document.querySelectorAll('.react-flow__node')].some((e) => { const r = e.getBoundingClientRect(); return r.left < n.right && n.left < r.right && r.top < n.bottom && n.top < r.bottom; });
    return hit ? 'overlaps a node' : 'clear';
  })()`);
  if (theme === themes[0]) check(overlap === "clear", "lineage, narrow, no neighbours: the note does not cover the node", overlap);
  const shotFile = path.join(outDir, `lineage-lonely-narrow-${theme}.png`);
  fs.writeFileSync(shotFile, Buffer.from((await send("Page.captureScreenshot", { format: "png" })).data, "base64"));
  files.push(shotFile);
}
await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });

// Scrolling: frame times while scrolling down and across the two big pages.
for (const state of ["wide50", "wide300"]) {
  consoleLines.length = 0;
  await send("Page.navigate", { url: `${page}?theme=dark&state=${state}&bench=1` });
  for (let i = 0; i < 40 && !consoleLines.some((l) => l.text.startsWith("[bench]")); i++) await sleep(250);
  const line = consoleLines.find((l) => l.text.startsWith("[bench]"));
  console.log(line ? line.text : `[bench] ${state}: no result`);
  const p95 = Number(/p95 ([\d.]+) ms/.exec(line?.text ?? "")?.[1] ?? Infinity);
  check(p95 < 34, `${state}: 95% of frames under 34 ms while scrolling`, p95);
}

console.log(`\n${files.length} screenshots in ${outDir}`);
ws.close();
browser.kill();
fs.rmSync(profile, { recursive: true, force: true });
process.exit(failures === 0 ? 0 : 1);
