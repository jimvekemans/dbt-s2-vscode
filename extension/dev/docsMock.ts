// A stand-in for the VS Code webview API: answers the Documentation app with views of its own.
// URL parameters: theme=light|dark|hc, state=<one of STATES below>.
// In the console: `docsHarness.show("wide")` looks at another model, as the editor would, to see that a draft is kept per model.

import { changesOf, noticeView, saveRefusal, withSaved, type DocsHostMessage, type DocsView, type DocsWebviewMessage } from "../src/docsText";
import type { DocColumn } from "../src/generated/DocColumn";
import type { ModelDocs } from "../src/generated/ModelDocs";

const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;
const log = (...args: unknown[]) => console.log("[mock]", ...args);

const ROOT = "file:///work/live_shop";
const range = { start: { line: 4, character: 2 }, end: { line: 31, character: 0 } };

const column = (name: string, dataType: string | null, description: string, state: DocColumn["state"], tests: string[] = [], readOnly = false): DocColumn => ({
  name,
  dataType,
  description,
  state,
  tests,
  readOnly,
});

const BASE: ModelDocs = {
  node: "model.live_shop.orders",
  name: "orders",
  kind: "model",
  materialization: "table",
  tags: ["finance", "daily"],
  uri: `${ROOT}/models/marts/orders.sql`,
  entry: { uri: `${ROOT}/models/marts/orders.yml`, range },
  writesTo: "models/marts/orders.yml",
  createsFile: false,
  description: "One row per order, with what the customer paid and when it shipped.",
  descriptionReadOnly: false,
  columns: [
    column("id", "bigint", "The order's key.", "described", ["unique", "not_null"]),
    column("customer_id", "bigint", "The customer who placed it.", "described", ["not_null", "relationships"]),
    column("status", "varchar(32)", "Where the order is: placed, shipped or returned.", "described", ["accepted_values"]),
    column("amount", "decimal(18,2)", "", "listed"),
    column("currency", "char(3)", "", "notInYaml"),
    column("placed_at", "datetime", "When the customer pressed Buy.", "described"),
    column("shipped_at", "datetime", "", "listed"),
    column("legacy_flag", null, "Dropped in 2025; the warehouse still has it.", "notReturned"),
  ],
  tests: ["dbt_utils.unique_combination_of_columns"],
  parents: [
    { name: "stg_orders", kind: "model", uri: `${ROOT}/models/staging/stg_orders.sql` },
    { name: "raw.orders", kind: "source", uri: `${ROOT}/models/staging/sources.yml` },
    { name: "country_codes", kind: "seed", uri: `${ROOT}/seeds/country_codes.csv` },
    { name: "raw.payments", kind: "source", uri: null },
  ],
  children: [
    { name: "report", kind: "model", uri: `${ROOT}/models/marts/report.sql` },
    { name: "revenue_daily", kind: "model", uri: `${ROOT}/models/marts/revenue_daily.sql` },
  ],
  notEditable: null,
  stale: false,
};

const WORDS = ["order", "customer", "payment", "shipment", "region", "channel", "discount", "tax", "warehouse", "carrier"];
const WIDE_COLUMNS: DocColumn[] = Array.from({ length: 60 }, (_, at) => {
  const name = `${WORDS[at % WORDS.length]}_${["id", "name", "total", "date", "code", "flag"][at % 6]}${at >= 10 ? `_${at}` : ""}`;
  const described = at % 5 < 2;
  const state: DocColumn["state"] = at === 58 ? "notInYaml" : at === 59 ? "notReturned" : described ? "described" : "listed";
  const type = ["bigint", "varchar(64)", "decimal(18,2)", "datetime", "char(3)", "tinyint"][at % 6];
  return column(name, type, described ? `The ${name.replace(/_/g, " ")} as the source system sends it.` : "", state, at % 6 === 0 ? ["not_null"] : []);
});

const WIDE: ModelDocs = {
  ...BASE,
  node: "model.live_shop.order_lines_wide",
  name: "order_lines_wide",
  materialization: "incremental",
  tags: ["finance"],
  uri: `${ROOT}/models/marts/order_lines_wide.sql`,
  entry: { uri: `${ROOT}/models/marts/marts.yml`, range },
  writesTo: "models/marts/marts.yml",
  description: "",
  columns: WIDE_COLUMNS,
  tests: [],
};

// The widest a save can be: 2,000 columns. To see that typing stays quick.
const HUGE: ModelDocs = {
  ...WIDE,
  node: "model.live_shop.events",
  name: "events",
  uri: `${ROOT}/models/marts/events.sql`,
  columns: Array.from({ length: 2000 }, (_, at) => column(`event_${at}`, ["bigint", "varchar(64)", "datetime"][at % 3], at % 4 === 0 ? `What event ${at} says.` : "", at % 4 === 0 ? "described" : "listed")),
};

const NO_ENTRY: ModelDocs = {
  ...BASE,
  node: "model.live_shop.customer_keys",
  name: "customer_keys",
  uri: `${ROOT}/models/marts/customer_keys.sql`,
  entry: null,
  writesTo: "models/marts/customer_keys.yml",
  createsFile: true,
  description: "",
  tags: [],
  columns: [column("customer_id", "bigint", "", "notInYaml"), column("first_order_at", "datetime", "", "notInYaml"), column("key", "varchar(64)", "", "notInYaml")],
  tests: [],
  parents: [{ name: "customers", kind: "model", uri: `${ROOT}/models/marts/customers.sql` }],
  children: [],
};

const READ_ONLY: ModelDocs = {
  ...BASE,
  node: "model.live_shop.invoices",
  name: "invoices",
  uri: `${ROOT}/models/marts/invoices.sql`,
  description: "Invoices as billed. See the finance glossary for how a line is priced.",
  descriptionReadOnly: true,
  columns: [
    column("id", "bigint", "The invoice's key.", "described", ["unique"]),
    column("billed_to", "varchar(128)", "Who pays: the legal name, as in the contract.", "described", [], true),
    column("total", "decimal(18,2)", "The amount due, tax included.", "described", [], true),
    column("due_at", "date", "", "listed"),
  ],
};

const NOT_EDITABLE: ModelDocs = {
  ...BASE,
  node: "model.live_shop.refunds",
  name: "refunds",
  uri: `${ROOT}/models/marts/refunds.sql`,
  notEditable: "The columns of refunds are written in brackets ([id, amount]) in refunds.yml, and dbt S2 does not rewrite them. Edit the file.",
};

const STATES: Record<string, () => DocsView> = {
  model: () => ({ kind: "docs", docs: BASE }),
  // No entry yet: a save writes a new file.
  noentry: () => ({ kind: "docs", docs: NO_ENTRY }),
  // 60 columns: the filter and the toggle.
  wide: () => ({ kind: "docs", docs: WIDE }),
  huge: () => ({ kind: "docs", docs: HUGE }),
  readonly: () => ({ kind: "docs", docs: READ_ONLY }),
  noteditable: () => ({ kind: "docs", docs: NOT_EDITABLE }),
  stale: () => ({ kind: "docs", docs: { ...BASE, stale: true } }),
  nocolumns: () => ({ kind: "docs", docs: { ...BASE, columns: [], parents: [], children: [], tests: [] } }),
  // A save the server refuses: the drafts stay, and the sentence says why.
  saverefused: () => ({ kind: "docs", docs: BASE }),
  notamodel: () => noticeView("notAModel"),
  notanentry: () => noticeView("notAnEntry"),
  scratch: () => noticeView("scratch", { canConvert: true }),
  scratchplain: () => noticeView("scratch"),
  noeditor: () => noticeView("noEditor"),
  noproject: () => noticeView("noProject"),
  indexing: () => noticeView("indexing"),
  serverdown: () => noticeView("serverDown"),
  failed: () => noticeView("failed", { detail: "dbt S2: the server answered with an error: invalid model." }),
};

const requested = params.get("state") ?? "model";
let current: DocsView = (STATES[requested] ?? STATES.model)();
const refuses = requested === "saverefused";

function show(view: DocsView): void {
  current = view;
  const message: DocsHostMessage = { type: "view", view };
  window.postMessage(message, "*");
}

const reply = (node: string, ok: boolean, message: string) => window.postMessage({ type: "saved", node, ok, message } satisfies DocsHostMessage, "*");

// The state a real webview keeps for a reload: kept per tab here.
const STORE = "dbt-s2-docs-harness";
const mock = {
  postMessage(message: DocsWebviewMessage) {
    log(message);
    ((window as unknown as { posted?: DocsWebviewMessage[] }).posted ??= []).push(message);
    switch (message.type) {
      case "ready":
        setTimeout(() => show(current), 0);
        break;
      case "refresh":
        setTimeout(() => show(current), 200);
        break;
      case "save": {
        const docs = current.kind === "docs" ? current.docs : undefined;
        const request = { node: message.node, ...(message.description === undefined ? {} : { description: message.description }), columns: message.columns };
        const refusal = docs ? saveRefusal(docs, request) : "The model on screen is not the one these descriptions are for. Nothing was saved.";
        setTimeout(() => {
          if (docs === undefined || refusal !== null) return reply(message.node, false, refusal ?? "");
          if (refuses) return reply(message.node, false, "The entry of orders is written as { name: orders, … }, which dbt S2 does not rewrite. Edit the file.");
          const wrote = changesOf(docs, { description: request.description, columns: new Map(request.columns.map((each) => [each.name, each.description])) });
          const count = (wrote?.columns.length ?? 0) + (wrote?.description === undefined ? 0 : 1);
          reply(message.node, true, `Wrote ${count} ${count === 1 ? "description" : "descriptions"} to ${docs.writesTo}.`);
          // The server's own view follows a little later: the entry is there now, in the file the save wrote.
          setTimeout(() => {
            const saved = withSaved(docs, request);
            show({ kind: "docs", docs: docs.entry === null ? { ...saved, entry: { uri: `${ROOT}/${docs.writesTo}`, range }, createsFile: false } : saved });
          }, 350);
        }, 450);
        break;
      }
      default:
        break;
    }
  },
  getState: () => JSON.parse(sessionStorage.getItem(STORE) ?? "null") ?? undefined,
  setState: (state: unknown) => sessionStorage.setItem(STORE, JSON.stringify(state)),
};

(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => mock;
(window as unknown as { docsHarness: unknown }).docsHarness = { show: (state: string) => show((STATES[state] ?? STATES.model)()), states: Object.keys(STATES) };
