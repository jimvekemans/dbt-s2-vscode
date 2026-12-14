import type { SourcesHostMessage, SourcesWebviewMessage } from "../../sourcesView";
import type { SourcesHost } from "./SourcesApp";

interface VsCodeApi {
  postMessage(message: SourcesWebviewMessage): void;
}

declare function acquireVsCodeApi(): VsCodeApi;

const vscode: VsCodeApi = acquireVsCodeApi();

const MESSAGE_TYPES: readonly string[] = ["view", "planned", "declared"];

/** What the app needs of VS Code, in one place: the app itself never touches the API, so that it can be drawn in a test. */
export const host: SourcesHost = {
  post: (message) => vscode.postMessage(message),
  subscribe: (handler) => {
    const listener = (event: MessageEvent) => {
      const data = event.data as SourcesHostMessage | undefined;
      if (data && MESSAGE_TYPES.includes(data.type)) handler(data);
    };
    window.addEventListener("message", listener);
    return () => window.removeEventListener("message", listener);
  },
};
