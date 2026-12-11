// What a user reads about live mode: the status bar, the consent prompt, notices.
// Only type imports, so `dev/smoke-live.mjs` can load this file with Node's type stripping.

import type { CheckResult } from "./generated/CheckResult";
import type { ConnectionState } from "./generated/ConnectionState";
import type { ConnectionTarget } from "./generated/ConnectionTarget";
import type { GoLiveParams } from "./generated/GoLiveParams";
import type { StatusParams } from "./generated/StatusParams";
import type { SyncCatalogResult } from "./generated/SyncCatalogResult";

type Ready = Extract<ConnectionTarget, { kind: "ready" }>;

/** Rounded down, so anything short of all reads below 100.0%. */
export function percent(share: number): string {
  return `${(Math.floor(share * 1000) / 10).toFixed(1)}%`;
}

function count(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}

function listWords(items: string[]): string {
  return items.length <= 1 ? items.join("") : `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

/** The key of a consent: the target, profile and database may change under it. */
export function consentKey(target: Pick<Ready, "host" | "port" | "user">): string {
  return JSON.stringify([target.host.toLowerCase(), String(target.port), target.user]);
}

export function isConsented(accepted: readonly string[], target: Ready): boolean {
  return accepted.includes(consentKey(target));
}

export function withConsent(accepted: readonly string[], target: Ready): string[] {
  return isConsented(accepted, target) ? [...accepted] : [...accepted, consentKey(target)];
}

/** Names the host, port and user the user said yes to; the server refuses another. */
export function goLiveParams(target: Pick<Ready, "host" | "port" | "user">, driverPath?: string): GoLiveParams {
  const params: GoLiveParams = { accepted: { host: target.host, port: target.port, user: target.user } };
  if (driverPath) params.driverPath = driverPath;
  return params;
}

/** A modal shows `message` as its title and `detail` below it. */
export function consentPrompt(target: Ready): { message: string; detail: string; button: string } {
  return {
    message: `Go live on ${target.host}:${target.port} as ${target.user}?`,
    detail: [
      `Target ${target.target} of profile ${target.profile}, database ${target.database}.`,
      "dbt S2 only sends read-only statements: the SELECT you preview, check, explain or profile, and column lists from information_schema. It runs your SELECT as written, including any functions it calls. Everything it sends is kept in the statement log.",
      "The password comes from your dbt profile. dbt S2 does not store or show it.",
    ].join("\n\n"),
    button: "Go live",
  };
}

export function missingVariablesText(variables: string[]): string {
  const verb = variables.length === 1 ? "is" : "are";
  return `Cannot go live: the dbt profile needs ${listWords(variables)}, which ${verb} not set. dbt S2 reads variables from your shell, .env, .devcontainer/.env and the file in dbtS2.envFile.`;
}

/** Why going live cannot start, or undefined when it can. */
export function refusalText(target: ConnectionTarget): string | undefined {
  switch (target.kind) {
    case "ready":
      return undefined;
    case "needsVariables":
      return target.variables.length > 0 ? missingVariablesText(target.variables) : target.message;
    case "notSingleStore":
      return target.message;
  }
}

/** What a project that was live does after dbt S2 restarted its server: connect again, or stay offline for this reason. */
export type Resume = { kind: "resume" } | { kind: "stay-offline"; message: string } | { kind: "other-target" };

/**
 * Live again only on the target it was live on (`liveOn`; `now` is the one the restarted server resolved), and only where
 * the user said yes to: the same host, port and user, as going live asks them. Another target is the user's choice and
 * stays offline, with nothing said.
 */
export function resumeDecision(accepted: readonly string[], target: ConnectionTarget, project: string, liveOn: string | null, now: string | null): Resume {
  if (liveOn === null || liveOn !== now || (target.kind === "ready" && target.target !== liveOn)) return { kind: "other-target" };
  if (target.kind !== "ready") return { kind: "stay-offline", message: refusalText(target) ?? "" };
  if (isConsented(accepted, target)) return { kind: "resume" };
  return {
    kind: "stay-offline",
    message: `dbt S2 stays offline after restarting ${project}: its profile now connects to ${target.host}:${target.port} as ${target.user}, which you did not say yes to. Go live to be asked.`,
  };
}

export function syncNotice(sync: SyncCatalogResult): string {
  const tables = `${sync.found.toLocaleString("en-US")} of ${count(sync.tablesAsked, "table")} found`;
  return `Warehouse columns read: ${tables}. ${percent(sync.certainWithWarehouse)} of columns are now traced with certainty (${percent(sync.certainFromYaml)} from YAML alone).`;
}

export function syncReportTitle(project: string): string {
  return `Warehouse columns: ${project}`;
}

export const NOT_LIVE = "dbt S2 is offline. Go live first: the warehouse is only read while live.";

const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const SIX_DAYS = 6 * 24 * 60 * 60;

/** `readAt` is local time as the server writes it: `2026-12-07 09:12`. */
export function columnsAsOf(readAt: string, ageSeconds: number | null): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}:\d{2})/.exec(readAt);
  if (!match) return `Source columns as of ${readAt}.`;
  const [, year, month, day, time] = match;
  if (ageSeconds !== null && ageSeconds > SIX_DAYS) {
    return `Source columns as of ${Number(day)} ${MONTHS[Number(month) - 1]} ${year} ${time}.`;
  }
  const weekday = new Date(Date.UTC(Number(year), Number(month) - 1, Number(day))).getUTCDay();
  return `Source columns as of ${WEEKDAYS[weekday]} ${time}.`;
}

function connectionWords(connection: ConnectionState): string {
  switch (connection.phase) {
    case "offline":
      return "offline";
    case "connecting":
      return "connecting…";
    case "live":
      return connection.target ? `live (${connection.target})` : "live";
    case "failed":
      return "go live failed";
  }
}

export interface StatusView {
  /** Status bar text, with `$(icon)` names. */
  text: string;
  background?: "warning" | "error";
  /** Plain-text paragraphs for the tooltip. */
  paragraphs: string[];
}

export function describeStatus(status: StatusParams): StatusView {
  const connection = status.connection;
  const where = connectionWords(connection);
  const models = count(status.models, "model");
  const certain = `${percent(status.certainShare)} certain`;
  let text: string;
  let background: StatusView["background"];
  switch (status.phase) {
    case "indexing":
      text = `$(sync~spin) dbt S2 · reading${status.models > 0 ? ` ${status.models.toLocaleString("en-US")} models` : ""} · ${where}`;
      break;
    case "ready":
      text = `$(check) dbt S2 · ${models} · ${certain} · ${where}`;
      break;
    case "stale":
      text = `$(history) dbt S2 · ${models} · out of date · ${where}`;
      break;
    case "packagesMissing":
      text = "$(package) dbt S2 · packages missing";
      background = "warning";
      break;
    case "error":
      text = "$(error) dbt S2 · error";
      background = "error";
      break;
  }
  const lively = status.phase === "indexing" || status.phase === "ready" || status.phase === "stale";
  if (lively && connection.phase === "connecting") text = text.replace(/^\$\([^)]+\)/, "$(loading~spin)");
  if (lively && connection.phase === "failed") text = text.replace(/^\$\([^)]+\)/, "$(warning)");

  const paragraphs = [status.message];
  if (status.phase === "ready" || status.phase === "stale") {
    paragraphs.push(`${percent(status.certainShare)} of columns are traced with certainty.`);
    if (status.certainShare < 1 && connection.phase === "offline") {
      paragraphs.push("Going live reads the missing source columns from the warehouse.");
    }
  }
  if (connection.phase === "offline") paragraphs.push("Offline: no warehouse connection is used.");
  else if (connection.message) paragraphs.push(connection.message);
  if (connection.columnsReadAt) paragraphs.push(columnsAsOf(connection.columnsReadAt, connection.columnsAgeSeconds));
  if (connection.conversionLevel) paragraphs.push(`The warehouse converts at level ${connection.conversionLevel}.`);
  return { text, background, paragraphs };
}

/** After Check Model: what SingleStore said, in one line. */
export function checkNotice(result: CheckResult): string {
  switch (result.outcome) {
    case "clean":
      return `${result.model}: SingleStore accepts it: ${count(result.columns.length, "column")}.`;
    case "cancelled":
      return `${result.model}: the check was replaced by a newer one.`;
    default:
      return `${result.model}: ${result.message ?? "SingleStore did not accept it."}`;
  }
}
