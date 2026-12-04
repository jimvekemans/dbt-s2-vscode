// A stand-in for the VS Code webview API: answers the Lineage app from a synthetic fixture.
// URL parameters: theme=light|dark|hc, state=model|column|indexing|notModel|disabled|orphan|packages|noServer|serverError|noEditor|lonely|loading.

import { noticeFor, type Failure, type GraphRequest, type HostMessage, type PanelState, type WebviewMessage } from "../src/bridge";
import type { GraphPayload } from "../src/generated/GraphPayload";
import fixture from "./fixture.json";

const data = fixture as unknown as { model: GraphPayload; columns: Record<string, GraphPayload> };
const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;

const send = (state: PanelState) => window.postMessage({ type: "state", state } satisfies HostMessage, "*");
const log = (...args: unknown[]) => console.log("[mock]", ...args);

/** The path of any column: the fixture's when it has one, else a plain copy through each side. */
function columnGraph(node: string, column: string): GraphPayload {
  if (node === data.model.centre && data.columns[column]) return data.columns[column];
  const centre = data.model.nodes.find((n) => n.id === node) ?? data.model.nodes[0];
  const own = data.model.nodes.find((n) => n.id === node)?.columns.find((c) => c.name === column);
  const up = data.model.nodes.find((n) => n.distance < 0)!;
  const down = data.model.nodes.find((n) => n.distance > 0 && !n.problem)!;
  return {
    centre: centre.id,
    column,
    stale: false,
    nodes: [
      { ...up, columns: [{ name: column, dataType: own?.dataType ?? null, coverage: "traced", note: null }] },
      { ...centre, distance: 0, columns: [own ?? { name: column, dataType: null, coverage: "traced", note: null }] },
      { ...down, columns: [{ name: column, dataType: own?.dataType ?? null, coverage: "traced", note: null }] },
    ],
    edges: [
      { kind: "column", from: { node: up.id, column }, to: { node: centre.id, column }, label: "copied" },
      { kind: "column", from: { node: centre.id, column }, to: { node: down.id, column }, label: "copied" },
    ],
  };
}

function modelGraph(node: string): GraphPayload {
  if (node === data.model.centre) return data.model;
  const centre = data.model.nodes.find((n) => n.id === node)!;
  return {
    centre: node,
    column: null,
    stale: false,
    nodes: [
      { ...centre, distance: 0 },
      { ...data.model.nodes.find((n) => n.id === data.model.centre)!, distance: centre.distance < 0 ? 1 : -1, columns: [] },
    ],
    edges: [
      centre.distance < 0
        ? { kind: "model", from: { node, column: null }, to: { node: data.model.centre, column: null }, label: "" }
        : { kind: "model", from: { node: data.model.centre, column: null }, to: { node, column: null }, label: "" },
    ],
  };
}

function answer(request: GraphRequest): void {
  send({ kind: "loading" });
  setTimeout(() => {
    const graph = request.column ? columnGraph(request.node, request.column) : modelGraph(request.node);
    send({ kind: "graph", graph, request: { ...request, node: graph.centre } });
  }, 180);
}

const failures: Record<string, Failure> = {
  noEditor: { cause: "noEditor" },
  notModel: { cause: "notModel", file: "schema.yml" },
  disabled: { cause: "disabled", file: "legacy_orders.sql" },
  orphan: { cause: "orphan", file: "orders_by_week.sql" },
  indexing: { cause: "indexing", models: 412 },
  packages: { cause: "packages" },
  noServer: {
    cause: "noServer",
    problem: "The dbt S2 server (dbt-s2) was not found: it is not bundled with this extension and not on PATH. Set dbtS2.server.path to its location.",
  },
  serverError: { cause: "serverError", message: "The server stopped while answering. The log has the details." },
};

function initial(): void {
  const state = params.get("state") ?? "model";
  const base: GraphRequest = { node: data.model.centre, column: null, upstream: 1, downstream: 1 };
  if (failures[state]) send({ kind: "notice", notice: noticeFor(failures[state]) });
  else if (state === "loading") send({ kind: "loading" });
  else if (state === "column") send({ kind: "graph", graph: data.columns.amount_total, request: { ...base, column: "amount_total" } });
  else if (state === "lonely") {
    const centre = data.model.nodes.find((n) => n.id === data.model.centre)!;
    send({ kind: "graph", graph: { ...data.model, nodes: [centre], edges: [] }, request: base });
  } else send({ kind: "graph", graph: data.model, request: base });
}

let saved: unknown;
(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => ({
  postMessage(message: WebviewMessage) {
    log(message);
    if (message.type === "ready") setTimeout(initial, 0);
    else if (message.type === "request") answer(message.request);
  },
  getState: () => saved,
  setState: (state: unknown) => {
    saved = state;
  },
});
