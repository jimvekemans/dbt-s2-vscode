// A stand-in for the VS Code webview API: answers the Sources app with lists and plans of its own.
// URL parameters: theme=light|dark|hc, state=<one of STATES below>.

import type { MissingSource } from "../src/generated/MissingSource";
import type { SourceFile } from "../src/generated/SourceFile";
import { finalSource, sourcesToAdd } from "../src/sourcesText";
import { chosenItems, noticeView, previewFile, type Choices, type SourcesHostMessage, type SourcesList, type SourcesView, type SourcesWebviewMessage } from "../src/sourcesView";

const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;
const log = (...args: unknown[]) => console.log("[mock]", ...args);

const ROOT = "file:///work/edw";
const at = (file: string, line: number) => ({ uri: `${ROOT}/${file}`, range: { start: { line, character: 5 }, end: { line, character: 30 } } });

const call = (source: string, table: string, readers: number, file: string | null = null): MissingSource => ({
  kind: "undeclaredCall",
  source,
  table,
  database: null,
  readBy: Array.from({ length: Math.min(readers, 3) }, (_, i) => at(`models/dv/${table}_${i}.sql`, 3 + i)),
  readers,
  suggestedFile: file,
  knownColumns: 0,
});

const hand = (database: string, table: string, columns: number, file: string | null = null): MissingSource => ({
  kind: "handWrittenTable",
  source: database,
  table,
  database,
  readBy: [at(`models/marts/${table}.sql`, 7)],
  readers: 1,
  suggestedFile: file,
  knownColumns: columns,
});

const RDV = "models/sources/sources_edw_dv_rdv.yml";
const RDV_TEXT = [
  "version: 2",
  "",
  "sources:",
  "  - name: edw_dv_rdv",
  "    database: edw_dv_rdv",
  "    schema: edw_dv_rdv",
  "    tables:",
  "      - name: hub_cursist",
  "      - name: hub_opleiding",
  "      - name: lnk_cursist_opleiding",
  "",
].join("\n");

const MANY_TABLES = [
  "lks_ami_cursins_actuelehis",
  "lks_ami_cursins_actuelehis_ah",
  "lks_ami_oplcontr_burger",
  "lks_ami_oplcontr_oe",
  "lks_ami_opltraject_burger",
  "lnk_cursins_actuelehis",
  "lnk_oplcontr_burger",
  "sat_cursist_details",
  "sat_cursist_status",
  "sat_opleiding_details",
  "sat_opltraject_status",
  "sat_oplcontr_details",
  "hub_oplcontr",
  "hub_opltraject",
  "lnk_opltraject_oplcontr",
];

const FILES: SourceFile[] = [
  { file: RDV, sources: ["edw_dv_rdv"] },
  { file: "models/sources/sources_raw.yml", sources: ["raw_shop", "raw_crm"] },
];

const TEXTS: Record<string, string> = { [RDV]: RDV_TEXT, "models/sources/sources_raw.yml": "version: 2\n\nsources:\n  - name: raw_shop\n    tables:\n      - name: orders\n  - name: raw_crm\n    tables:\n      - name: contacts\n" };

function list(items: MissingSource[], more: Partial<SourcesList> = {}): SourcesView {
  return { kind: "list", list: { session: 1, project: "edw", items, sourceFiles: FILES, newFile: "models/sources.yml", ticks: { kind: "all" }, waiting: null, typeFirst: false, ...more } };
}

const STATES: Record<string, () => SourcesView> = {
  many: () => list(MANY_TABLES.map((table, i) => call("edw_dv_rdv", table, 1 + (i % 4), RDV))),
  mixed: () =>
    list([
      call("edw_dv_rdv", "lks_ami_cursins_actuelehis", 2, RDV),
      call("edw_dv_rdv", "lnk_oplcontr_burger", 1, RDV),
      hand("raw_shop", "refunds", 4, "models/sources/sources_raw.yml"),
      hand("raw_shop", "payments", 6, "models/sources/sources_raw.yml"),
      hand("finance_db", "ledger", 0),
    ]),
  one: () => list([hand("other_db", "ledger", 0)], { ticks: { kind: "named", keys: [] } }),
  typed: () => list([call("edw_dv_rdv", "sat_cursist_details", 1, RDV)], { ticks: { kind: "none" }, typeFirst: true }),
  waiting: () => list([hand("other_db", "ledger", 3)], { waiting: "Convert to dbt Model goes on once these tables are declared." }),
  fresh: () => ({ kind: "list", list: { session: 1, project: "shop", items: [call("shop", "orders", 2), call("shop", "customers", 1)], sourceFiles: [], newFile: "models/sources.yml", ticks: { kind: "all" }, waiting: null, typeFirst: false } }),
  none: () => list([]),
  indexing: () => noticeView("indexing"),
  failed: () => noticeView("failed", "dbt S2: the request dbtS2/missingSources failed: the server stopped."),
  noProject: () => noticeView("noProject"),
};

let shown: SourcesView = (STATES[params.get("state") ?? "many"] ?? STATES.many)();

const send = (message: SourcesHostMessage) => window.postMessage(message, "*");

/** What the server would write: the tables at the end of their source's `tables:`, or a new file. */
function planned(choices: Choices): SourcesHostMessage {
  const items = shown.kind === "list" ? shown.list.items : [];
  const chosen = chosenItems(items, choices) ?? [];
  const names = new Map(Object.entries(choices.names));
  const toAdd = sourcesToAdd(chosen, names, new Map(Object.entries(choices.files))) ?? [];
  if (toAdd.some((item) => item.source === "refuse")) return { type: "planned", session: 1, seq: 0, answer: { outcome: "refused", message: "models/sources/sources_raw.yml writes its sources in brackets; dbt S2 does not rewrite it." } };
  const byFile = new Map<string, typeof toAdd>();
  for (const item of toAdd) byFile.set(item.file, [...(byFile.get(item.file) ?? []), item]);
  const files = [...byFile].map(([file, adds]) => {
    const text = TEXTS[file];
    const lines = adds.map((item) => `      - name: ${item.table}`).join("\n") + "\n";
    if (text === undefined) {
      const sources = [...new Set(adds.map((item) => item.source))];
      const body = `version: 2\n\nsources:\n${sources.map((source) => `  - name: ${source}\n    tables:\n${adds.filter((item) => item.source === source).map((item) => `      - name: ${item.table}`).join("\n")}`).join("\n")}\n`;
      return previewFile(file, `${ROOT}/${file}`, true, "", [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: body }]);
    }
    const end = text.split("\n").length - 1;
    return previewFile(file, `${ROOT}/${file}`, false, text, [{ range: { start: { line: end, character: 0 }, end: { line: end, character: 0 } }, newText: lines }]);
  });
  const title = toAdd.length === 1 ? `Declare ${toAdd[0].source}.${toAdd[0].table} in ${toAdd[0].file}` : `Declare ${toAdd.length} tables in ${byFile.size === 1 ? [...byFile.keys()][0] : `${byFile.size} files`}`;
  return { type: "planned", session: 1, seq: 0, answer: { outcome: "changes", title, files } };
}

const mock = {
  postMessage(message: SourcesWebviewMessage) {
    log("posted", message);
    switch (message.type) {
      case "ready":
        send({ type: "view", view: shown });
        return;
      case "plan": {
        const answer = planned(message.choices);
        setTimeout(() => send({ ...answer, seq: message.seq } as SourcesHostMessage), 120);
        return;
      }
      case "declare": {
        const items = shown.kind === "list" ? shown.list.items : [];
        const chosen = chosenItems(items, message.choices) ?? [];
        const names = new Map(Object.entries(message.choices.names));
        const hands = chosen.filter((item) => item.kind === "handWrittenTable").length;
        setTimeout(() => {
          send({ type: "declared", session: 1, ok: true, message: `Declared ${chosen.length} tables in ${Object.values(message.choices.files)[0] ?? "a file"}.`, useSource: hands > 0 ? `Use source() in ${hands} models` : null });
          if (shown.kind === "list") {
            const keep = shown.list.items.filter((item) => !chosen.includes(item));
            shown = { kind: "list", list: { ...shown.list, items: keep, waiting: null } };
            send({ type: "view", view: shown });
          }
          log("declared under", [...new Set(chosen.map((item) => finalSource(item, names)))]);
        }, 300);
        return;
      }
      default:
        return;
    }
  },
};

(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => mock;
(window as unknown as { sourcesHarness: unknown }).sourcesHarness = {
  show: (state: string) => {
    shown = (STATES[state] ?? STATES.many)();
    send({ type: "view", view: shown });
  },
  states: Object.keys(STATES),
};
