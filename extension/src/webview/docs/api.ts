import type { DocsHostMessage, DocsWebviewMessage, SavedDrafts } from "../../docsText";
import { readSavedDrafts } from "../../docsText";
import type { DocsHost } from "./DocsApp";

interface VsCodeApi {
  postMessage(message: DocsWebviewMessage): void;
  getState(): unknown;
  setState(state: SavedDrafts): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

export const vscode: VsCodeApi = acquireVsCodeApi();

export function onHostMessage(handler: (message: DocsHostMessage) => void): () => void {
  const listener = (event: MessageEvent) => {
    const data = event.data as DocsHostMessage | undefined;
    if (data && (data.type === "view" || data.type === "saved")) handler(data);
  };
  window.addEventListener("message", listener);
  return () => window.removeEventListener("message", listener);
}

/** What the app needs of VS Code, in one place: the app itself never touches the API, so that it can be drawn in a test. */
export const host: DocsHost = {
  post: (message) => vscode.postMessage(message),
  subscribe: onHostMessage,
  loadDrafts: () => readSavedDrafts(vscode.getState()),
  saveDrafts: (saved) => {
    vscode.setState(saved);
  },
};
