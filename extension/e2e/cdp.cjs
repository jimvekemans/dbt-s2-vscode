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
/** Lineage and Results are both dbt S2 webviews; callers tell them apart by content. */
const isDbtS2View = isLineageView;

/** A target that never answers must not hang the run. */
function within(ms, promise, what) {
  let timer;
  return Promise.race([
    promise,
    new Promise((_, reject) => (timer = setTimeout(() => reject(new Error(`CDP: no answer to ${what} within ${ms} ms`)), ms))),
  ]).finally(() => clearTimeout(timer));
}

async function evaluate(pick, expression, timeoutMs = 20000) {
  const s = await session(pick);
  if (!s) return undefined;
  try {
    const r = await within(timeoutMs, s.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true }), "Runtime.evaluate");
    return r.result?.value;
  } finally {
    s.close();
  }
}

/**
 * Hovers a point and reads the text of the hover that opens, in one CDP session: attaching a
 * new session hides an open hover.
 */
async function hoverText(x, y, text, waitMs = 4000) {
  const s = await session(isWorkbench);
  try {
    await s.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: x - 2, y });
    await s.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    const until = Date.now() + waitMs;
    for (;;) {
      // Hovers from MarkdownString.appendText use no-break spaces. The screen reader's alert
      // region keeps the last notification's text: it is no tooltip.
      const expression = `(() => {
        let text = document.body.innerText;
        for (const alert of document.querySelectorAll('.monaco-aria-container')) if (alert.innerText) text = text.replace(alert.innerText, '');
        return text.replace(/\\u00a0/g, ' ');
      })()`;
      const r = await within(5000, s.send("Runtime.evaluate", { expression, returnByValue: true }), "Runtime.evaluate");
      const body = r.result?.value ?? "";
      const at = body.indexOf(text);
      if (at >= 0) return body.slice(at, body.indexOf("\n", at) < 0 ? undefined : body.indexOf("\n", at));
      if (Date.now() > until) return undefined;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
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

/** Types text into whatever has focus in the workbench window. */
async function type(text) {
  const s = await session(isWorkbench);
  try {
    await s.send("Input.insertText", { text });
  } finally {
    s.close();
  }
}

/** Types text one key at a time, a key down and up per character, as a person types. */
async function keys(text, delayMs = 40) {
  const s = await session(isWorkbench);
  try {
    for (const ch of text) {
      await s.send("Input.dispatchKeyEvent", { type: "keyDown", key: ch, text: ch, unmodifiedText: ch });
      await s.send("Input.dispatchKeyEvent", { type: "keyUp", key: ch });
      await new Promise((r) => setTimeout(r, delayMs));
    }
  } finally {
    s.close();
  }
}

/** Moves the mouse to a point of the workbench window, as for a hover. */
async function hover(x, y) {
  const s = await session(isWorkbench);
  try {
    await s.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
  } finally {
    s.close();
  }
}

/** Clicks a point of the workbench window with the left button, as the mouse would. */
async function click(x, y) {
  const s = await session(isWorkbench);
  try {
    await s.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    for (const type of ["mousePressed", "mouseReleased"])
      await s.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
  } finally {
    s.close();
  }
}

/**
 * Right-clicks a point of the workbench window and reads the labels of the context menu that opens, then closes it with
 * Escape: all in one session. The menu is drawn in a shadow root (`.shadow-root-host`), where a query of the page does not
 * reach it; the labels come in the order of the menu, separators left out.
 */
async function contextMenu(x, y, waitMs = 4000) {
  const s = await session(isWorkbench);
  try {
    const read = () =>
      within(
        5000,
        s.send("Runtime.evaluate", {
          expression: `[...document.querySelectorAll('.shadow-root-host')].flatMap((host) => [...(host.shadowRoot?.querySelectorAll('.monaco-menu .action-item .action-label') ?? [])].map((label) => label.innerText.trim())).filter(Boolean)`,
          returnByValue: true,
        }),
        "Runtime.evaluate",
      ).then((r) => r.result?.value ?? []);
    await s.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y });
    for (const type of ["mousePressed", "mouseReleased"]) await s.send("Input.dispatchMouseEvent", { type, x, y, button: "right", clickCount: 1 });
    const until = Date.now() + waitMs;
    let labels = await read();
    while (labels.length === 0 && Date.now() < until) {
      await new Promise((resolve) => setTimeout(resolve, 150));
      labels = await read();
    }
    for (const type of ["rawKeyDown", "keyUp"]) await s.send("Input.dispatchKeyEvent", { type, key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    return labels;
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

module.exports = { targets, workbench, evaluate, hoverText, press, type, keys, hover, click, contextMenu, messages, isWorkbench, isLineageView, isDbtS2View, isMarkdownPreview };
