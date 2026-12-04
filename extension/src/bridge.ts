// Messages between the extension host and the Lineage webview, and the panel's notices.
// Shared by both bundles: no `vscode` import here.

import type { GraphPayload } from "./generated/GraphPayload";

export interface GraphRequest {
  /** Unique id or model name of the centre. */
  node: string;
  column: string | null;
  upstream: number;
  downstream: number;
}

export type NoticeActionId = "installPackages" | "showLog" | "restart" | "reindex" | "serverSetting" | "retry";

export interface NoticeAction {
  id: NoticeActionId;
  label: string;
  primary?: boolean;
}

export interface Notice {
  tone: "info" | "progress" | "warning" | "error";
  title: string;
  body: string;
  actions: NoticeAction[];
}

export type PanelState =
  | { kind: "loading" }
  | { kind: "graph"; graph: GraphPayload; request: GraphRequest }
  | { kind: "notice"; notice: Notice };

export type HostMessage = { type: "state"; state: PanelState };

export type WebviewMessage =
  | { type: "ready" }
  | { type: "request"; request: GraphRequest }
  | { type: "open"; uri: string }
  | { type: "action"; action: NoticeActionId };

const ACTIONS: readonly NoticeActionId[] = ["installPackages", "showLog", "restart", "reindex", "serverSetting", "retry"];

function isHops(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 50;
}

/** Validates what the webview posts; anything else is dropped. */
export function parseWebviewMessage(raw: unknown): WebviewMessage | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const msg = raw as Record<string, unknown>;
  switch (msg.type) {
    case "ready":
      return { type: "ready" };
    case "open":
      return typeof msg.uri === "string" && /^file:\/\//.test(msg.uri) ? { type: "open", uri: msg.uri } : undefined;
    case "action":
      return ACTIONS.includes(msg.action as NoticeActionId) ? { type: "action", action: msg.action as NoticeActionId } : undefined;
    case "request": {
      const r = msg.request as Record<string, unknown> | undefined;
      if (!r || typeof r.node !== "string" || r.node === "") return undefined;
      if (r.column !== null && typeof r.column !== "string") return undefined;
      if (!isHops(r.upstream) || !isHops(r.downstream)) return undefined;
      return { type: "request", request: { node: r.node, column: r.column as string | null, upstream: r.upstream, downstream: r.downstream } };
    }
    default:
      return undefined;
  }
}

export type Failure =
  | { cause: "noEditor" }
  | { cause: "notModel"; file: string }
  | { cause: "disabled"; file: string }
  | { cause: "orphan"; file: string }
  | { cause: "indexing"; models: number }
  | { cause: "packages" }
  | { cause: "noServer"; problem: string }
  | { cause: "serverError"; message: string };

/** What the panel says, and offers, when there is no graph to show. */
export function noticeFor(failure: Failure): Notice {
  switch (failure.cause) {
    case "noEditor":
      return {
        tone: "info",
        title: "Open a model to see its lineage",
        body: "The panel follows the model in the active editor: the models it reads from and the models that read from it.",
        actions: [],
      };
    case "notModel":
      return {
        tone: "info",
        title: `${failure.file} is not a model`,
        body: "Lineage is shown for the models, seeds and snapshots of the project. Open one of those to see where its columns come from.",
        actions: [],
      };
    case "disabled":
      return {
        tone: "info",
        title: `${failure.file} is turned off`,
        body: "This model has enabled: false, so dbt does not build it and it has no lineage. Turn it on to trace it.",
        actions: [],
      };
    case "orphan":
      return {
        tone: "warning",
        title: `No lineage for ${failure.file}`,
        body: "It is turned off (enabled: false in its config or YAML), or dbt could not read its Jinja. The log shows dbt's message; fix it and save to try again.",
        actions: [{ id: "showLog", label: "Show log", primary: true }],
      };
    case "indexing":
      return {
        tone: "progress",
        title: "Reading the project…",
        body:
          failure.models > 0
            ? `${failure.models.toLocaleString("en-US")} models so far. The lineage appears here as soon as it is ready.`
            : "The lineage appears here as soon as it is ready. A first read of a large project can take a little while.",
        actions: [],
      };
    case "packages":
      return {
        tone: "warning",
        title: "This project's packages are not installed",
        body: "Lineage needs the packages listed in packages.yml. Installing downloads them into dbt_packages, as dbt deps does.",
        actions: [
          { id: "installPackages", label: "Install packages", primary: true },
          { id: "showLog", label: "Show log" },
        ],
      };
    case "noServer":
      return {
        tone: "error",
        title: "The dbt S2 server is not available",
        body: failure.problem,
        actions: [
          { id: "serverSetting", label: "Set server path", primary: true },
          { id: "restart", label: "Try again" },
        ],
      };
    case "serverError":
      return {
        tone: "error",
        title: "Lineage could not be loaded",
        body: failure.message,
        actions: [
          { id: "retry", label: "Try again", primary: true },
          { id: "showLog", label: "Show log" },
          { id: "restart", label: "Restart server" },
        ],
      };
  }
}

const REQUEST_FAILED = -32803;
const INVALID_PARAMS = -32602;

/** Sorts a failed `dbtS2/neighbourhood` request by what the panel should say. */
export function classifyRequestError(error: unknown): "indexing" | "noMatch" | "other" {
  const e = (error ?? {}) as { code?: unknown; message?: unknown };
  const message = typeof e.message === "string" ? e.message : "";
  if (e.code === REQUEST_FAILED && /still indexing/i.test(message)) return "indexing";
  if (e.code === INVALID_PARAMS && /no model matches/i.test(message)) return "noMatch";
  return "other";
}

/** A model file that turns itself off with `enabled=false` in its config call. */
export function looksDisabled(sql: string): boolean {
  return /\bconfig\s*\([^)]*\benabled\s*=\s*false\b/is.test(sql);
}
