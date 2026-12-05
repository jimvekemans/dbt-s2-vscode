// The lint's words in the editor: the rules the setting lists, and the chunk plan's pick.

import type { ChunkPlanView } from "./generated/ChunkPlanView";

export const DISABLED_RULES_SETTING = "dbtS2.lint.disabledRules";

export interface RuleItem {
  label: string;
  description: string;
}

interface Manifest {
  contributes: {
    configuration: {
      properties: Record<string, { items?: { enum?: string[]; enumDescriptions?: string[] } }>;
    };
  };
}

/** The rules, as `package.json` lists them for the disabled-rules setting. */
export function ruleItems(manifest: Manifest): RuleItem[] {
  const items = manifest.contributes.configuration.properties[DISABLED_RULES_SETTING]?.items;
  const names = items?.enum ?? [];
  return names.map((label, i) => ({ label, description: items?.enumDescriptions?.[i] ?? "" }));
}

/** The rule given, else the one the user picks; undefined when they pick none. */
export async function chooseRule(
  given: unknown,
  rules: RuleItem[],
  pick: (rules: RuleItem[]) => Promise<RuleItem | undefined>,
): Promise<string | undefined> {
  if (typeof given === "string" && given !== "") return given;
  return (await pick(rules))?.label;
}

export interface ChunkPlanPick {
  title: string;
  placeholder: string;
  /** `input`: its index in the plan's inputs. */
  items: (RuleItem & { input: number })[];
}

/** The quick pick the chunk lens opens: one item per input the model reads. */
export function chunkPlanPick(view: ChunkPlanView): ChunkPlanPick {
  return {
    title: view.pickTitle,
    placeholder: view.checked,
    items: view.inputs.map((input, i) => ({ label: input.name, description: input.detail, input: i })),
  };
}
