// A stand-in for the VS Code webview API: answers the Modified app with views of its own.
// URL parameters: theme=light|dark|hc, state=<one of STATES below>.

import type { ModifiedHostMessage, ModifiedView, ModifiedWebviewMessage, NoticeWhy, RowView } from "../src/modifiedText";

const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;
const log = (...args: unknown[]) => console.log("[mock]", ...args);

const row = (kind: RowView["kind"], name: string, reasons: string[], file: string, outcome: string | null = null, buildable = true): RowView => ({
  kind,
  name,
  reasons,
  file,
  outcome,
  buildable,
  command: buildable && kind === "model" ? [`dbt build --select ${name}`] : null,
});

const MIN = 60_000;
const HOUR = 60 * MIN;
const now = Date.now();
const CHAIN = "dbt build --select state:modified+,+state:modified --state artifacts";
const NO_MANIFEST = "dbt S2: there is no manifest.json in artifacts, the folder to compare with. Run dbt into it first, or choose another folder.";
const BASE: ModifiedView = {
  project: "live_shop",
  since: [
    { id: "checkpoint:refs/dbt-s2/checkpoints/2", label: "Checkpoint 2026-12-12 14:03:12", at: now - 3 * HOUR },
    { id: "checkpoint:refs/dbt-s2/checkpoints/1", label: "Checkpoint 2026-12-11 09:30:41", at: now - 30 * HOUR },
    { id: "mergeBase", label: "Merge-base with origin/main", at: null },
  ],
  sinceId: "checkpoint:refs/dbt-s2/checkpoints/2",
  sinceAt: now - 3 * HOUR,
  state: { path: "artifacts", manifest: "manifest.json of 2026-12-12 13:50", hasManifest: true, manifestAt: now - 12 * MIN },
  mode: "none",
  verb: "build",
  scope: "modified",
  preview: { lines: ["dbt build --select stg_orders orders report"], refusal: null },
  drawer: false,
  count: 3,
  loading: false,
  body: {
    kind: "result",
    rows: [
      row("source", "raw.orders", ["properties"], "models/sources.yml", null, false),
      row("model", "stg_orders", ["template", "properties"], "models/staging/stg_orders.sql", "built in 1.2 s · 14:02"),
      row("model", "orders", ["macro cents"], "models/marts/orders.sql", "failed after 3.4 s · 13:58"),
      row("model", "report", ["added"], "models/marts/report.sql"),
      row("test", "orders_are_positive", ["template"], "tests/orders_are_positive.sql"),
      row("model", "old_report", ["deleted"], "models/old_report.sql", null, false),
    ],
    inChain: [row("model", "audit", [], "models/marts/audit.sql")],
    notes: [{ file: "dbt_project.yml", text: "The project settings changed: configs, vars and hooks can change any node, and only dbt can tell which." }],
    otherFiles: ["README.md", "docs/overview.md"],
  },
};

const MANY = Array.from({ length: 40 }, (_, at) =>
  row(at % 7 === 0 ? "seed" : "model", `stg_table_${String(at).padStart(2, "0")}`, at % 3 === 0 ? ["template", "properties"] : ["macro upper_status"], `models/staging/stg_table_${String(at).padStart(2, "0")}.sql`, at % 4 === 0 ? "built in 0.8 s · 14:0" + (at % 10) + (at % 8 === 0 ? " · changed since" : "") : null),
);

const notice = (text: string, why: NoticeWhy, detail?: string): ModifiedView["body"] => ({ kind: "notice", text, why, detail });
const bare = (body: ModifiedView["body"]): ModifiedView => ({ ...BASE, since: [], sinceId: null, sinceAt: null, preview: null, count: 0, body });

const STATES: Record<string, () => ModifiedView> = {
  rows: () => BASE,
  // The command, with the drawer open: the two steps of a clone, and the chain.
  clone: () => ({
    ...BASE,
    mode: "clone",
    drawer: true,
    preview: {
      lines: ["dbt clone --select 1+stg_orders 1+orders 1+report --exclude stg_orders orders report --state artifacts", "dbt build --select stg_orders orders report"],
      refusal: null,
    },
  }),
  chain: () => ({
    ...BASE,
    mode: "clone",
    scope: "chain",
    drawer: true,
    preview: { lines: ["dbt clone --select 1+stg_orders 1+orders 1+report 1+audit --exclude state:modified+,+state:modified --state artifacts", CHAIN], refusal: null },
  }),
  defer: () => ({ ...BASE, mode: "defer", verb: "test", preview: { lines: ["dbt test --select stg_orders orders report --defer --state artifacts"], refusal: null } }),
  // No manifest.json: the state warns, and the server refuses.
  refused: () => ({
    ...BASE,
    mode: "defer",
    state: { path: "artifacts", manifest: "no manifest.json", hasManifest: false, manifestAt: null },
    preview: { lines: [], refusal: NO_MANIFEST },
  }),
  // A manifest older than the checkpoint: the list and Chain can differ.
  stale: () => ({ ...BASE, scope: "chain", state: { ...BASE.state, manifest: "manifest.json of 2026-12-11 09:14", manifestAt: now - 29 * HOUR } }),
  nothing: () => bare(notice("Nothing changed since Checkpoint 2026-12-12 14:03:12.", "nothing")),
  nocheckpoint: () => bare(notice("No checkpoint yet. Create one: what you change from then on is listed here.", "noCheckpoint")),
  nobase: () => bare(notice("No checkpoint yet. Create one: what you change from then on is listed here.", "noCheckpoint", "No base branch found (origin/HEAD, origin/main, origin/master, main, master). Name one in the setting dbtS2.modified.baseRef to compare with it.")),
  nogit: () => bare(notice("This project is not in a git repository. The Modified tab compares the working tree with a checkpoint, and needs git.", "noGit")),
  noproject: () => bare(notice("Open a dbt project to see what changed in it.", "noProject")),
  failed: () => bare(notice("The changes could not be read. git add failed: fatal: unable to create '.git/index.lock': File exists.", "failed")),
  indexing: () => ({ ...BASE, preview: null, body: notice("dbt S2 is still indexing the project. The list follows.", "indexing") }),
  loading: () => ({ ...BASE, loading: true }),
  // Only a source changed: nothing to build, and the run bar says so.
  sourceonly: () => ({
    ...BASE,
    count: 0,
    preview: null,
    drawer: true,
    body: { kind: "result", rows: [row("source", "raw.orders", ["properties"], "models/sources.yml", null, false)], inChain: [], notes: [], otherFiles: [] },
  }),
  many: () => ({ ...BASE, count: MANY.length, body: { ...(BASE.body as Extract<ModifiedView["body"], { kind: "result" }>), rows: MANY } }),
};

// ?scroll=N scrolls the tab by N pixels once it has drawn, to look at the sticky header.
const scrollBy = Number(params.get("scroll") ?? 0);
if (scrollBy > 0) setTimeout(() => void (document.querySelector(".scroll") as HTMLElement | null)?.scrollTo(0, scrollBy), 300);

let current: ModifiedView = (STATES[params.get("state") ?? "rows"] ?? STATES.rows)();

function show(view: ModifiedView): void {
  current = view;
  const message: ModifiedHostMessage = { type: "view", view };
  window.postMessage(message, "*");
}

(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => ({
  postMessage(message: ModifiedWebviewMessage) {
    log(message);
    ((window as unknown as { posted?: ModifiedWebviewMessage[] }).posted ??= []).push(message);
    switch (message.type) {
      case "ready":
        setTimeout(() => show(current), 0);
        break;
      case "mode":
        show({ ...current, mode: message.mode });
        break;
      case "verb":
        show({ ...current, verb: message.verb });
        break;
      case "scope":
        show({ ...current, scope: message.scope });
        break;
      case "drawer":
        show({ ...current, drawer: message.open });
        break;
      case "since":
        show({ ...current, sinceId: message.id });
        break;
      case "refresh":
        show({ ...current, loading: true });
        setTimeout(() => show({ ...current, loading: false }), 600);
        break;
      default:
        break;
    }
  },
});
