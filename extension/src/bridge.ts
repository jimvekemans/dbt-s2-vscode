// Messages between the extension host and the Lineage webview, and the panel's notices.
// Shared by both bundles: no `vscode` import here.
import type { TextRange } from "./generated/TextRange";

import type { GraphPayload } from "./generated/GraphPayload";
import { NO_LINEAGE_ERROR } from "./generated/methods";
import type { NoLineage } from "./generated/NoLineage";

export interface GraphRequest {
  /** Unique id or model name of the centre. */
  node: string;
  column: string | null;
  upstream: number;
  downstream: number;
}

export type NoticeActionId = "installPackages" | "showLog" | "showProblems" | "restart" | "reindex" | "serverSetting" | "retry";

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
  /** `range`: the place to select, such as where a column's transformation is written. */
  | { type: "open"; uri: string; range?: TextRange }
  | { type: "action"; action: NoticeActionId };

const ACTIONS: readonly NoticeActionId[] = ["installPackages", "showLog", "showProblems", "restart", "reindex", "serverSetting", "retry"];

const isPosition = (value: unknown): value is TextRange["start"] =>
  typeof value === "object" &&
  value !== null &&
  Number.isSafeInteger((value as { line?: unknown }).line) &&
  Number.isSafeInteger((value as { character?: unknown }).character) &&
  (value as { line: number }).line >= 0 &&
  (value as { character: number }).character >= 0;

/** A range of a file as the server gives it: two positions, the end not before the start. */
function readRange(value: unknown): TextRange | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const { start, end } = value as { start?: unknown; end?: unknown };
  if (!isPosition(start) || !isPosition(end)) return undefined;
  if (end.line < start.line || (end.line === start.line && end.character < start.character)) return undefined;
  return { start: { line: start.line, character: start.character }, end: { line: end.line, character: end.character } };
}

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
    case "open": {
      if (typeof msg.uri !== "string" || !/^file:\/\//.test(msg.uri) || msg.uri.length > 4096) return undefined;
      if (msg.range === undefined) return { type: "open", uri: msg.uri };
      const range = readRange(msg.range);
      return range ? { type: "open", uri: msg.uri, range } : undefined;
    }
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
  | { cause: "noLineage"; noLineage: NoLineage }
  | { cause: "indexing"; models: number }
  | { cause: "packages" }
  | { cause: "downloading" }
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
    case "noLineage":
      return noticeForNoLineage(failure.noLineage);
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
    case "downloading":
      return {
        tone: "progress",
        title: "Downloading the dbt S2 server…",
        body: "This happens once after an install or an update. The lineage appears here as soon as it is ready.",
        actions: [],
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

function noticeForNoLineage(noLineage: NoLineage): Notice {
  const file = noLineage.file ?? "This file";
  const showLog: NoticeAction = { id: "showLog", label: "Show log" };
  switch (noLineage.reason) {
    case "indexing":
      return noticeFor({ cause: "indexing", models: 0 });
    case "projectNotRead":
      return {
        tone: "error",
        title: "The project could not be read",
        body: noLineage.message,
        actions: [{ id: "reindex", label: "Read the project again", primary: true }, showLog],
      };
    case "disabled":
      return { tone: "info", title: `${file} is turned off`, body: noLineage.message, actions: [] };
    case "notInProject":
      return { tone: "info", title: `${file} is not a model`, body: noLineage.message, actions: [] };
    case "loadFailed":
      return {
        tone: "warning",
        title: `dbt could not read ${file}`,
        body: noLineage.message,
        actions: [{ id: "showProblems", label: "Show problems", primary: true }, showLog],
      };
    case "notCompiled":
      return {
        tone: "warning",
        title: `${file} did not compile`,
        body: noLineage.message,
        actions: [{ id: "showProblems", label: "Show problems", primary: true }, showLog],
      };
  }
}

/** Why the file has no lineage, when a request failed for that reason. */
export function noLineageOf(error: unknown): NoLineage | undefined {
  const e = (error ?? {}) as { code?: unknown; data?: unknown };
  if (e.code !== NO_LINEAGE_ERROR || typeof e.data !== "object" || e.data === null) return undefined;
  const data = e.data as Partial<NoLineage>;
  return typeof data.reason === "string" && typeof data.message === "string" ? (data as NoLineage) : undefined;
}
