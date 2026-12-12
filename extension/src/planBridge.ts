// The plan diagram: what the panel sends its webview and what the webview may ask back.
// Shared by both bundles: no `vscode` import here.

import type { PlanResult } from "./generated/PlanResult";
import type { PlanStep } from "./generated/PlanStep";
import type { TextRange } from "./generated/TextRange";
import { fillText, PLAN_TEXT } from "./planCards";

export type PlanView =
  | { kind: "plan"; planKind: "explain" | "profile"; header: string; steps: PlanStep[] }
  | { kind: "message"; text: string; working: boolean };

export type PlanHostMessage = { type: "view"; view: PlanView } | { type: "select"; key: string };

export type PlanWebviewMessage =
  | { type: "ready" }
  | { type: "profile" }
  | { type: "openRaw" }
  | { type: "open"; uri: string; range: TextRange };

/** `Query Plan · customer_orders`, or `… · customer_orders.paid` for a CTE. */
export function panelTitle(result: Pick<PlanResult, "model" | "cte">): string {
  return fillText(PLAN_TEXT.title, { model: result.cte ? `${result.model}.${result.cte}` : result.model });
}

export function viewOf(result: PlanResult): PlanView {
  if (result.outcome === "plan") return { kind: "plan", planKind: result.kind, header: result.header, steps: result.steps };
  return { kind: "message", text: result.problem?.message ?? result.header, working: false };
}

/** The webview may open only a place the plan on screen holds: what it posts is checked against what was posted to it. */
export function isPlanLocation(view: PlanView | undefined, uri: string, range: TextRange): boolean {
  if (view?.kind !== "plan") return false;
  const same = (a: TextRange, b: TextRange) =>
    a.start.line === b.start.line && a.start.character === b.start.character && a.end.line === b.end.line && a.end.character === b.end.character;
  return view.steps.some((step) => step.location !== null && step.location.uri === uri && same(step.location.range, range));
}

const isIndex = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 0;

function parseRange(raw: unknown): TextRange | undefined {
  const range = raw as { start?: Record<string, unknown>; end?: Record<string, unknown> } | null;
  const [start, end] = [range?.start, range?.end];
  if (!start || !end) return undefined;
  if (![start.line, start.character, end.line, end.character].every(isIndex)) return undefined;
  return range as TextRange;
}

/** Validates what the webview posts; anything else is dropped. */
export function parsePlanMessage(raw: unknown): PlanWebviewMessage | undefined {
  if (typeof raw !== "object" || raw === null) return undefined;
  const msg = raw as Record<string, unknown>;
  switch (msg.type) {
    case "ready":
    case "profile":
    case "openRaw":
      return { type: msg.type };
    case "open": {
      const range = parseRange(msg.range);
      return typeof msg.uri === "string" && msg.uri !== "" && range ? { type: "open", uri: msg.uri, range } : undefined;
    }
    default:
      return undefined;
  }
}
