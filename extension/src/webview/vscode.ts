import type { GraphRequest, HostMessage, WebviewMessage } from "../bridge";

export interface Saved {
  history: GraphRequest[];
  /** The user hid how each column is transformed. */
  hideTransforms?: boolean;
}

interface VsCodeApi {
  postMessage(message: WebviewMessage): void;
  getState(): Saved | undefined;
  setState(state: Saved): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

export const vscode: VsCodeApi = acquireVsCodeApi();

export function onHostMessage(handler: (message: HostMessage) => void): () => void {
  const listener = (event: MessageEvent) => {
    const data = event.data as HostMessage | undefined;
    if (data && data.type === "state") handler(data);
  };
  window.addEventListener("message", listener);
  return () => window.removeEventListener("message", listener);
}

export const prefersReducedMotion = () => window.matchMedia("(prefers-reduced-motion: reduce)").matches;
