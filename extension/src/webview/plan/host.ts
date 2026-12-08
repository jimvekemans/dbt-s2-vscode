import type { PlanHostMessage, PlanWebviewMessage } from "../../planBridge";

interface VsCodeApi {
  postMessage(message: PlanWebviewMessage): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

export const vscode: VsCodeApi = acquireVsCodeApi();

export function onHostMessage(handler: (message: PlanHostMessage) => void): () => void {
  const listener = (event: MessageEvent) => {
    const data = event.data as PlanHostMessage | undefined;
    if (data && (data.type === "view" || data.type === "select")) handler(data);
  };
  window.addEventListener("message", listener);
  return () => window.removeEventListener("message", listener);
}

export const prefersReducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
