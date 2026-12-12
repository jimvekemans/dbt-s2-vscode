// When the getting-started tour opens by itself, and how to name it. No `vscode` import: unit-tested.

/** The walkthrough's id in `contributes.walkthroughs`. */
export const WALKTHROUGH_ID = "dbtS2.gettingStarted";

/** The `globalState` key that says the tour was opened once on this machine. */
export const SHOWN_KEY = "dbtS2.gettingStarted.shown";

/** The setting that switches the first-start opening off. */
export const OPEN_ON_FIRST_START_SETTING = "gettingStarted.openOnFirstStart";

/** Set to `1` in the environment to open the tour on a first start even under the end-to-end harness (for screenshots of it). */
export const FORCE_VARIABLE = "DBT_S2_OPEN_GETTING_STARTED";

/** The variables the end-to-end harness (`e2e/launch.mjs`, `e2e/driver`) sets on the VS Code it starts. */
export const HARNESS_VARIABLES = ["E2E_DRIVER", "E2E_CONTROL_PORT", "E2E_CDP_PORT", "E2E_T0", "E2E_OUT"] as const;

type Env = Record<string, string | undefined>;

export interface GettingStartedFacts {
  /** The flag in `globalState`: the tour was opened before on this machine. */
  alreadyShown: boolean;
  /** `dbtS2.gettingStarted.openOnFirstStart`. */
  setting: boolean;
  /** VS Code runs under the end-to-end harness or the extension's own tests. */
  underTest: boolean;
  /** An explicit override that lets the tour open under test. */
  forced?: boolean;
}

/** Once per machine, unless the setting is off; never under test, unless it is forced. */
export function shouldOpenGettingStarted(facts: GettingStartedFacts): boolean {
  if (facts.alreadyShown || !facts.setting) return false;
  return !facts.underTest || facts.forced === true;
}

/** The harness sets one of its variables on every VS Code it starts; the test host also says so itself (`extensionMode`). */
export function underTest(env: Env, extensionModeIsTest: boolean): boolean {
  return extensionModeIsTest || HARNESS_VARIABLES.some((name) => (env[name] ?? "") !== "");
}

export function isForced(env: Env): boolean {
  return env[FORCE_VARIABLE] === "1";
}

/** The argument of `workbench.action.openWalkthrough`: `<publisher>.<name>#<walkthrough>`, from the extension's own manifest. */
export function walkthroughTarget(packageJSON: { publisher?: unknown; name?: unknown }): string | undefined {
  const { publisher, name } = packageJSON;
  if (typeof publisher !== "string" || publisher === "" || typeof name !== "string" || name === "") return undefined;
  return `${publisher}.${name}#${WALKTHROUGH_ID}`;
}
