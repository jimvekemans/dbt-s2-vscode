// The getting-started tour's buttons that need a model: which command each runs, and which model of the project
// to open first. No `vscode` import: unit-tested.

import { REFACTOR_FILE_COMMAND } from "./generated/methods";

/**
 * A step of the tour that works on a model: the button's own command (a walkthrough ticks a step off for the command
 * its button ran, so each step has one) and the command it ends in.
 */
export const TOUR_STEPS = {
  compiled: { command: "dbtS2.tourCompiledSql", then: "dbtS2.openCompiledSql" },
  lineage: { command: "dbtS2.tourLineage", then: "dbtS2.showLineage" },
  refactor: { command: "dbtS2.tourRefactor", then: REFACTOR_FILE_COMMAND },
} as const;

export type TourStep = keyof typeof TOUR_STEPS;

export const NO_TOUR_MODEL = "dbt S2: this project has no model to try it on. Add one under models/ and click again.";

export interface TourCandidate {
  path: string;
  text: string;
}

/**
 * How well a model shows the tour off: refs are what lineage draws and compiled SQL resolves, Jinja is what
 * compiling expands, and a short file fits on a screen.
 */
export function tourScore(text: string): number {
  const refs = (text.match(/\b(?:ref|source)\s*\(/g) ?? []).length;
  const jinja = (text.match(/\{\{/g) ?? []).length;
  const lines = text.split("\n").length;
  return Math.min(refs, 3) * 3 + Math.min(jinja, 4) + (lines <= 40 ? 2 : 0);
}

/** The best model to open, the first of equals in the order given; none for an empty project. */
export function pickTourModel(candidates: readonly TourCandidate[]): string | undefined {
  let best: TourCandidate | undefined;
  let bestScore = -1;
  for (const candidate of candidates) {
    const score = tourScore(candidate.text);
    if (score > bestScore) {
      best = candidate;
      bestScore = score;
    }
  }
  return best?.path;
}

/**
 * Where to put the cursor so that the column trace has a column to follow: the name of the first plain column of the
 * model's first `select` (its alias when it has one), as an offset into the text. A `*` or a call is skipped for the
 * next item, of the first four; none of them plain, none.
 */
export function columnToTry(text: string): number | undefined {
  const start = /\bselect\b/i.exec(text);
  if (!start) return undefined;
  let at = start.index + start[0].length;
  const distinct = /^\s+distinct\b/i.exec(text.slice(at));
  if (distinct) at += distinct[0].length;
  let depth = 0;
  let from = at;
  for (let index = at, items = 0; index <= text.length && items < 4; index += 1) {
    const char = text[index];
    const end = index === text.length || (depth === 0 && (char === "," || /^\bfrom\b/i.test(text.slice(index, index + 5)) && !/\w/.test(text[index - 1] ?? " ")));
    if (end) {
      const item = text.slice(from, index);
      const plain = /^\s*(?:\w+\.)?([A-Za-z_]\w*)(?:\s+(?:as\s+)?([A-Za-z_]\w*))?\s*$/i.exec(item);
      if (plain) {
        const name = plain[2] ?? plain[1];
        return from + item.lastIndexOf(name);
      }
      if (char !== ",") return undefined;
      from = index + 1;
      items += 1;
      continue;
    }
    if (char === "(") depth += 1;
    else if (char === ")") depth = Math.max(0, depth - 1);
  }
  return undefined;
}
