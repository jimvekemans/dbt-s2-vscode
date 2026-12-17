// One step at a time into a running e2e VS Code: a local HTTP channel in the extension host.
// Started by extension.cjs when E2E_CONTROL_PORT is set; spoken to by ctl.cjs, one request per step.

const crypto = require("node:crypto");
const http = require("node:http");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const vscode = require("vscode");
const cdp = require("../cdp.cjs");
const { MAX_BODY_BYTES, refusal } = require("./guard.cjs");

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const root = () => vscode.workspace.workspaceFolders[0].uri.fsPath;
const MAX_WAIT_S = 240;

const SCOPES = {
  workbench: "body",
  statusbar: ".statusbar",
  panel: ".part.panel",
  sidebar: ".part.sidebar",
  editor: ".part.editor",
  code: ".part.editor .view-lines",
  notifications: ".notifications-toasts, .notifications-center",
};

const NAMED_KEYS = {
  enter: ["Enter", "Enter", 13],
  escape: ["Escape", "Escape", 27],
  esc: ["Escape", "Escape", 27],
  tab: ["Tab", "Tab", 9],
  backspace: ["Backspace", "Backspace", 8],
  delete: ["Delete", "Delete", 46],
  space: [" ", "Space", 32],
  up: ["ArrowUp", "ArrowUp", 38],
  down: ["ArrowDown", "ArrowDown", 40],
  left: ["ArrowLeft", "ArrowLeft", 37],
  right: ["ArrowRight", "ArrowRight", 39],
  home: ["Home", "Home", 36],
  end: ["End", "End", 35],
  pageup: ["PageUp", "PageUp", 33],
  pagedown: ["PageDown", "PageDown", 34],
};
const MODIFIERS = { alt: 1, ctrl: 2, meta: 4, shift: 8 };

/** "ctrl+shift+p" or "F1" as the arguments of cdp.press. */
function chord(text) {
  const parts = text.toLowerCase().split("+");
  const key = parts.pop();
  let modifiers = 0;
  for (const part of parts) {
    if (!(part in MODIFIERS)) throw new Error(`unknown modifier "${part}" in "${text}" (alt, ctrl, meta, shift)`);
    modifiers |= MODIFIERS[part];
  }
  if (key in NAMED_KEYS) return [...NAMED_KEYS[key], modifiers];
  if (/^f([1-9]|1[0-2])$/.test(key)) return [key.toUpperCase(), key.toUpperCase(), 111 + Number(key.slice(1)), modifiers];
  if (/^[a-z]$/.test(key)) return [key, `Key${key.toUpperCase()}`, key.toUpperCase().charCodeAt(0), modifiers];
  if (/^[0-9]$/.test(key)) return [key, `Digit${key}`, key.charCodeAt(0), modifiers];
  throw new Error(`unknown key "${key}" in "${text}"`);
}

/** A JSON argument as its value, `file:<path>` as the Uri of a file of the workspace, anything else as text. */
function argument(text) {
  if (text.startsWith("file:")) return vscode.Uri.file(path.join(root(), text.slice(5)));
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

/** The text of every webview that is open: the Show Rules preview, Lineage, Results. */
async function webviewText() {
  const views = (await cdp.targets()).filter((t) => t.type === "iframe" && t.url.startsWith("vscode-webview://"));
  const texts = [];
  for (const view of views) {
    texts.push(
      await cdp.evaluate(
        (t) => t.id === view.id,
        "(() => { const f = document.getElementById('active-frame'); return (f && f.contentDocument && f.contentDocument.body) ? f.contentDocument.body.innerText : ''; })()",
      ),
    );
  }
  return texts.filter(Boolean).join("\n-----\n");
}

async function bodyText(scope) {
  if (scope === "webview") return webviewText();
  const selector = SCOPES[scope] ?? scope;
  return (
    (await cdp.workbench(
      `[...document.querySelectorAll(${JSON.stringify(selector)})].map(e => e.innerText).join("\\n").replace(/\\u00a0/g, " ")`,
    )) ?? ""
  );
}

function statusLine() {
  const ext = vscode.extensions.getExtension("jimvekemans.dbt-s2");
  const server = ext?.exports?.projects?.active?.() ?? ext?.exports?.projects?.all?.()[0];
  return server?.status ? `phase ${server.status.phase}, ${server.status.models} models` : "no project started yet";
}

function where() {
  const ed = vscode.window.activeTextEditor;
  if (!ed) return "no editor";
  const line = ed.selection.active.line;
  return `${path.relative(root(), ed.document.uri.fsPath)}:${line + 1}: ${ed.document.lineAt(line).text.trim().slice(0, 160)}`;
}

const STEPS = {
  async ping() {
    return statusLine();
  },

  async status() {
    const bar = (await bodyText("statusbar")).split("\n").filter((line) => line.includes("dbt S2"));
    return [statusLine(), `status bar: ${bar.join(" | ")}`, `cursor: ${where()}`].join("\n");
  },

  /** command <id> [json | file:<path> | text]...: ends with the command, or says it still runs after 3 s. */
  async command(id, ...raw) {
    const run = Promise.resolve(vscode.commands.executeCommand(id, ...raw.map(argument)));
    const settled = run.then(
      (value) => ({ value }),
      (error) => ({ error }),
    );
    const outcome = await Promise.race([settled, sleep(3000).then(() => undefined)]);
    if (!outcome) return `started ${id}; still running after 3 s`;
    if (outcome.error) throw new Error(`${id}: ${outcome.error.message ?? outcome.error}`);
    return outcome.value === undefined ? `ran ${id}` : `ran ${id}: ${JSON.stringify(outcome.value).slice(0, 2000)}`;
  },

  /** open <file> [line] [text]: the file of the workspace in the editor, the cursor on the line, or on the text in it. */
  async open(file, line, find) {
    const doc = await vscode.workspace.openTextDocument(path.join(root(), file));
    const ed = await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    if (line) {
      const at = Number(line) - 1;
      if (!(at >= 0 && at < doc.lineCount)) throw new Error(`${file} has ${doc.lineCount} lines, not ${line}`);
      const column = find ? Math.max(0, doc.lineAt(at).text.indexOf(find)) : 0;
      const pos = new vscode.Position(at, column);
      ed.selection = new vscode.Selection(pos, pos);
      ed.revealRange(new vscode.Range(pos, pos), vscode.TextEditorRevealType.InCenter);
    }
    await vscode.commands.executeCommand("workbench.action.focusActiveEditorGroup");
    return where();
  },

  /** key <chord>...: such as ctrl+shift+p, F1, Enter, alt+Enter; typed into whatever has focus. */
  async key(...chords) {
    for (const text of chords) {
      await cdp.press(...chord(text));
      await sleep(150);
    }
    return `pressed ${chords.join(" ")}`;
  },

  /** type <text>: inserted where the focus is (the quick pick, the editor). */
  async type(...words) {
    await cdp.type(words.join(" "));
    return `typed ${words.join(" ").length} characters`;
  },

  /** wait <text or /regex/> [seconds] [scope as in text]: until it shows; the first line that does. */
  async wait(what, seconds = "60", scope = "workbench") {
    const pattern = what.length > 2 && what.startsWith("/") && what.endsWith("/") ? new RegExp(what.slice(1, -1)) : undefined;
    const until = Date.now() + Math.min(Number(seconds), MAX_WAIT_S) * 1000;
    for (;;) {
      const body = await bodyText(scope);
      const lines = body.split("\n");
      const hit = lines.find((line) => (pattern ? pattern.test(line) : line.includes(what)));
      if (hit) return hit.trim();
      if (Date.now() > until) throw new Error(`"${what}" did not show within ${seconds} s`);
      await sleep(250);
    }
  },

  /** rows [pane title]: every row of the tree of a pane of the side bar, with its level and whether it is open; scrolls through the list. */
  async rows(title = "Actions") {
    const read = await cdp.listRows(title);
    if (!read) throw new Error(`no tree in a pane titled ${title}`);
    const mark = { true: "- ", false: "+ ", null: "  " };
    const lines = read.rows.map((row) => `${String(row.index).padStart(3)} ${"  ".repeat(Math.max(0, row.level - 1))}${mark[row.expanded] ?? "  "}${row.text}`);
    return `${read.rows.length} rows${read.whole ? "" : ", NOT whole: the scroll missed some"}\n${lines.join("\n")}`;
  },

  /** text [workbench|statusbar|panel|sidebar|editor|code|notifications|webview|<css selector>] */
  async text(scope = "workbench") {
    return bodyText(scope);
  },

  /** shot [name]: the whole screen as a PNG; its absolute path. */
  async shot(name) {
    const dir = path.join(process.env.E2E_OUT, "shots");
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, `${(name ?? `shot-${Date.now()}`).replace(/[^A-Za-z0-9_.-]+/g, "-")}.png`);
    execFileSync("import", ["-window", "root", file]);
    return file;
  },

  async quit() {
    fs.writeFileSync(path.join(process.env.E2E_OUT, "exit-code"), "0");
    setTimeout(() => void vscode.commands.executeCommand("workbench.action.quit"), 300);
    return "quitting";
  },
};

function start() {
  const log = path.join(process.env.E2E_OUT, "control.log");
  const port = Number(process.env.E2E_CONTROL_PORT);
  // Only the one who can read this file may run steps: ctl.cjs reads it from the same E2E_OUT.
  const token = crypto.randomBytes(24).toString("hex");
  fs.writeFileSync(path.join(process.env.E2E_OUT, "control-token"), token, { mode: 0o600 });
  let queue = Promise.resolve();
  http
    .createServer((request, response) => {
      const refused = refusal(request.headers, token, port);
      if (refused) {
        response.writeHead(403, { "content-type": "application/json" }).end(JSON.stringify({ ok: false, text: refused }));
        request.resume();
        return;
      }
      let body = "";
      request.on("data", (chunk) => {
        if (response.headersSent) return;
        body += chunk;
        if (body.length > MAX_BODY_BYTES) {
          if (!response.headersSent) response.writeHead(413).end(() => request.destroy());
        }
      });
      request.on("end", () => {
        if (response.writableEnded) return;
        queue = queue.then(async () => {
          let reply;
          try {
            const { op, args } = JSON.parse(body);
            if (!(op in STEPS)) throw new Error(`unknown step "${op}" (${Object.keys(STEPS).join(", ")})`);
            reply = { ok: true, text: await STEPS[op](...args) };
          } catch (error) {
            reply = { ok: false, text: error?.message ?? String(error) };
          }
          fs.appendFileSync(log, `${body} -> ${reply.ok ? "ok" : "FAILED"}: ${reply.text.slice(0, 300)}\n`);
          response.end(JSON.stringify(reply));
        });
      });
    })
    .listen(port, "127.0.0.1");
}

module.exports = { start };
