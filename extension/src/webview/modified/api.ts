import type { ModifiedHostMessage, ModifiedWebviewMessage } from "../../modifiedText";

interface VsCodeApi {
  postMessage(message: ModifiedWebviewMessage): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

export const vscode: VsCodeApi = acquireVsCodeApi();

export function onHostMessage(handler: (message: ModifiedHostMessage) => void): () => void {
  const listener = (event: MessageEvent) => {
    const data = event.data as ModifiedHostMessage | undefined;
    if (data && data.type === "view") handler(data);
  };
  window.addEventListener("message", listener);
  return () => window.removeEventListener("message", listener);
}
