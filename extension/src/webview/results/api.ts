import type { ResultsHostMessage, ResultsWebviewMessage } from "../../results";

interface VsCodeApi {
  postMessage(message: ResultsWebviewMessage): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

export const vscode: VsCodeApi = acquireVsCodeApi();

export function onHostMessage(handler: (message: ResultsHostMessage) => void): () => void {
  const listener = (event: MessageEvent) => {
    const data = event.data as ResultsHostMessage | undefined;
    if (data && (data.type === "view" || data.type === "queries" || data.type === "cellText")) handler(data);
  };
  window.addEventListener("message", listener);
  return () => window.removeEventListener("message", listener);
}
