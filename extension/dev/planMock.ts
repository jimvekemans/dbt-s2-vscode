// A stand-in for the VS Code webview API: answers the Query Plan diagram with the recorded plans.
// URL parameters: theme=light|dark|hc, state=explain|profile|wide|none|working|error.

import type { PlanStep } from "../src/generated/PlanStep";
import type { PlanHostMessage, PlanView, PlanWebviewMessage } from "../src/planBridge";
import explainJson from "../../server/fixtures/live/goldens/plan_steps_explain.json";
import profileJson from "../../server/fixtures/live/goldens/plan_steps_profile.json";

const explained = explainJson as unknown as PlanStep[];
const profiled = profileJson as unknown as PlanStep[];
const params = new URLSearchParams(location.search);
const theme = params.get("theme") ?? "dark";
document.body.classList.add(theme === "light" ? "vscode-light" : theme === "hc" ? "vscode-high-contrast" : "vscode-dark");
document.body.dataset.vscodeThemeKind = theme;

/** The recorded join, four times over, under a union: a plan wider than the window. */
function widened(plan: PlanStep[]): PlanStep[] {
  const [gather] = plan;
  const join = gather.children[0].children[0].children[0].children[0].children[0].children[0];
  const union: PlanStep = { ...join, operator: "UnionAll", detail: null, flag: null, finding: null, table: null, fields: [], children: [join, join, join, join] };
  return [{ ...gather, children: [{ ...gather.children[0], children: [union] }] }];
}

const views: Record<string, PlanView> = {
  explain: { kind: "plan", planKind: "explain", header: "customer_orders · default · plan · 0.1 s · 1 computed on the fly", steps: explained },
  profile: { kind: "plan", planKind: "profile", header: "customer_orders · default · profile, 7 rows · 0.1 s", steps: profiled },
  wide: { kind: "plan", planKind: "profile", header: "customer_orders · default · profile, 7 rows · 0.1 s", steps: widened(profiled) },
  working: { kind: "message", text: "Profiling…", working: true },
  error: { kind: "message", text: "Not sent: customer_orders reads a table that is not in the warehouse yet.", working: false },
};
const shown = params.get("state") ?? "explain";
const send = (message: PlanHostMessage) => window.postMessage(message, "*");
const log = (...args: unknown[]) => console.log("[mock]", ...args);

(window as unknown as { acquireVsCodeApi: () => unknown }).acquireVsCodeApi = () => ({
  postMessage(message: PlanWebviewMessage) {
    log("webview says", message);
    if (message.type === "ready" && views[shown]) setTimeout(() => send({ type: "view", view: views[shown] }), 0);
    if (message.type === "profile") setTimeout(() => send({ type: "view", view: views.profile }), 0);
  },
});
