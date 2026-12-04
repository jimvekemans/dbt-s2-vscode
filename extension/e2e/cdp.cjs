// A minimal Chrome DevTools Protocol client, to read and click the real workbench UI.

const port = () => process.env.E2E_CDP_PORT ?? "9229";

async function targets() {
  const response = await fetch(`http://127.0.0.1:${port()}/json/list`);
  return response.json();
}

class Session {
  constructor(url) {
    this.url = url;
    this.next = 1;
    this.pending = new Map();
    this.events = [];
  }
  open() {
    return new Promise((resolve, reject) => {
      this.ws = new WebSocket(this.url);
      this.ws.onopen = () => resolve(this);
      this.ws.onerror = (e) => reject(new Error(`CDP: ${e.message ?? "socket error"}`));
      this.ws.onmessage = (m) => {
        const msg = JSON.parse(typeof m.data === "string" ? m.data : m.data.toString());
        if (msg.id && this.pending.has(msg.id)) {
          const { resolve: ok, reject: no } = this.pending.get(msg.id);
          this.pending.delete(msg.id);
          msg.error ? no(new Error(msg.error.message)) : ok(msg.result);
        } else if (msg.method) this.events.push(msg);
      };
    });
  }
  send(method, params = {}) {
    const id = this.next++;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.pending.set(id, { resolve, reject }));
  }
  close() {
    this.ws.close();
  }
}

async function session(pick) {
  const all = await targets();
  const target = all.find(pick);
  if (!target) return undefined;
  return new Session(target.webSocketDebuggerUrl).open();
}

const isWorkbench = (t) => t.type === "page" && /workbench(\.esm)?\.html/.test(t.url);
const isMarkdownPreview = (t) => t.type === "iframe" && t.url.startsWith("vscode-webview://") && /markdown-language-features/.test(t.url);
const isLineageView = (t) => t.type === "iframe" && t.url.startsWith("vscode-webview://") && /dbt-s2/.test(t.url);

async function evaluate(pick, expression) {
  const s = await session(pick);
  if (!s) return undefined;
  try {
    const r = await s.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    return r.result?.value;
  } finally {
    s.close();
  }
}

const workbench = (expression) => evaluate(isWorkbench, expression);

/** Presses a key in the workbench window, as the keyboard would. */
async function press(key, code, keyCode, modifiers = 0) {
  const s = await session(isWorkbench);
  try {
    for (const type of ["rawKeyDown", "keyUp"])
      await s.send("Input.dispatchKeyEvent", { type, key, code, windowsVirtualKeyCode: keyCode, modifiers });
  } finally {
    s.close();
  }
}

/** Console and log messages a target has collected so far. */
async function messages(pick, waitMs = 800) {
  const s = await session(pick);
  if (!s) return undefined;
  try {
    await s.send("Runtime.enable");
    await s.send("Log.enable");
    await new Promise((r) => setTimeout(r, waitMs));
    return s.events
      .map((e) =>
        e.method === "Log.entryAdded"
          ? `${e.params.entry.level}: ${e.params.entry.text}`
          : e.method === "Runtime.consoleAPICalled"
            ? `${e.params.type}: ${e.params.args.map((a) => a.value ?? a.description ?? "").join(" ")}`
            : e.method === "Runtime.exceptionThrown"
              ? `exception: ${e.params.exceptionDetails.exception?.description ?? e.params.exceptionDetails.text}`
              : undefined,
      )
      .filter(Boolean);
  } finally {
    s.close();
  }
}

module.exports = { targets, workbench, evaluate, press, messages, isWorkbench, isLineageView, isMarkdownPreview };
