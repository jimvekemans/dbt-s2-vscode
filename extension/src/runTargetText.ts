// Which dbt target the statements of a scratch SQL file run on, in words. No `vscode` import: unit-tested.

import type { ConnectionTarget } from "./generated/ConnectionTarget";
import { refusalText } from "./liveText";

type Ready = Extract<ConnectionTarget, { kind: "ready" }>;

/** The target a run asks for: the one chosen for the file, unless that is the editor's own. */
export function otherRunTarget(chosen: string | undefined, editorTarget: string | undefined): string | undefined {
  const target = chosen?.trim();
  return target && target !== editorTarget ? target : undefined;
}

/** The status bar's text for a scratch SQL file. */
export function runTargetText(chosen: string | undefined, editorTarget: string | undefined): string {
  return `$(database) ${otherRunTarget(chosen, editorTarget) ?? editorTarget ?? "profile default"}`;
}

/** The status bar's tooltip for a scratch SQL file. */
export function runTargetTooltip(chosen: string | undefined, editorTarget: string | undefined): string {
  const other = otherRunTarget(chosen, editorTarget);
  const editor = editorTarget ? `target ${editorTarget}` : "the target of your dbt profile";
  const runs = other
    ? `Statements of this file run on target ${other}, over a read-only connection of its own. The editor stays on ${editor}.`
    : `Statements of this file run on ${editor}, the editor's target.`;
  return `${runs} Click to choose another target for this file.`;
}

export interface RunTargetItem {
  label: string;
  description?: string;
  /** "" for the editor's target; undefined to type a name. */
  value: string | undefined;
}

/** The picker: the editor's target first, then the targets of the profile, then one to type. */
export function runTargetItems(targets: readonly string[], editorTarget: string | undefined, chosen: string | undefined): RunTargetItem[] {
  const other = otherRunTarget(chosen, editorTarget);
  const items: RunTargetItem[] = [
    { label: "Editor's target", description: [editorTarget, other ? undefined : "this file"].filter(Boolean).join(" · ") || undefined, value: "" },
  ];
  for (const target of targets) {
    if (target === editorTarget) continue;
    items.push({ label: target, description: target === other ? "this file" : undefined, value: target });
  }
  if (other && !targets.includes(other)) items.push({ label: other, description: "this file", value: other });
  items.push({ label: "$(edit) Other target…", value: undefined });
  return items;
}

/** Why a statement cannot run on the target, as going live there would say it. */
export function runTargetRefusal(target: string, connection: ConnectionTarget): string | undefined {
  const refusal = refusalText(connection);
  if (refusal === undefined) return undefined;
  const prefix = "Cannot go live: ";
  return refusal.startsWith(prefix) ? `Cannot run on target ${target}: ${refusal.slice(prefix.length)}` : refusal;
}

/** A modal shows `message` as its title and `detail` below it. */
export function runConsentPrompt(target: Ready): { message: string; detail: string; button: string } {
  return {
    message: `Run on ${target.host}:${target.port} as ${target.user}?`,
    detail: [
      `Target ${target.target} of profile ${target.profile}, database ${target.database}.`,
      "dbt S2 opens a read-only connection of its own for this target and sends it only the statements you run from a SQL file. It runs your SELECT as written, including any functions it calls. Everything it sends is kept in the statement log.",
      "The password comes from your dbt profile. dbt S2 does not store or show it.",
    ].join("\n\n"),
    button: `Run on ${target.target}`,
  };
}

/** What the Results panel says when the question before a run was not answered with a yes. */
/** Shown in the status bar while dbt S2 finds out where a target connects, before the question. */
export function readingTarget(target: string): string {
  return `dbt S2: reading the project under target ${target}`;
}

export function notSaidYes(target: string): string {
  return `Not run: you did not say yes to target ${target}. Run the statement again to be asked.`;
}
