// Formatting: whether a request belongs to a save, and what its answer does. No `vscode` import: unit-tested.

import type { FormatDocumentResult } from "./generated/FormatDocumentResult";

/**
 * The saves VS Code announced (`onWillSaveTextDocument`) and that have not ended. VS Code runs
 * format on save right after the announcement, so a request well after it was asked for by hand.
 */
export class SaveWindow {
  private readonly open = new Map<string, number>();

  constructor(private readonly limitMs = 5000) {}

  willSave(uri: string, now: number): void {
    this.open.set(uri, now);
  }

  didSave(uri: string): void {
    this.open.delete(uri);
  }

  isSaving(uri: string, now: number): boolean {
    const since = this.open.get(uri);
    return since !== undefined && now - since <= this.limitMs;
  }
}

export interface FormatReaction {
  apply: boolean;
  /** A warning notification to show. */
  notify?: string;
  /** The file's note in the status bar: a message to set, `null` to clear it, undefined to leave it. */
  note?: string | null;
}

/** `result` is undefined when the server failed or did not answer: no edits, nothing said. */
export function formatReaction(result: FormatDocumentResult | undefined, onSave: boolean): FormatReaction {
  switch (result?.outcome) {
    case "formatted":
      return { apply: true, note: null };
    case "unchanged":
      return { apply: false, note: null };
    case "notFormatted":
      return onSave ? { apply: false, note: result.message } : { apply: false, notify: result.message };
    default:
      return { apply: false };
  }
}
