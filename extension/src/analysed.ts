// What the server said about the newest text of each open document. No `vscode` import: unit-tested.

import type { TextAnalysedOutcome as TextOutcome } from "./generated/TextAnalysedOutcome";
import type { TextAnalysedParams } from "./generated/TextAnalysedParams";

/** The status bar tooltip's line for a file, if its outcome needs one. */
export function outcomeLine(outcome: TextOutcome | undefined): string | undefined {
  switch (outcome) {
    case "jinjaIncomplete":
      return "SQL checks wait until the Jinja of this file is complete.";
    case "tookTooLong":
      return "SQL checks of this file are paused: working out its Jinja took too long.";
    case "failed":
      return "The checks of this file stopped unexpectedly. dbt S2: Show Log has the reason.";
    default:
      return undefined;
  }
}

export class AnalysedTexts {
  /** `lined`: the outcome the tooltip line follows; `waitingForProject` keeps a Jinja line, not `failed`. */
  private readonly last = new Map<string, { version: number; outcome: TextOutcome; lined: TextOutcome | undefined }>();

  /** Keeps the newest outcome of a file; true when its tooltip line changed. */
  note(params: TextAnalysedParams): boolean {
    const known = this.last.get(params.uri);
    if (known && params.version < known.version) return false;
    const keep = params.outcome === "waitingForProject" && known?.lined !== "failed";
    const lined = keep ? known?.lined : params.outcome;
    this.last.set(params.uri, { version: params.version, outcome: params.outcome, lined });
    return outcomeLine(lined) !== outcomeLine(known?.lined);
  }

  /** Forgets a closed file; true when it had a tooltip line. */
  closed(uri: string): boolean {
    const had = this.line(uri) !== undefined;
    this.last.delete(uri);
    return had;
  }

  outcome(uri: string): TextOutcome | undefined {
    return this.last.get(uri)?.outcome;
  }

  version(uri: string): number | undefined {
    return this.last.get(uri)?.version;
  }

  line(uri: string): string | undefined {
    return outcomeLine(this.last.get(uri)?.lined);
  }
}

/** The compiled views to fetch again: those of a model whose newest text was analysed. */
export function compiledViewsToRefresh(params: TextAnalysedParams, views: readonly { view: string; model: string }[]): string[] {
  return params.outcome === "current" ? views.filter((v) => v.model === params.uri).map((v) => v.view) : [];
}
