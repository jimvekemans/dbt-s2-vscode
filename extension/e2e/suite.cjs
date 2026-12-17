// End-to-end checks, run inside the extension host of a real VS Code by e2e/launch.mjs.
// Every step records a verdict in results.json and takes a full-screen screenshot.

const vscode = require("vscode");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync, execSync } = require("node:child_process");
const http = require("node:http");
const cdp = require("./cdp.cjs");

const OUT = process.env.E2E_OUT;
const SCENARIO = process.env.E2E_SCENARIO ?? "mini";
const T0 = Number(process.env.E2E_T0 ?? Date.now());
const results = [];
const facts = {};
let shots = 0;

/** The run's log: stdout under --extensionTestsPath, and driver.log when e2e/driver runs the suite. */
const DRIVER_LOG = process.env.E2E_DRIVER === "1" && OUT ? path.join(OUT, "driver.log") : undefined;
function say(line) {
  console.log(line);
  if (DRIVER_LOG) fs.appendFileSync(DRIVER_LOG, `${line}\n`);
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const slug = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 50);

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function flush() {
  fs.writeFileSync(path.join(OUT, "results.json"), JSON.stringify({ scenario: SCENARIO, facts, results }, null, 2));
}

function shot(name) {
  const file = path.join(OUT, `${String(++shots).padStart(2, "0")}-${slug(name)}.png`);
  try {
    execFileSync("import", ["-window", "root", file]);
  } catch (error) {
    return `screenshot failed: ${error.message}`;
  }
  return path.basename(file);
}

async function step(name, fn) {
  const started = Date.now();
  say(`[e2e] ${name}`);
  try {
    const detail = await fn();
    results.push({ step: name, ok: true, ms: Date.now() - started, detail });
  } catch (error) {
    results.push({ step: name, ok: false, ms: Date.now() - started, detail: error.message, shot: shot(`FAIL ${name}`) });
    say(`[e2e]   FAILED: ${error.message}`);
  }
  flush();
}

async function waitFor(probe, timeoutMs, what) {
  const until = Date.now() + timeoutMs;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (Date.now() > until) throw new Error(`timed out after ${timeoutMs / 1000}s waiting for ${what}`);
    await sleep(100);
  }
}

// ---- the extension and the workbench -------------------------------------------------

let api;
const server = () => api.projects.active() ?? api.projects.all()[0];
const phase = () => server()?.status?.phase;
const root = () => server()?.projectDir ?? vscode.workspace.workspaceFolders[0].uri.fsPath;

async function statusBarText() {
  const items = await cdp.workbench(
    "[...document.querySelectorAll('.statusbar-item')].map(e => (e.getAttribute('aria-label') || e.innerText || '').trim()).filter(t => t.includes('dbt S2'))",
  );
  return (items ?? []).join(" | ");
}

/** Every notification in the notification centre. */
async function notifications() {
  await vscode.commands.executeCommand("notifications.showList");
  await sleep(500);
  const list = await cdp.workbench(
    "[...document.querySelectorAll('.notifications-center .notification-list-item')].map(e => (e.querySelector('.notification-list-item-message') || e).innerText.trim())",
  );
  await vscode.commands.executeCommand("notifications.hideList");
  return list ?? [];
}

/** Clears until the list reads empty; returns what would not go. */
async function clearNotifications() {
  let left = [];
  for (let i = 0; i < 4; i++) {
    await vscode.commands.executeCommand("notifications.clearAll");
    await sleep(200 + 300 * i);
    left = await notifications();
    if (left.length === 0) return left;
  }
  return left;
}

async function clickNotificationButton(label) {
  await vscode.commands.executeCommand("notifications.showList");
  await sleep(500);
  const clicked = await cdp.workbench(`(() => {
    const button = [...document.querySelectorAll('.notifications-center .notification-list-item .monaco-button')]
      .find(b => b.innerText.trim() === ${JSON.stringify(label)});
    if (!button) return false;
    button.click();
    return true;
  })()`);
  await vscode.commands.executeCommand("notifications.hideList");
  return clicked;
}

async function lineageText() {
  return (
    (await cdp.evaluate(
      cdp.isLineageView,
      "(() => { const f = document.getElementById('active-frame'); return (f && f.contentDocument && f.contentDocument.body) ? f.contentDocument.body.innerText : ''; })()",
    )) ?? ""
  );
}

// ---- the Actions tree: the trace and the plan hang under two of its rows -------------------

/**
 * Every row of the Actions tree, top to bottom, as `{ index, level, expanded, label, description, text }` (`text` is the label and the description). The tree is a virtual list: only the
 * rows in sight are in the page, and the trace and the plan sit below twenty others, so the list is scrolled through (see
 * cdp.listRows) and what each stop showed is put together. A scroll that missed rows, or a tree that was drawn again while
 * it ran, is read again; the error says so when the rows still have a gap.
 */
async function actionRows() {
  let read;
  for (let attempt = 0; attempt < 3; attempt++) {
    read = await cdp.listRows("Actions");
    if (read?.whole) return read.rows;
    await sleep(300);
  }
  throw new Error(read ? `the rows of the Actions tree have a gap: indexes ${read.rows.map((r) => r.index).join(",")}` : "no Actions tree in the side bar");
}

/**
 * The row with this label (its description is another matter), and the rows below it: every row deeper than it, down to the
 * next that is not. Undefined when no row has the label.
 */
function rowsBelow(rows, label) {
  const at = rows.findIndex((r) => r.label === label);
  if (at < 0) return undefined;
  const row = rows[at];
  const below = [];
  for (const next of rows.slice(at + 1)) {
    if (next.level <= row.level) break;
    below.push(next);
  }
  return { row, below };
}

/** The rows under the Trace Column row now, one line each and indented by depth; empty while there are none or the row is shut. */
async function columnTraceText() {
  const found = rowsBelow(await actionRows(), "Trace Column");
  if (!found) return "";
  return found.below.map((r) => `${"  ".repeat(r.level - found.row.level - 1)}${r.text}`).join("\n");
}

/** Puts the keyboard focus of the Actions tree on the row of this index: Home, then Down; the list scrolls to the row. */
async function focusActionRow(index) {
  await vscode.commands.executeCommand("dbtS2.actions.focus");
  await sleep(200);
  await cdp.press("Home", "Home", 36);
  for (let i = 0; i < index; i++) await cdp.press("ArrowDown", "ArrowDown", 40);
  await sleep(150);
}

/** Opens the first `count` shut rows under the Trace Column row, one at a time, as the arrow key does; returns how many it opened. */
async function openTraceLevels(count) {
  let opened = 0;
  for (; opened < count; opened++) {
    const found = rowsBelow(await actionRows(), "Trace Column");
    const next = found?.below.find((r) => r.expanded === "false");
    if (!next) break;
    await focusActionRow(next.index);
    await cdp.press("ArrowRight", "ArrowRight", 39);
    await sleep(600);
  }
  return opened;
}

// ---- editor helpers ------------------------------------------------------------------

async function open(file) {
  const doc = await vscode.workspace.openTextDocument(path.join(root(), file));
  return vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
}

/** Puts a file back as `original`, in the editor and on disk, whatever a step did to it; never throws. */
async function restoreFile(file, original) {
  try {
    const ed = await open(file);
    if (ed.document.isDirty) {
      await focusEditor();
      await vscode.commands.executeCommand("workbench.action.files.revert");
    }
    if (ed.document.getText() !== original) {
      await ed.edit((edit) => edit.replace(ed.document.validateRange(new vscode.Range(0, 0, ed.document.lineCount, 0)), original));
      await ed.document.save();
    }
  } catch (error) {
    say(`[e2e]   could not restore ${file}: ${error.message}`);
  }
}

function editor() {
  const ed = vscode.window.activeTextEditor;
  check(ed, "no active editor");
  return ed;
}

/** Puts the cursor on `at` inside the first `find` on a 1-based line. */
function cursor(line, find, at) {
  const ed = editor();
  const text = ed.document.lineAt(line - 1).text;
  const start = text.indexOf(find);
  check(start >= 0, `"${find}" is not on line ${line} of ${path.basename(ed.document.uri.fsPath)}`);
  const offset = at ? find.indexOf(at) : 0;
  const pos = new vscode.Position(line - 1, start + Math.max(0, offset) + 1);
  ed.selection = new vscode.Selection(pos, pos);
  ed.revealRange(new vscode.Range(pos, pos), vscode.TextEditorRevealType.InCenter);
  return pos;
}

const where = (ed = vscode.window.activeTextEditor) => ed && ({
  file: path.relative(root(), ed.document.uri.fsPath),
  line: ed.selection.active.line + 1,
  text: ed.document.lineAt(ed.selection.active.line).text.trim().slice(0, 160),
});

async function focusEditor() {
  await vscode.commands.executeCommand("workbench.action.focusActiveEditorGroup");
  await sleep(150);
}

async function timed(fn) {
  const t = Date.now();
  const value = await fn();
  return [value, Date.now() - t];
}

const hoverText = (hovers) =>
  (hovers ?? []).flatMap((h) => h.contents.map((c) => (typeof c === "string" ? c : c.value))).join("\n");

async function pressF12(shift) {
  const before = JSON.stringify(where());
  await focusEditor();
  await cdp.press("F12", "F12", 123, shift ? 8 : 0);
  if (shift) return;
  await waitFor(() => JSON.stringify(where()) !== before, 5000, "the editor to move after F12");
  await sleep(300);
}

async function escape() {
  await cdp.press("Escape", "Escape", 27);
  await sleep(200);
}

// ---- scene steps (shared by the synthetic project and the corpus) --------------------

async function runScene(scene) {
  for (const s of scene.steps) {
    const label = `${scene.name}: ${s.do}${s.label ? ` ${s.label}` : ""}`;
    await step(label, async () => {
      switch (s.do) {
        case "open": {
          await open(s.file);
          if (s.line) cursor(s.line, s.find, s.at);
          return { at: where(), shot: shot(label) };
        }
        case "cursor":
          cursor(s.line, s.find, s.at);
          return { at: where() };
        case "f12": {
          const ed = editor();
          await vscode.commands.executeCommand("vscode.executeDefinitionProvider", ed.document.uri, ed.selection.active);
          const [locs, ms] = await timed(() =>
            vscode.commands.executeCommand("vscode.executeDefinitionProvider", ed.document.uri, ed.selection.active),
          );
          await pressF12(false);
          const at = where();
          const shotName = shot(label);
          if (s.expectFile) check(at.file === s.expectFile, `F12 landed in ${at.file}, expected ${s.expectFile}`);
          if (s.expectLine) check(at.line === s.expectLine, `F12 landed on line ${at.line}, expected ${s.expectLine}`);
          if (s.expectText) check(at.text.includes(s.expectText), `F12 landed on "${at.text}", expected it to contain "${s.expectText}"`);
          if (s.expectLineIn) check(at.line >= s.expectLineIn[0] && at.line <= s.expectLineIn[1], `F12 landed on line ${at.line}, expected ${s.expectLineIn.join("-")}`);
          check(ms < 100, `definition took ${ms} ms (limit 100)`);
          return { at, definitionMs: ms, locations: locs?.length, shot: shotName };
        }
        case "hover": {
          const ed = editor();
          const [hovers, ms] = await timed(() =>
            vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, ed.selection.active),
          );
          const text = hoverText(hovers);
          await focusEditor();
          await vscode.commands.executeCommand("editor.action.showHover");
          await sleep(1200);
          const shotName = shot(label);
          fs.writeFileSync(path.join(OUT, `${slug(label)}.md`), text);
          check(text.length > 0, "no hover");
          for (const want of s.expectContains ?? []) check(text.includes(want), `hover lacks "${want}"`);
          if (!s.clickLink) {
            await escape();
            return { hoverMs: ms, lines: text.split("\n").length, shot: shotName };
          }
          // One click on the first matching link in the hover, as a user would.
          const before = JSON.stringify(where());
          const clicked = await cdp.workbench(`(() => {
            const links = [...document.querySelectorAll('.monaco-hover a')].filter(a => new RegExp(${JSON.stringify(s.clickLink)}).test(a.innerText));
            if (!links.length) return [...document.querySelectorAll('.monaco-hover a')].map(a => a.innerText).join(' | ') || 'none';
            links[0].click();
            return true;
          })()`);
          check(clicked === true, `no hover link matching ${s.clickLink}; links: ${clicked}`);
          await waitFor(() => JSON.stringify(where()) !== before, 5000, "the click to open the file");
          await sleep(500);
          const at = where();
          if (s.expectFile) check(at.file === s.expectFile, `the link opened ${at.file}, expected ${s.expectFile}`);
          return { hoverMs: ms, lines: text.split("\n").length, shot: shotName, opened: at, afterClick: shot(`${label} after click`) };
        }
        case "shiftF12": {
          const ed = editor();
          await vscode.commands.executeCommand("vscode.executeReferenceProvider", ed.document.uri, ed.selection.active);
          const [refs, ms] = await timed(() =>
            vscode.commands.executeCommand("vscode.executeReferenceProvider", ed.document.uri, ed.selection.active),
          );
          await pressF12(true);
          await sleep(1200);
          const shotName = shot(label);
          await escape();
          check((refs?.length ?? 0) >= (s.minRefs ?? 1), `${refs?.length ?? 0} references, expected at least ${s.minRefs ?? 1}`);
          check(ms < 100, `references took ${ms} ms (limit 100)`);
          return { references: refs.length, files: new Set(refs.map((r) => r.uri.fsPath)).size, referencesMs: ms, shot: shotName };
        }
        case "trace": {
          await vscode.commands.executeCommand("dbtS2.traceColumn");
          const text = await waitFor(async () => {
            const t = await columnTraceText();
            return t && !/Put the cursor on a column/.test(t) && !/^\s*Loading/.test(t) ? t : undefined;
          }, 10000, "the trace under Trace Column to fill");
          const opened = s.expand ? await openTraceLevels(s.expand) : 0;
          await sleep(500);
          const shotName = shot(label);
          const full = await columnTraceText();
          fs.writeFileSync(path.join(OUT, `${slug(label)}.txt`), full);
          for (const want of s.expectContains ?? []) check(full.includes(want), `the trace under Trace Column lacks "${want}"`);
          for (const unwanted of s.expectAbsent ?? []) check(!full.includes(unwanted), `the trace under Trace Column still shows "${unwanted}"`);
          return { rows: full.split("\n").length, opened, shot: shotName, first: text.split("\n").slice(0, 3) };
        }
        case "lineage": {
          await vscode.commands.executeCommand("dbtS2.showLineage");
          const text = await waitFor(async () => {
            const t = await lineageText();
            return s.expectContains?.every((w) => t.includes(w)) ?? t.length > 0 ? t : undefined;
          }, 15000, `the Lineage panel to show ${JSON.stringify(s.expectContains ?? "anything")}`);
          await sleep(1000);
          const shotName = shot(label);
          fs.writeFileSync(path.join(OUT, `${slug(label)}.txt`), text);
          return { chars: text.length, shot: shotName };
        }
        case "impact": {
          await clearNotifications();
          const before = new Set(vscode.workspace.textDocuments.map((d) => d.uri.toString()));
          const started = Date.now();
          void vscode.commands.executeCommand("dbtS2.showColumnImpact");
          const doc = await waitFor(
            () => vscode.workspace.textDocuments.find((d) => /\/reports\/Impact [^/]*\.md$/.test(d.uri.path) && !before.has(d.uri.toString())),
            15000,
            "the impact report",
          );
          const ms = Date.now() - started;
          await sleep(1500);
          const shotName = shot(label);
          fs.writeFileSync(path.join(OUT, `${slug(label)}.md`), doc.getText());
          const shown = await notifications();
          await clearNotifications();
          check(ms < (s.maxMs ?? 2000), `the impact report took ${ms} ms (limit ${s.maxMs ?? 2000})`);
          for (const want of s.expectContains ?? []) check(doc.getText().includes(want), `impact report lacks "${want}"`);
          // One click on the first file:line link in the rendered report.
          const beforeClick = JSON.stringify(where());
          const clicked = await cdp.evaluate(cdp.isMarkdownPreview, `(() => {
            const f = document.getElementById('active-frame');
            const d = f && f.contentDocument;
            const a = d && [...d.querySelectorAll('a')].find(a => /\\.sql:\\d+$/.test(a.innerText.trim()));
            if (!a) return d ? 'no link; cells: ' + [...d.querySelectorAll('td')].slice(4, 5).map(t => t.innerHTML).join(' | ') : 'no preview';
            a.click();
            return true;
          })()`);
          check(clicked === true, `the report has no clickable file link: ${clicked}`);
          await waitFor(() => JSON.stringify(where()) !== beforeClick, 5000, "the report link to open the file");
          await sleep(500);
          return { impactMs: ms, lines: doc.lineCount, notifications: shown.length, shot: shotName, linkOpened: where(), afterClick: shot(`${label} link clicked`) };
        }
        default:
          throw new Error(`unknown scene step ${s.do}`);
      }
    });
  }
}

// ---- the checks on the synthetic project ---------------------------------------------

async function editSave(file, transform) {
  const ed = await open(file);
  const doc = ed.document;
  const original = doc.getText();
  const edit = new vscode.WorkspaceEdit();
  edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(original.length)), transform(original));
  await vscode.workspace.applyEdit(edit);
  await doc.save();
  return async () => {
    const back = new vscode.WorkspaceEdit();
    back.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), original);
    await vscode.workspace.applyEdit(back);
    await doc.save();
  };
}

async function diagnosticsRoundTrip(name, file, transform) {
  await step(`diagnostics: ${name} appears`, async () => {
    const uri = vscode.Uri.file(path.join(root(), file));
    const restore = await editSave(file, transform);
    try {
      const diags = await waitFor(() => {
        const d = vscode.languages.getDiagnostics(uri);
        return d.length > 0 ? d : undefined;
      }, 20000, "a diagnostic");
      await vscode.commands.executeCommand("workbench.actions.view.problems");
      await sleep(800);
      const shotName = shot(`diagnostic ${name}`);
      const status = await statusBarText();
      return { diagnostics: diags.map((d) => ({ line: d.range.start.line + 1, message: d.message.slice(0, 300) })), status, shot: shotName };
    } finally {
      await restore();
      facts[`restore-${name}`] = Date.now();
    }
  });
  await step(`diagnostics: ${name} clears`, async () => {
    const uri = vscode.Uri.file(path.join(root(), file));
    await waitFor(() => vscode.languages.getDiagnostics(uri).length === 0, 20000, "the diagnostic to clear");
    await waitFor(() => phase() === "ready", 20000, "ready again");
    await vscode.commands.executeCommand("workbench.action.closePanel");
    return { status: await statusBarText() };
  });
}

async function syntheticChecks() {
  const model = "models/staging/stg_customer_names.sql";
  const sat = "models/raw_vault/sat_customer_details.sql";

  await step("language id switched to plaintext: F12 and hover still answer", async () => {
    const ed = await open(model);
    await vscode.languages.setTextDocumentLanguage(ed.document, "plaintext");
    await sleep(500);
    const ed2 = editor();
    check(ed2.document.languageId === "plaintext", `language id is ${ed2.document.languageId}`);
    const pos = cursor(4, "rn");
    const defs = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", ed2.document.uri, pos);
    const hovers = await vscode.commands.executeCommand("vscode.executeHoverProvider", ed2.document.uri, pos);
    check(defs?.length > 0, "no definition with language id plaintext");
    check(hoverText(hovers).length > 0, "no hover with language id plaintext");
    await vscode.languages.setTextDocumentLanguage(ed2.document, "sql");
    return { definitions: defs.length };
  });

  await diagnosticsRoundTrip("undefined macro (Jinja)", model, (t) => t.replace("where rn = 1", "where rn = {{ no_such_macro() }}"));
  await diagnosticsRoundTrip("SQL syntax error", model, (t) => t.replace("from {{", "fromm {{"));

  await step("Lineage panel follows the editor", async () => {
    await open(sat);
    await vscode.commands.executeCommand("dbtS2.lineage.focus");
    await waitFor(async () => (await lineageText()).includes("sat_customer_details"), 15000, "the panel on sat_customer_details");
    await open("models/marts/dim_customer.sql");
    const text = await waitFor(async () => {
      const t = await lineageText();
      return t.includes("dim_customer") && !/Loading/.test(t) ? t : undefined;
    }, 15000, "the panel to follow to dim_customer");
    await sleep(800);
    return { shot: shot("lineage follows editor"), chars: text.length };
  });

  await step("Lineage panel: content security policy holds", async () => {
    const msgs = (await cdp.messages(cdp.isLineageView)) ?? [];
    const csp = msgs.filter((m) => /Content Security Policy|Refused to/i.test(m));
    const errors = msgs.filter((m) => /^(error|exception)/.test(m));
    fs.writeFileSync(path.join(OUT, "lineage-console.txt"), msgs.join("\n"));
    check(csp.length === 0, `CSP violations: ${csp.slice(0, 3).join(" / ")}`);
    return { consoleMessages: msgs.length, errors: errors.slice(0, 5) };
  });

  await step("compiled SQL beside the model follows a save", async () => {
    const ed = await open(sat);
    cursor(4, "customer_name");
    await vscode.commands.executeCommand("dbtS2.openCompiledSql");
    const compiled = await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-compiled" && d.getText().includes("customer_name")),
      15000,
      "the compiled SQL",
    );
    await sleep(800);
    const first = shot("compiled sql beside");
    await vscode.window.showTextDocument(ed.document, vscode.ViewColumn.One);
    const restore = await editSave(sat, (t) => t.replace("    s.dv_cdc_ts,", "    s.dv_cdc_ts,\n    s.customer_email as e2e_added_column,"));
    try {
      await waitFor(() => compiled.getText().includes("e2e_added_column"), 20000, "the compiled SQL to show the saved change");
      await sleep(800);
      return { first, after: shot("compiled sql after save") };
    } finally {
      await restore();
      await waitFor(() => !compiled.getText().includes("e2e_added_column"), 20000, "the compiled SQL to revert");
      await vscode.commands.executeCommand("workbench.action.closeEditorsInOtherGroups");
    }
  });

  await step("killing the server: it restarts, one notification", async () => {
    await waitFor(() => phase() === "ready", 20000, "ready before the kill");
    await clearNotifications();
    const old = server();
    // The bracket keeps pkill from matching the shell that runs it.
    execSync("pkill -9 -f 'bin/dbt-s2 ls[p]'");
    await waitFor(() => !old.running || old.status?.phase !== "ready", 5000, "the client to notice");
    await sleep(500);
    await waitFor(() => server().running && phase() === "ready", 30000, "the server to come back");
    await sleep(1500);
    const shown = await notifications();
    const shotName = shot("after kill");
    const status = await statusBarText();
    await clearNotifications();
    // The restarted server still hears about files changed outside the editor.
    const extra = path.join(root(), "models/marts/after_restart.sql");
    const models = server().status.models;
    fs.writeFileSync(extra, "select 1 as after_restart\n");
    await waitFor(() => server().status?.models === models + 1, 20000, "the new model after the restart");
    fs.rmSync(extra);
    await waitFor(() => server().status?.models === models, 20000, "the model to go again");
    check(shown.length === 1, `${shown.length} notifications: ${JSON.stringify(shown)}`);
    return { notifications: shown, status, shot: shotName };
  });
}

async function packagesChecks() {
  await step("missing packages: one notification", async () => {
    await waitFor(() => phase() === "packagesMissing", 60000, "the packagesMissing phase");
    await sleep(2000);
    const shown = await notifications();
    const shotName = shot("packages missing");
    check(shown.length === 1, `${shown.length} notifications: ${JSON.stringify(shown)}`);
    return { notifications: shown, status: await statusBarText(), shot: shotName };
  });
  await step("Install packages (clicked in the notification) works", async () => {
    check(await clickNotificationButton("Install packages"), "no Install packages button");
    const started = Date.now();
    await waitFor(() => phase() === "ready", 240000, "ready after installing packages");
    const installed = fs.readdirSync(path.join(root(), "dbt_packages"));
    await sleep(1000);
    const shown = await notifications();
    const shotName = shot("packages installed");
    await clearNotifications();
    check(installed.length > 0, "dbt_packages is empty");
    check(!shown.some((n) => /could not|error|failed/i.test(n)), `error notifications: ${JSON.stringify(shown)}`);
    return { installSeconds: Math.round((Date.now() - started) / 1000), installed, notifications: shown, status: await statusBarText(), shot: shotName };
  });
}

// ---- editor break-it runs: two projects, saves, renames, targets, branches ----------

async function editorChecks() {
  const ws = vscode.workspace.workspaceFolders[0].uri.fsPath;
  const projectOf = (name) => api.projects.all().find((s) => s.projectDir === path.join(ws, name));
  const one = path.join(ws, "one");
  const two = path.join(ws, "two");
  const openAbs = async (file) =>
    vscode.window.showTextDocument(await vscode.workspace.openTextDocument(file), { viewColumn: vscode.ViewColumn.One, preview: false });
  const hoverAt = async (file, line, find) => {
    const ed = await openAbs(file);
    const pos = cursor(line, find);
    const [hovers, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, pos));
    return { text: hoverText(hovers), ms };
  };
  const readyIn = (name, models) =>
    waitFor(() => {
      const s = projectOf(name)?.status;
      return s?.phase === "ready" && (models === undefined || s.models === models) && s.staleFiles.length === 0;
    }, 120000, `${name} ready${models === undefined ? "" : ` with ${models} models`}`);
  const errorNotes = async () => (await notifications()).filter((n) => /could not|error|failed|stopped/i.test(n));
  const totals = path.join(one, "models/marts/customer_order_totals.sql");
  const totalsText = fs.readFileSync(totals, "utf8");

  await step("two projects in one workspace: each answers for its own files", async () => {
    const startedBefore = api.projects.isStarted(projectOf("two"));
    const a = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", (await openAbs(path.join(one, "models/staging/stg_customer_names.sql"))).document.uri, cursor(4, "rn"));
    await openAbs(path.join(two, "models/staging/stg_customer_names.sql"));
    await readyIn("two");
    const b = await vscode.commands.executeCommand("vscode.executeDefinitionProvider", editor().document.uri, cursor(4, "rn"));
    await sleep(500);
    const status = await statusBarText();
    check(a?.[0]?.uri.fsPath.startsWith(one + path.sep), `F12 in one went to ${a?.[0]?.uri.fsPath}`);
    check(b?.[0]?.uri.fsPath.startsWith(two + path.sep), `F12 in two went to ${b?.[0]?.uri.fsPath}`);
    return { secondStartedBeforeItsFileOpened: startedBefore, servers: api.projects.all().length, status, shot: shot("two projects") };
  });

  await step("rapid saves: ten in about a second, the last one wins, hover stays quick", async () => {
    await clearNotifications();
    const file = path.join(one, "models/marts/dim_customer.sql");
    const ed = await openAbs(file);
    const doc = ed.document;
    const original = doc.getText();
    let slowest = 0;
    for (let i = 1; i <= 10; i++) {
      const edit = new vscode.WorkspaceEdit();
      edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), original.replace("n.customer_name_uc", `n.customer_name_uc, h.customer_bk as rapid_${i}`));
      await vscode.workspace.applyEdit(edit);
      await doc.save();
      const [, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeHoverProvider", doc.uri, new vscode.Position(0, 10)));
      slowest = Math.max(slowest, ms);
      await sleep(60);
    }
    const settled = Date.now();
    const last = await waitFor(async () => {
      const h = await hoverAt(file, 1, "rapid_10");
      return h.text.startsWith("**rapid_10**") ? h : undefined;
    }, 20000, "hover to know the column of the last save");
    const lastSaveSeenMs = Date.now() - settled;
    const back = new vscode.WorkspaceEdit();
    back.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), original);
    await vscode.workspace.applyEdit(back);
    await doc.save();
    await readyIn("one");
    const errors = await errorNotes();
    check(last.text.startsWith("**rapid_10**"), `hover after the last save: ${last.text.slice(0, 80)}`);
    check(errors.length === 0, `notifications: ${JSON.stringify(errors)}`);
    check(slowest < 1000, `a hover took ${slowest} ms during the saves`);
    return { slowestHoverMsDuringSaves: slowest, lastSaveSeenMs };
  });

  await step("rename a model file: lineage follows the new name", async () => {
    const renamed = path.join(one, "models/marts/order_totals_renamed.sql");
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    await vscode.workspace.fs.rename(vscode.Uri.file(totals), vscode.Uri.file(renamed));
    try {
      // The status does not say that a rename is unread: ask until the server answers for the new file.
      const hover = await waitFor(async () => {
        const found = await hoverAt(renamed, 1, "total_amount");
        return found.text.startsWith("**total_amount**") ? found : undefined;
      }, 30000, "a hover in the renamed file");
      await readyIn("one", 9);
      return { hover: hover.text.split("\n")[0] };
    } finally {
      // Later steps need the file where it was, whatever happened here.
      await vscode.commands.executeCommand("workbench.action.closeAllEditors");
      await vscode.workspace.fs.rename(vscode.Uri.file(renamed), vscode.Uri.file(totals));
      await readyIn("one", 9);
    }
  });

  await step("delete a model file: it leaves the index, and comes back", async () => {
    await vscode.workspace.fs.delete(vscode.Uri.file(totals));
    await readyIn("one", 8);
    fs.writeFileSync(totals, totalsText);
    await readyIn("one", 9);
    const errors = await errorNotes();
    check(errors.length === 0, `notifications: ${JSON.stringify(errors)}`);
    return { models: projectOf("one").status.models };
  });

  await step("a model deleted while the project is read again", async () => {
    void vscode.commands.executeCommand("dbtS2.reindex");
    fs.rmSync(totals);
    await sleep(300);
    await readyIn("one", 8);
    fs.writeFileSync(totals, totalsText);
    await readyIn("one", 9);
    const errors = await errorNotes();
    check(errors.length === 0, `notifications: ${JSON.stringify(errors)}`);
    return { models: projectOf("one").status.models };
  });

  await step("switch target: an unknown one is named, switching back recovers", async () => {
    await openAbs(path.join(one, "models/marts/dim_customer.sql"));
    const config = vscode.workspace.getConfiguration("dbtS2");
    await config.update("target", "nope", vscode.ConfigurationTarget.Workspace);
    const bad = await waitFor(() => (projectOf("one").status?.phase === "error" ? projectOf("one").status : undefined), 30000, "an error status");
    await sleep(800);
    const status = await statusBarText();
    const shotName = shot("unknown target");
    const shown = await notifications();
    await config.update("target", undefined, vscode.ConfigurationTarget.Workspace);
    await readyIn("one", 9);
    await clearNotifications();
    check(bad.message.includes("nope"), `the status does not name the target: ${bad.message}`);
    return { message: bad.message, status, notifications: shown, shot: shotName };
  });

  await step("missing env var in a model is named", async () => {
    const envy = path.join(one, "models/marts/envy.sql");
    fs.writeFileSync(envy, "select '{{ env_var('E2E_NOT_SET') }}' as x\n");
    await openAbs(envy);
    const shown = () => vscode.languages.getDiagnostics(vscode.Uri.file(envy)).map((d) => d.message);
    const names = (messages) => messages.some((message) => message.includes("E2E_NOT_SET"));
    // Until the project has read the new file, it is checked as scratch SQL.
    await waitFor(() => names(shown()), 30000, "a diagnostic that names the variable").catch(() => undefined);
    await sleep(800);
    const messages = shown();
    const status = projectOf("one").status;
    const shotName = shot("missing env var");
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    fs.rmSync(envy);
    await readyIn("one", 9);
    check(names(messages), `diagnostics: ${JSON.stringify(messages)}`);
    check(!messages.some((message) => message.includes("scratch file")), `a scratch hint on a model: ${JSON.stringify(messages)}`);
    return { diagnostics: messages.map((message) => message.slice(0, 200)), statusMessage: status.message, shot: shotName };
  });

  await step("switch git branch: 300 files appear and go, the editor stays responsive", async () => {
    const git = (args) => execSync(`git -c user.name=e2e -c user.email=e2e@example.invalid ${args}`, { cwd: two, stdio: "pipe" }).toString();
    git("init -q -b main");
    git("add -A");
    git("commit -qm base");
    git("checkout -qb wide");
    fs.mkdirSync(path.join(two, "models/wide"));
    for (let i = 0; i < 300; i++)
      fs.writeFileSync(path.join(two, `models/wide/wide_${i}.sql`), `select hub_customer_hkey, customer_bk as bk_${i} from {{ ref('hub_customer') }}\n`);
    git("add -A");
    git("commit -qm wide");
    await readyIn("two", 309);
    git("checkout -q main");
    const started = Date.now();
    let slowest = 0;
    const probe = path.join(two, "models/staging/stg_customer_names.sql");
    const doc = await vscode.workspace.openTextDocument(probe);
    const poll = setInterval(async () => {
      const [, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeHoverProvider", doc.uri, new vscode.Position(3, 7)));
      slowest = Math.max(slowest, ms);
    }, 200);
    try {
      await readyIn("two", 9);
      const toMain = Date.now() - started;
      git("checkout -q wide");
      const again = Date.now();
      await readyIn("two", 309);
      const toWide = Date.now() - again;
      check(slowest < 1000, `a hover took ${slowest} ms while the branch changed`);
      return { toMainMs: toMain, toWideMs: toWide, slowestHoverMs: slowest };
    } finally {
      clearInterval(poll);
    }
  });

  // ---- loose SQL files: each goes to exactly one project, the nearest ----
  /** The servers that analysed each document, from the first one on. */
  const analysedBy = new Map();
  const watchAnalysed = () => {
    for (const s of api.projects.all()) {
      s.onDidAnalyse((p) => {
        if (!analysedBy.has(p.uri)) analysedBy.set(p.uri, new Set());
        analysedBy.get(p.uri).add(s.projectDir);
      });
    }
  };
  const looseText = "select * from {{ ref('no_such_model') }};\nselect upper(customer_bk), count(*) from {{ ref('hub_customer') }};\n";
  /** One server told it analysed the file; the hover on a model name and the problems come once. */
  const checkOneAnswer = async (file, expectedProject, expectedRestarts) => {
    const restartsBefore = api.projects.restarts.length;
    const ed = await openAbs(file);
    const uri = ed.document.uri;
    await waitFor(() => analysedBy.get(uri.toString())?.size >= 1, 120000, `a server to analyse ${path.basename(file)}`);
    await sleep(2500);
    const route = api.projects.routeFor(ed.document);
    check(route?.scratch === true && route.server.projectDir === expectedProject, `${file} goes to ${route?.server.projectDir}, scratch ${route?.scratch}`);
    const servers = [...(analysedBy.get(uri.toString()) ?? [])];
    check(servers.length === 1 && servers[0] === expectedProject, `analysed by ${JSON.stringify(servers)}`);
    const pos = new vscode.Position(1, looseText.split("\n")[1].indexOf("upper") + 2);
    const hovers = await waitFor(async () => {
      const found = await vscode.commands.executeCommand("vscode.executeHoverProvider", uri, pos);
      return found?.length ? found : undefined;
    }, 30000, "a hover on the function upper");
    await sleep(1500);
    const again = await vscode.commands.executeCommand("vscode.executeHoverProvider", uri, pos);
    check(hovers.length === 1 && again.length === 1, `${hovers.length} then ${again.length} hover cards`);
    const problems = vscode.languages.getDiagnostics(uri).map((d) => `${d.source}: ${d.message}`);
    check(problems.length >= 1 && new Set(problems).size === problems.length, `problems: ${JSON.stringify(problems)}`);
    const line = await statusTooltipLine(`Scratch SQL: names come from the project ${path.basename(expectedProject)}.`);
    check(line, "the status bar's tooltip does not name the project");
    // A file inside a workspace folder has its server already; one outside restarts its project's server, once.
    const restarts = api.projects.restarts.slice(restartsBefore);
    check(restarts.length === expectedRestarts, `${restarts.length} restarts (${JSON.stringify(restarts.map((r) => `${path.basename(r.project)}: ${r.why}${r.detail ? ` (${r.detail})` : ""}`))}), expected ${expectedRestarts}`);
    return { servers, restarts: restarts.length, hover: hoverText(hovers).split("\n")[0], problems, tooltip: line, shot: shot(`loose file ${path.basename(path.dirname(file))}`) };
  };

  await step("a loose file among two projects goes to the nearest, and one server answers it: one hover card, one set of problems", async () => {
    watchAnalysed();
    const notes = path.join(ws, "notes");
    fs.mkdirSync(notes, { recursive: true });
    fs.writeFileSync(path.join(notes, "checks.sql"), looseText);
    // /ws/one and /ws/two are equally near: the first in the window's order.
    return checkOneAnswer(path.join(notes, "checks.sql"), one, 0);
  });

  await step("a file outside every workspace folder goes to the nearest project too", async () => {
    const outside = path.join(path.dirname(ws), "elsewhere");
    fs.mkdirSync(outside, { recursive: true });
    fs.writeFileSync(path.join(outside, "checks.sql"), looseText);
    check(!vscode.workspace.workspaceFolders.some((f) => path.join(outside, "checks.sql").startsWith(f.uri.fsPath + path.sep)), "the file is inside a workspace folder");
    return checkOneAnswer(path.join(outside, "checks.sql"), one, 1);
  });

  await step("close during indexing (checked after exit: no server left running)", async () => {
    void vscode.commands.executeCommand("dbtS2.reindex");
    await sleep(50);
    return { phase: projectOf("two").status?.phase };
  });
}

// ---- live mode (scenario live: the fixture warehouse, run through fixture-warehouse.sh) ----

const GOLDENS = path.join(__dirname, "../../server/fixtures/live/goldens/messages.md");
function golden(name) {
  const section = fs.readFileSync(GOLDENS, "utf8").split(/^## /m).find((s) => s.startsWith(`${name}\n`));
  const match = section && /```\n([\s\S]*?)\n```/.exec(section);
  check(match, `no golden ${name}`);
  return match[1];
}

const LIVE_HOST = process.env.E2E_LIVE_HOST ?? "127.0.0.1";
const LIVE_PORT = process.env.E2E_LIVE_PORT ?? "3306";
const LIVE_USER = process.env.E2E_LIVE_USER ?? "dbt_s2_dev";
const LIVE_DB = process.env.E2E_LIVE_DB ?? "dbt_s2_fixture";
const asRun = (text) =>
  text.replaceAll("dbt_s2_dev", LIVE_USER).replaceAll("127.0.0.1:3306", `${LIVE_HOST}:${LIVE_PORT}`).replaceAll("dbt_s2_fixture", LIVE_DB);
const oneSpace = (text) => String(text ?? "").replace(/\s+/g, " ").trim();

/** Runs `fn(document)` (source text) in the Results webview; undefined when it is not open. */
async function inResults(fn) {
  for (const target of (await cdp.targets()).filter(cdp.isDbtS2View)) {
    const answer = await cdp.evaluate(
      (t) => t.id === target.id,
      `(async () => {
        const frame = document.getElementById('active-frame');
        const doc = frame && frame.contentDocument;
        if (!doc || !doc.querySelector('.results')) return { found: false };
        return { found: true, value: await (${fn})(doc) };
      })()`,
    );
    if (answer?.found) return answer.value;
  }
  return undefined;
}

/** Runs `fn(document)` (source text) in the Query Plan diagram's webview; undefined when it is not open. */
async function inPlan(fn) {
  for (const target of (await cdp.targets()).filter(cdp.isDbtS2View)) {
    const answer = await cdp.evaluate(
      (t) => t.id === target.id,
      `(async () => {
        const frame = document.getElementById('active-frame');
        const doc = frame && frame.contentDocument;
        if (!doc || !doc.querySelector('.plan-app, .plan-notice')) return { found: false };
        return { found: true, value: await (${fn})(doc) };
      })()`,
    );
    if (answer?.found) return answer.value;
  }
  return undefined;
}

const resultsHeader = () => inResults("(d) => d.querySelector('.header')?.innerText ?? ''");

async function waitForHeader(test, timeoutMs, what) {
  return waitFor(async () => {
    const header = await resultsHeader();
    return header && test(header) ? header : undefined;
  }, timeoutMs, what);
}

/** The rows are on screen: not running any more, and the frame painted before a screenshot. */
async function settled() {
  await waitFor(() => inResults("(d) => !d.querySelector('.elapsed') && d.querySelectorAll('[role=row][aria-rowindex]').length > 1"), 15000, "the rows on screen");
  await sleep(700);
}

/** The header is visible text, whole: not cut and not only in a tooltip. */
async function headerWhole(expected) {
  const shown = await inResults("(d) => { const h = d.querySelector('.header'); const r = h.getBoundingClientRect(); return { text: h.innerText, cut: h.scrollWidth > h.clientWidth, visible: r.width > 0 && r.height > 0, width: d.documentElement.clientWidth }; }");
  check(shown.text === expected && !shown.cut && shown.visible, `the header in the Results view: ${JSON.stringify(shown)}`);
  return shown.width;
}

/** Clicks the first button in the Results webview whose text is `label`. */
const clickInResults = (label) =>
  inResults(`(d) => { const b = [...d.querySelectorAll('button')].find(b => b.innerText.trim() === ${JSON.stringify(label)}); if (!b) return false; b.click(); return true; }`);

async function pressKeys(key, code, keyCode, modifiers) {
  await focusEditor();
  await cdp.press(key, code, keyCode, modifiers);
}
const ALT = 1;
const SHIFT = 8;
const previewModelKey = () => pressKeys("Enter", "Enter", 13, ALT);
const previewCteKey = () => pressKeys("Enter", "Enter", 13, ALT | SHIFT);

/** Picks an item of the quick pick that is open, by typing its label and pressing Enter. */
async function pickQuick(label) {
  await waitFor(() => cdp.workbench("!!document.querySelector('.quick-input-widget .quick-input-list .monaco-list-row')"), 5000, "the quick pick");
  await cdp.type(label);
  await sleep(300);
  await cdp.press("Enter", "Enter", 13);
}

// ---- scratch SQL on another target (steps 18 to 31 of liveChecks, with 19b) ----

const ALIAS_HOST = process.env.E2E_LIVE_ALIAS_HOST ?? "localhost";
const SCALE_DB = process.env.E2E_LIVE_SCALE_DB ?? "dbt_s2_scale";
const SCRATCH_ORDERS = "queries/orders.sql";
const SCRATCH_PAYMENTS = "queries/payments.sql";

/** The open modal question: its title, detail and buttons; undefined when there is none. */
const dialogShown = () =>
  cdp.workbench("(() => { const d = document.querySelector('.monaco-dialog-box'); return d ? { title: d.querySelector('.dialog-message-text')?.innerText ?? '', detail: d.querySelector('.dialog-message-detail')?.innerText ?? '', buttons: [...d.querySelectorAll('.dialog-buttons .monaco-button')].map(b => b.innerText.trim()) } : undefined; })()");

const clickDialogButton = (label) =>
  cdp.workbench(`(() => { const b = [...document.querySelectorAll('.monaco-dialog-box .dialog-buttons .monaco-button')].find(b => b.innerText.trim() === ${JSON.stringify(label)}); if (!b) return false; b.click(); return true; })()`);

/** The status bar entry that names the target of the scratch SQL file in front; undefined when it is not shown. */
const targetLabel = () =>
  cdp.workbench("(() => { const e = [...document.querySelectorAll('.statusbar [aria-label]')].find(e => (e.getAttribute('aria-label') || '').startsWith('dbt S2 SQL target') && e.offsetParent !== null); return e ? e.getAttribute('aria-label') : undefined; })()");

const clickTargetLabel = () =>
  cdp.workbench("(() => { const e = [...document.querySelectorAll('.statusbar [aria-label]')].find(e => (e.getAttribute('aria-label') || '').startsWith('dbt S2 SQL target') && e.offsetParent !== null); const a = e && (e.matches('a') ? e : e.querySelector('a') ?? e); if (!a) return false; a.click(); return true; })()");

/**
 * Whether an entry of the statement log is of the user's own work: the `interactive` channel (checks on save, explains, profiles)
 * or one of the four lanes, `query 1` to `query 4`, on which a preview, a scratch statement and a file run each run. The other
 * channel, `metadata`, is dbt S2's own reading.
 */
const fromTheUser = (entry) => entry.channel === "interactive" || /^query [1-4]$/.test(entry.channel);

/** What a session writes as it opens, before the statement it was opened for: a lane opens its own the first time it is used. */
const opensSession = (entry) => entry.head.includes("(new session)");

/** The statements the user's work sent, out of entries of the log: no session's own opening, so that a count is of the statements run. */
const statementsOf = (entries) => entries.filter((entry) => fromTheUser(entry) && !opensSession(entry));

/**
 * The session openings in `entries` after which nothing ran on their channel: a session that was opened and left idle. The statement
 * that a lane opens its session for follows the opening on the lane's channel, so an opening with a statement after it is that
 * statement's own; one without is a connection nobody asked for.
 */
const idleOpenings = (entries) =>
  entries.filter((entry, at) => opensSession(entry) && !entries.slice(at + 1).some((later) => later.channel === entry.channel && !opensSession(later)));

/** What the server wrote to its statement log so far, oldest first: `channel` is `interactive`, `metadata` or a lane, `query 1` to `query 4`. */
let statementLogFile;
async function statementLog() {
  if (!statementLogFile) {
    await vscode.commands.executeCommand("dbtS2.showStatementLog");
    const doc = await waitFor(() => vscode.window.visibleTextEditors.map((e) => e.document).find((d) => d.uri.fsPath.endsWith("statements.sql")), 10000, "the statement log");
    statementLogFile = doc.uri.fsPath;
  }
  return fs
    .readFileSync(statementLogFile, "utf8")
    .split(/^-- \d{4}-\d\d-\d\d \d\d:\d\d:\d\d UTC · /m)
    .slice(1)
    .map((entry) => {
      const [head, ...sql] = entry.split("\n");
      return { channel: head.split(" · ")[0], head, sql: sql.join("\n").trim() };
    });
}

/**
 * The statements sent since `before` entries of the log, once one of them names `relation` (a new connection
 * logs its own two first); `unasked`: and no question is open.
 */
async function sentSince(before, relation, unasked = false) {
  return waitFor(async () => {
    const dialog = unasked && (await dialogShown());
    if (dialog) throw new Error(`asked: ${dialog.title}`);
    const fresh = (await statementLog()).slice(before).filter(fromTheUser);
    return fresh.some((e) => e.sql.includes(relation)) ? fresh : undefined;
  }, 30000, `a statement naming ${relation} in the log`);
}

/** Ctrl+Enter on the first line of a scratch file of the project. */
async function runScratchFile(file) {
  const ed = await open(file);
  ed.selection = new vscode.Selection(0, 0, 0, 0);
  await pressKeys("Enter", "Enter", 13, CTRL);
}

/** The result's header, once it satisfies `test`, while no question is asked. */
const headerUnasked = (test, what) =>
  waitFor(async () => {
    const dialog = await dialogShown();
    if (dialog) throw new Error(`asked: ${dialog.title}`);
    const header = await resultsHeader();
    return header && test(header) ? header : undefined;
  }, 30000, what);

/** Waits until the target picker of the file in front is shown: a quick pick that was closed leaves its rows in the page. */
const targetPickerShown = () =>
  waitFor(async () => {
    const p = await quickPickShown();
    return p?.title.startsWith("dbt S2: run ") && p.rows.length ? p : undefined;
  }, 10000, "the target picker");

/** The target of the file's status bar entry once it is `name`, picked from the quick pick that a click on it opens. */
async function chooseFromStatusBar(name) {
  check(await clickTargetLabel(), "no SQL target in the status bar to click");
  await targetPickerShown();
  await pickQuick(name);
  return waitFor(async () => ((await targetLabel()) === `dbt S2 SQL target: ${name === "Editor's target" ? "default" : name}` ? name : undefined), 10000, `the status bar to name ${name}`);
}

/** Chooses a target for the file in front by typing its name after Other target…; the screenshot of the box. */
async function chooseTypedTarget(name) {
  // The entry follows the editor in front a moment after it changes (step 30 switches files right before this).
  await waitFor(targetLabel, 10000, "the SQL target in the status bar");
  check(await clickTargetLabel(), "could not click the SQL target");
  await targetPickerShown();
  await pickQuick("Other target");
  await waitFor(async () => ((await quickPickShown())?.title === "dbt S2: target name" ? true : undefined), 10000, "the box for a target name");
  await cdp.type(name);
  await sleep(300);
  const boxShot = shot(`target name ${name}`);
  await cdp.press("Enter", "Enter", 13);
  await waitFor(async () => ((await targetLabel()) === `dbt S2 SQL target: ${name}` ? true : undefined), 10000, `the status bar to name ${name}`);
  return boxShot;
}

/** What the Results panel shows: its header, its buttons, and whether it says that something runs. */
const panelState = () =>
  inResults(`(d) => ({ header: d.querySelector('.header')?.innerText ?? '', buttons: [...d.querySelectorAll('button')].map(b => b.innerText.trim()), running: !!d.querySelector('.elapsed') })`);
const claimsRunning = (panel) => panel.running || /Running/.test(panel.header) || panel.buttons.includes("Cancel");

/** The Results panel while a question is open: it must not say that anything runs. */
async function panelWhileAsked() {
  const panel = await waitFor(panelState, 10000, "the Results panel");
  check(!claimsRunning(panel), `the Results panel claims that a statement runs while the question is open: ${JSON.stringify(panel)}`);
  return panel;
}

// ---- queries side by side: the row of tabs, Keep alive and the four lanes (steps 41 to 43 of liveChecks) ----

/**
 * The tabs of the Results panel's row of queries, left to right: `label` (`name · 12 s` while it runs, `name · done` after),
 * `state` (`running`, `done`, `failed`, `cancelled`, `timedOut`, ...), `open`, and the `tip` that says whether it is kept alive.
 * Empty while the panel holds one query, for no row is drawn then; undefined while the panel is not open.
 */
const queryTabs = () =>
  inResults(`(d) => [...d.querySelectorAll('.query-tabs .qtab')].map((t) => ({
    label: t.querySelector('.qtab-label').innerText,
    state: [...t.classList].find((c) => c.startsWith('state-')).slice(6),
    open: t.classList.contains('open'),
    tip: t.querySelector('.qtab-main').title,
    close: t.querySelector('.qtab-close').getAttribute('aria-label'),
  }))`);

/** The name of a tab: its label up to the dot that the state or the seconds follow. */
const tabName = (tab) => tab.label.split(" · ")[0];
const tabNamed = (tabs, name) => (tabs ?? []).find((tab) => tabName(tab) === name);
const runningTabs = async () => ((await queryTabs()) ?? []).filter((tab) => tab.state === "running");

/** Clicks the tab named `name` (`open`), or its ✕ (`close`); false when the row has no such tab. */
const clickTab = (name, part) =>
  inResults(`(d) => {
    const tab = [...d.querySelectorAll('.query-tabs .qtab')].find((t) => t.querySelector('.qtab-label').innerText.split(' · ')[0] === ${JSON.stringify(name)});
    const button = tab?.querySelector(${JSON.stringify(part === "close" ? ".qtab-close" : ".qtab-main")});
    if (!button) return false;
    button.click();
    return true;
  }`);

/** Closes a tab with its ✕ and waits for it to go; a query that runs is cancelled with it. */
async function closeTab(name) {
  check(await clickTab(name, "close"), `no ✕ on the tab ${name}`);
  await waitFor(async () => (tabNamed(await queryTabs(), name) ? undefined : true), 10000, `the tab ${name} to go`);
}

/** Closes the tabs of the row that are not among `keep`; a single query has no row to close it from, and stays. */
async function closeTabsExcept(keep) {
  for (let closed = 0; closed < 12; closed++) {
    const tabs = (await queryTabs()) ?? [];
    const extra = tabs.find((tab) => !keep.includes(tabName(tab)));
    if (!extra) return tabs;
    await closeTab(tabName(extra));
  }
  throw new Error(`more than 12 tabs to close: ${JSON.stringify((await queryTabs())?.map((t) => t.label))}`);
}

/** Keep alive of the open query: whether the switch is on, and flipping it; undefined and false while the panel shows no such switch. */
const keepAliveOn = () => inResults("(d) => { const s = d.querySelector('button[role=switch]'); return s ? s.getAttribute('aria-checked') === 'true' : undefined; }");
const flipKeepAlive = () => inResults("(d) => { const s = d.querySelector('button[role=switch]'); if (!s) return false; s.click(); return true; }");

/** What the open query's running line says: `Running · 14 s · kept alive`, or `· stops at 8 s`; empty when nothing runs in the panel. */
const runningLine = () => inResults("(d) => d.querySelector('.elapsed')?.innerText ?? ''");

/** The seconds a running line counts, `Running · 1 min 05 s` as 65. */
function secondsOf(line) {
  const found = /^Running · (?:(\d+) min (\d+)|([\d.]+)) s/.exec(line);
  return found ? (found[3] !== undefined ? Number(found[3]) : Number(found[1]) * 60 + Number(found[2])) : undefined;
}

/** What the problem of the open result says, with the buttons of the panel. */
const problemShown = () =>
  inResults("(d) => ({ text: d.querySelector('.problem p')?.innerText ?? '', buttons: [...d.querySelectorAll('button')].map((b) => b.innerText.trim()), header: d.querySelector('.header')?.innerText ?? '' })");

/** A screenshot of the screen as the panel painted it: the frame that a click or a result asks for is not on it yet. */
async function painted(name) {
  await sleep(700);
  return shot(name);
}

/** Sets `dbtS2.live.timeoutSeconds` for the window while `fn` runs; the setting is as it was after it. */
async function withTimeLimit(seconds, fn) {
  const config = vscode.workspace.getConfiguration("dbtS2");
  await config.update("live.timeoutSeconds", seconds, vscode.ConfigurationTarget.Workspace);
  try {
    return await fn();
  } finally {
    await config.update("live.timeoutSeconds", undefined, vscode.ConfigurationTarget.Workspace);
  }
}

/** Clicks `label` in the menu beside the run button of the editor title. */
async function clickRunMenu(label) {
  const arrow = await cdp.workbench(`(() => {
    const arrow = document.querySelector('.editor-actions .monaco-dropdown-with-primary .dropdown-label') ?? document.querySelector('.editor-actions .monaco-dropdown .dropdown-label');
    if (!arrow) return false;
    for (const type of ['mousedown', 'mouseup', 'click']) arrow.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, detail: 1 }));
    return true;
  })()`);
  const actions = await cdp.workbench("[...document.querySelectorAll('.editor-actions .action-item')].map(e => e.className + ' | ' + (e.getAttribute('aria-label') || e.innerText || '').trim())");
  check(arrow, `no run button in the editor title: ${JSON.stringify(actions)}`);
  const items = await waitFor(
    () => cdp.workbench("(() => { const items = [...document.querySelectorAll('.monaco-menu .action-item')].map(i => (i.innerText || '').trim()); return items.length ? items : undefined; })()"),
    5000,
    `the run button's menu; the title shows ${JSON.stringify(actions)}`,
  );
  // The menu answers the keyboard: a click event on its item is not what its items listen to.
  let focused = "";
  for (let i = 0; i <= items.length && !focused.startsWith(label); i++) {
    await cdp.press("ArrowDown", "ArrowDown", 40);
    await sleep(150);
    focused = await cdp.workbench("(document.querySelector('.monaco-menu .action-item.focused')?.innerText || '').trim()");
  }
  check(focused.startsWith(label), `no ${label} in the run button's menu: ${JSON.stringify(items)}`);
  await cdp.press("Enter", "Enter", 13);
  return items;
}

async function liveChecks() {
  await step("1 start: offline, the share of certain columns", async () => {
    const text = await waitFor(async () => {
      const t = await statusBarText();
      return /models · \d+\.\d% certain · offline/.test(t) ? t : undefined;
    }, 20000, "the status bar to read … certain · offline");
    facts.offlineStatus = text;
    return { status: text, shot: shot("1 start offline") };
  });

  await step("2 Go Live from the status menu: the consent prompt equals the golden", async () => {
    void vscode.commands.executeCommand("dbtS2.statusMenu");
    await pickQuick("Go live");
    const dialog = await waitFor(
      () => cdp.workbench("(() => { const d = document.querySelector('.monaco-dialog-box'); return d ? { title: d.querySelector('.dialog-message-text')?.innerText ?? '', detail: d.querySelector('.dialog-message-detail')?.innerText ?? '', buttons: [...d.querySelectorAll('.dialog-buttons .monaco-button')].map(b => b.innerText.trim()) } : undefined; })()"),
      15000,
      "the consent prompt",
    );
    const shotName = shot("2 consent prompt");
    const expected = asRun(golden("consent-prompt"));
    const shown = `${dialog.title}\n\n${dialog.detail}`;
    check(oneSpace(shown) === oneSpace(expected), `the prompt reads:\n${shown}\n--- expected:\n${expected}`);
    check(dialog.buttons.includes("Go live"), `buttons: ${dialog.buttons.join(", ")}`);
    const clicked = await cdp.workbench("(() => { const b = [...document.querySelectorAll('.monaco-dialog-box .dialog-buttons .monaco-button')].find(b => b.innerText.trim() === 'Go live'); if (!b) return false; b.click(); return true; })()");
    check(clicked, "could not click Go live");
    return { title: dialog.title, buttons: dialog.buttons, shot: shotName };
  });

  await step("3 live: 100.0% certain · live (default), the report tab and the notification", async () => {
    const text = await waitFor(async () => {
      const t = await statusBarText();
      return /100\.0% certain · live \(default\)/.test(t) ? t : undefined;
    }, 90000, "the status bar to read 100.0% certain · live (default)");
    const tab = await waitFor(
      () => vscode.window.tabGroups.all.flatMap((g) => g.tabs).map((t) => t.label).find((l) => l.includes("Warehouse columns") && l.includes("live_shop")),
      15000,
      "the report tab",
    );
    await sleep(1000);
    const shotName = shot("3 live, report and notification");
    const shown = await notifications();
    const notice = shown.find((n) => /^Warehouse columns read: /.test(n));
    check(notice, `no sync notification among ${JSON.stringify(shown)}`);
    check(/\d+\.\d% of columns are now traced with certainty \(\d+\.\d% from YAML alone\)/.test(notice), `the notification reads: ${notice}`);
    await clearNotifications();
    return { status: text, tab, notification: notice, shot: shotName };
  });

  const payments = "models/marts/order_payments.sql";
  await step("4 order_payments: code lenses, Alt+Enter shows rows", async () => {
    const ed = await open(payments);
    const lenses = await waitFor(async () => {
      const found = await vscode.commands.executeCommand("vscode.executeCodeLensProvider", ed.document.uri, 10);
      const titles = (found ?? []).map((l) => l.command?.title).filter(Boolean);
      return titles.length > 0 ? titles : undefined;
    }, 10000, "code lenses");
    check(lenses.includes("Preview"), `code lenses: ${lenses.join(", ")}`);
    for (const cte of ["orders", "payments", "paid"]) check(lenses.some((t) => t === `Preview ${cte}`), `no lens for CTE ${cte}: ${lenses.join(", ")}`);
    cursor(1, "with");
    await previewModelKey();
    const header = await waitForHeader((h) => h.startsWith("order_payments · default · ") && !/Previewing/.test(h), 30000, "the order_payments header");
    check(/^order_payments · default · 200 rows, more exist · [\d.]+ s$/.test(header), `header: ${header}`);
    const rows = await inResults("(d) => d.querySelectorAll('[role=row][aria-rowindex]').length");
    check(rows > 1, `${rows} rows in the grid`);
    const panelWidth = await headerWhole(header);
    const readTabs = () => cdp.workbench("[...document.querySelectorAll('.part.panel .composite-bar .action-item .action-label')].map(e => (e.getAttribute('aria-label') || e.innerText || '').trim())");
    // Results opening offers the Lineage tab again: VS Code can have dropped it while the panel was closed.
    const both = (tabs) => tabs.some((t) => t.startsWith("Lineage")) && tabs.some((t) => t.startsWith("Results"));
    let tabs = await readTabs();
    for (let i = 0; i < 25 && !both(tabs); i++) {
      await sleep(200);
      tabs = await readTabs();
    }
    if (!both(tabs)) {
      const commands = await vscode.commands.getCommands(true);
      const known = ["dbtS2.lineage.focus", "dbtS2.results.focus", "workbench.view.extension.dbtS2Panel", "workbench.view.extension.dbtS2Results"].filter((c) => commands.includes(c));
      await sleep(3000);
      check(false, `panel tabs: ${JSON.stringify(tabs)}; 3 s later: ${JSON.stringify(await readTabs())}; commands known: ${JSON.stringify(known)}`);
    }
    await settled();
    return { lenses, header, panelWidth, tabs, shot: shot("4 order_payments rows") };
  });

  await step("5 the trace icon of a column header traces that column under Trace Column", async () => {
    const clicked = await inResults("(d) => { const h = [...d.querySelectorAll('.head-cell')].find(h => h.querySelector('.head-name')?.innerText === 'paid_amount'); const b = h && h.querySelector('.trace-button'); if (!b) return b === null ? 'no icon' : 'no header'; b.click(); return b.getAttribute('title'); }");
    check(clicked === "Trace paid_amount to its sources and uses", `the paid_amount header: ${clicked}`);
    // The Trace Column row says which column, is open, and has the two ends of the trace below it.
    const found = await waitFor(async () => {
      const at = rowsBelow(await actionRows(), "Trace Column");
      return at && at.row.text.includes("paid_amount") && at.below.some((r) => r.text === "Comes from") ? at : undefined;
    }, 10000, "the trace of paid_amount under Trace Column");
    check(found.row.expanded === "true", `the Trace Column row is not open: aria-expanded ${found.row.expanded}`);
    check(found.below.some((r) => r.text === "Feeds into"), `rows below Trace Column: ${found.below.map((r) => r.text).join(" | ")}`);
    await sleep(800);
    return { description: found.row.text, trace: (await columnTraceText()).slice(0, 300), shot: shot("5 column trace from header") };
  });

  await step("6 Enter on a cell opens the detail pane", async () => {
    const opened = await inResults(`async (d) => {
      const grid = d.querySelector('.grid');
      grid.focus();
      for (const key of ['ArrowRight', 'Enter']) {
        grid.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
        await new Promise(r => setTimeout(r, 50));
      }
      await new Promise(r => setTimeout(r, 200));
      return d.querySelector('.detail')?.innerText ?? '';
    }`);
    check(opened, "no detail pane");
    return { detail: opened.slice(0, 200), shot: shot("6 detail pane") };
  });

  await step("7 cursor in CTE paid, Alt+Shift+Enter previews paid", async () => {
    const ed = await open(payments);
    cursor(ed.document.getText().split("\n").findIndex((l) => l.includes("sum(paid_amount)")) + 1, "sum(paid_amount)");
    await previewCteKey();
    const header = await waitForHeader((h) => h.startsWith("paid · order_payments · default · "), 30000, "the paid header");
    await headerWhole(header);
    await settled();
    return { header, shot: shot("7 cte paid") };
  });

  await step("8 orders_incremental: incremental run, then full refresh", async () => {
    await open("models/marts/orders_incremental.sql");
    await previewModelKey();
    const header = await waitForHeader((h) => h.startsWith("orders_incremental · default · "), 30000, "the orders_incremental header");
    check(header.includes("incremental run"), `header: ${header}`);
    const labels = await inResults("(d) => [...d.querySelectorAll('.segmented .button')].map(b => b.innerText.trim())");
    check(JSON.stringify(labels) === JSON.stringify(["incremental run", "full refresh"]), `toggle: ${JSON.stringify(labels)}`);
    await headerWhole(header);
    await sleep(700);
    const first = shot("8 incremental run");
    check(await clickInResults("full refresh"), "could not click full refresh");
    const after = await waitForHeader((h) => h.startsWith("orders_incremental · default · ") && !h.includes("incremental run") && h !== header, 30000, "the full refresh header");
    await sleep(700);
    return { incremental: header, fullRefresh: after, shots: [first, shot("8 full refresh")] };
  });

  await step("9 slow_orders: running, Cancel, cancelled within 1.5 s", async () => {
    await open("models/marts/slow_orders.sql");
    await previewModelKey();
    await waitFor(() => inResults("(d) => !!d.querySelector('.elapsed')"), 15000, "the running state");
    await sleep(1500);
    const running = shot("9 running");
    const clickedAt = Date.now();
    check(await clickInResults("Cancel"), "no Cancel button");
    const header = await waitForHeader((h) => /^slow_orders · default · cancelled after [\d.]+ s$/.test(h), 1500, "the cancelled header within 1.5 s");
    const msAfterClick = Date.now() - clickedAt;
    await headerWhole(header);
    await sleep(700);
    return { header, msAfterClick, shots: [running, shot("9 cancelled")] };
  });

  await step("10 customer_orders: stg_customers is not built, so it is computed on the fly", async () => {
    await open("models/marts/customer_orders.sql");
    await previewModelKey();
    const header = await waitForHeader((h) => h.startsWith("customer_orders · default · ") && !/Previewing/.test(h), 30000, "the customer_orders header");
    check(/^customer_orders · default · \d+ rows? · [\d.]+ s · 1 computed on the fly$/.test(header), `header: ${header}`);
    await headerWhole(header);
    await settled();
    return { header, shot: shot("10 computed on the fly") };
  });

  await step("11 Open SQL shows the upstream model as a CTE of what was sent", async () => {
    check(await clickInResults("Open SQL"), "no Open SQL button");
    const doc = await waitFor(() => vscode.window.visibleTextEditors.map((e) => e.document).find((d) => d.uri.scheme === "dbt-s2-sent"), 10000, "the SQL document");
    const lines = doc.getText().split("\n");
    check(lines[0].startsWith("-- This is what was sent to the warehouse for customer_orders"), `first line: ${lines[0]}`);
    check(lines.some((l) => l.startsWith("with `__s2__stg_customers` as (")), `no CTE for stg_customers: ${lines.slice(0, 4).join(" / ")}`);
    return { firstLine: lines[0], shot: shot("11 open sql") };
  });

  await step("12 Show Statement Log lists what was sent", async () => {
    await vscode.commands.executeCommand("dbtS2.showStatementLog");
    const doc = await waitFor(() => vscode.window.visibleTextEditors.map((e) => e.document).find((d) => d.uri.fsPath.endsWith("statements.sql")), 10000, "the statement log");
    const text = doc.getText();
    check(/information_schema/i.test(text), "the log has no column read from information_schema");
    check(/sleep\(30\)/.test(text), "the log has no preview of slow_orders");
    check(/`__s2__stg_customers`/.test(text), "the log has no preview of customer_orders computing stg_customers");
    check(/stg_payments/.test(text), "the log has no preview of order_payments (it reads stg_payments)");
    return { lines: text.split("\n").length, shot: shot("12 statement log") };
  });

  await step("13 check on save: an unknown column lands on its line of the template", async () => {
    const file = "models/marts/customer_orders.sql";
    const ed = await open(file);
    const uri = ed.document.uri;
    const original = ed.document.getText();
    const line = original.split("\n").findIndex((l) => l.trim() === "c.region,");
    check(line >= 0, "no line c.region, in customer_orders");
    const whole = ed.document.lineAt(line).range;
    const fromWarehouse = () => vscode.languages.getDiagnostics(uri).filter((d) => d.source === "dbt S2 (warehouse)");
    const written = "    c.regionn,";
    try {
      await ed.edit((edit) => edit.replace(whole, written));
      await ed.document.save();
      const [found] = await waitFor(() => (fromWarehouse().length > 0 ? fromWarehouse() : undefined), 30000, "the warehouse's problem on customer_orders");
      const expected = golden("diagnostic-unknown-column").replace("o.statuss", "c.regionn");
      check(found.message === expected, `message: ${found.message}, expected: ${expected}`);
      check(found.severity === vscode.DiagnosticSeverity.Error, `severity ${SEVERITY[found.severity]}`);
      // "On the column reference": it starts at the qualifier, not at the column's name.
      const start = written.indexOf("c.regionn");
      check(found.range.start.line === line && found.range.start.character === start, `placed at ${found.range.start.line + 1}:${found.range.start.character + 1}, expected ${line + 1}:${start + 1}`);
      await vscode.commands.executeCommand("workbench.actions.view.problems");
      await sleep(1200);
      const problemShot = shot("13 check on save");
      await restoreFile(file, original);
      await waitFor(() => fromWarehouse().length === 0 || undefined, 30000, "the problem to go once fixed");
      return { message: found.message, line: line + 1, shot: problemShot };
    } finally {
      // A failure must not leave the wrong column in the file for the steps after this one.
      await restoreFile(file, original);
      await waitFor(() => fromWarehouse().length === 0 || undefined, 15000, "the problem to go").catch(() => undefined);
      await vscode.commands.executeCommand("workbench.action.closePanel");
    }
  });

  await step("14 scratch SQL: Ctrl+Enter runs the SELECT under the cursor", async () => {
    const content = "select 1 as one;\n\nselect order_id, amount\nfrom {{ ref('stg_orders') }}\nwhere amount > 100\n";
    const doc = await vscode.workspace.openTextDocument({ language: "sql", content });
    const ed = await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    ed.selection = new vscode.Selection(3, 4, 3, 4);
    const lenses = await waitFor(async () => {
      const found = await vscode.commands.executeCommand("vscode.executeCodeLensProvider", doc.uri);
      const titles = (found ?? []).map((l) => l.command?.title).filter(Boolean);
      return titles.length >= 4 ? titles : undefined;
    }, 20000, "the Run and Explain lenses of the scratch file");
    check(JSON.stringify(lenses) === JSON.stringify(["Run", "Explain", "Run", "Explain"]), `lenses: ${lenses.join(", ")}`);
    await pressKeys("Enter", "Enter", 13, CTRL);
    const name = path.basename(doc.uri.path);
    const header = await waitForHeader((h) => h.startsWith(`${name} · line 3 · default · `), 30000, "the scratch header");
    // The golden's `<rows> · <time>`: the same words for a scratch statement as for a CTE.
    const [capped] = golden("result-header-cte-capped").match(/\d+ rows, more exist/);
    check(new RegExp(` · ${capped} · [\\d.]+ s$`).test(header), `header: ${header}`);
    await headerWhole(header);
    await settled();
    const heads = await inResults("(d) => [...d.querySelectorAll('.head-cell .head-name')].map(h => h.innerText)");
    check(["order_id", "amount"].every((column) => heads.includes(column)), `the grid's columns: ${JSON.stringify(heads)}`);
    return { header, lenses, heads, shot: shot("14 scratch run") };
  });

  await step("15 Explain: the plan of customer_orders under Explain Model, flagged steps first, and as a diagram of cards", async () => {
    await open("models/marts/customer_orders.sql");
    await vscode.commands.executeCommand("dbtS2.explain");
    // The plan is below some twenty other rows of a virtual list: the rows are read by scrolling through it.
    const shown = await waitFor(async () => {
      const at = rowsBelow(await actionRows(), "Explain Model");
      return at && at.below.some((r) => r.text.startsWith("Repartition")) ? at : undefined;
    }, 30000, "the plan under Explain Model");
    const rows = shown.below.map((r) => r.text);
    check(shown.row.expanded === "true", `the Explain Model row is not open: aria-expanded ${shown.row.expanded}`);
    check(shown.row.text.includes("customer_orders"), `the Explain Model row does not say what was explained: ${shown.row.text}`);
    check(shown.below.every((r) => r.level >= shown.row.level + 1), `rows below Explain Model: ${JSON.stringify(shown.below.map((r) => [r.level, r.text]))}`);
    // The header of what ran is the first row, then the three commands, then the outline, which starts with the steps that move rows.
    check(/^customer_orders · default · plan · [\d.]+ s · 1 computed on the fly$/.test(rows[0]), `the plan's header: ${rows[0]}`);
    check(JSON.stringify(rows.slice(1, 4)) === JSON.stringify(["Show Query Plan Diagram", "Profile", "Open Raw Plan"]), `the plan's commands: ${rows.slice(1, 4).join(" | ")}`);
    check(shown.below.slice(0, 4).every((r) => r.level === shown.row.level + 1), "the header and the commands are right below the row");
    check(rows[4] === "2 steps move rows between leaves", `first row of the outline: ${rows[4]}`);
    check(rows.some((r) => r.startsWith("Broadcast")), `rows: ${rows.join(" | ")}`);
    check(rows.some((r) => r.startsWith(`ColumnStoreScan ${LIVE_DB}.raw_orders`)), `rows: ${rows.join(" | ")}`);
    const message = rows[0];
    await sleep(800);
    const treeShot = shot("15 query plan");
    // The diagram: a tab beside the code, one card for each step, flagged ones marked.
    const cards = await waitFor(
      () => inPlan("(d) => { const c = [...d.querySelectorAll('button.pc-button')].map((b) => b.innerText.replace(/\\s+/g, ' ').trim()); return c.length > 0 ? c : undefined; }"),
      30000,
      "the cards of the diagram",
    );
    const labels = vscode.window.tabGroups.all.flatMap((group) => group.tabs.map((tab) => tab.label));
    check(labels.includes("Query Plan · customer_orders"), `tabs: ${labels.join(" | ")}`);
    check(cards.length >= 8, `${cards.length} cards for the plan: ${cards.join(" | ")}`);
    for (const words of ["Read a columnstore table", "Copy rows to every leaf", "Regroup rows across leaves", "Gather rows from the leaves"])
      check(cards.some((card) => card.includes(words)), `no card says "${words}"; cards: ${cards.join(" | ")}`);
    check(cards.some((card) => card.includes(`${LIVE_DB}.raw_orders`) && /[\d,]+ rows \(estimated\)/.test(card)), `no scan card names raw_orders with its estimate: ${cards.join(" | ")}`);
    check(cards.filter((card) => card.includes("Moves rows between leaves")).length === 2, "the two flagged steps carry their banner");
    // The Results panel from the steps before takes the diagram's height.
    await vscode.commands.executeCommand("workbench.action.closePanel");
    await sleep(1200);
    const diagramShot = shot("15 query plan diagram");
    // A click on a flagged card opens its details: the sentence and every value the engine gave.
    await waitFor(
      () => inPlan("(d) => { const b = [...d.querySelectorAll('button.pc-button')].find((x) => x.innerText.includes('Regroup rows across leaves')); if (!b) return undefined; b.click(); return true; }"),
      15000,
      "the regrouping card to click",
    );
    const details = await waitFor(
      () => inPlan("(d) => { const f = d.querySelector('.details-finding'); return f ? { finding: f.innerText.trim(), fields: d.querySelectorAll('.fields .field').length, facts: [...d.querySelectorAll('.facts .fact')].map((x) => x.innerText.replace(/\\s+/g, ' ').trim()) } : undefined; }"),
      15000,
      "the details of the regrouping step",
    );
    check(details.finding.startsWith("Rows are sent between leaves to be regrouped"), `the finding: ${details.finding}`);
    check(details.fields > 8, `${details.fields} values of the engine`);
    await sleep(500);
    const detailsShot = shot("15 query plan details");
    return { rows: rows.slice(0, 8), message, row: shown.row.text, cards: cards.length, details, shot: treeShot, diagramShot, detailsShot };
  });

  await step("15b Explain with unsaved changes: the header says the plan is of the saved version", async () => {
    const file = "models/marts/order_payments.sql";
    const ed = await open(file);
    const original = ed.document.getText();
    try {
      await ed.edit((edit) => edit.insert(new vscode.Position(ed.document.lineCount - 1, 0), "-- not saved\n"));
      check(ed.document.isDirty, "the edit left the file clean");
      await vscode.commands.executeCommand("dbtS2.explain");
      // The header of what ran is the first row under Explain Model.
      const header = await waitFor(async () => {
        const first = rowsBelow(await actionRows(), "Explain Model")?.below[0]?.text ?? "";
        return first.startsWith("order_payments") ? first : undefined;
      }, 30000, "the plan of order_payments");
      // The golden's header, whose time is whatever the plan took.
      const [head, tail] = golden("plan-header-unsaved").split("0.1 s");
      check(header.startsWith(head) && header.endsWith(tail) && /^[\d.]+ s$/.test(header.slice(head.length, header.length - tail.length)), `the plan's header: ${header}`);
      await sleep(800);
      const shotName = shot("15b plan of the saved version");
      await restoreFile(file, original);
      check(!ed.document.isDirty && ed.document.getText() === original, "the unsaved change was not reverted");
      return { header, shot: shotName };
    } finally {
      await restoreFile(file, original);
    }
  });

  await step("16 Go Offline: 100.0% certain · offline, and the age in the tooltip", async () => {
    await vscode.commands.executeCommand("dbtS2.goOffline");
    const text = await waitFor(async () => {
      const t = await statusBarText();
      return /100\.0% certain · offline/.test(t) ? t : undefined;
    }, 20000, "the status bar to read 100.0% certain · offline");
    const box = await cdp.workbench("(() => { const e = [...document.querySelectorAll('.statusbar-item')].find(e => (e.getAttribute('aria-label') || e.innerText || '').includes('dbt S2')); if (!e) return undefined; const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()");
    check(box, "no status bar item");
    const tooltip = await cdp.hoverText(box.x, box.y, "Source columns as of", 6000);
    const shotName0 = shot("16 offline with kept columns");
    check(tooltip, "the tooltip has no line about the columns' age");
    await cdp.hover(5, 5);
    return { status: text, tooltip, shot: shotName0 };
  });

  // Scratch SQL on a target of its own (steps 18 to 31): the steps after 16, so Go live comes first.
  const [capped] = golden("result-header-cte-capped").match(/\d+ rows, more exist/);
  const someRows = String.raw`\d[\d,]* rows?(?:, more exist)?`;

  await step("18 Go live again: no question, the yes for going live was kept", async () => {
    void vscode.commands.executeCommand("dbtS2.goLive");
    const text = await waitFor(async () => {
      const dialog = await dialogShown();
      if (dialog) throw new Error(`asked again: ${dialog.title}`);
      const t = await statusBarText();
      return /100\.0% certain · live \(default\)/.test(t) ? t : undefined;
    }, 90000, "the status bar to read 100.0% certain · live (default)");
    await sleep(1000);
    await clearNotifications();
    return { status: text, shot: shot("18 live again") };
  });

  await step("19 a scratch SQL file shows the editor's target in the status bar, and the picker lists the targets of the profile", async () => {
    await open("models/marts/order_payments.sql");
    await waitFor(async () => ((await targetLabel()) === undefined ? true : undefined), 5000, "the SQL target to stay out of the status bar for a model");
    await open(SCRATCH_ORDERS);
    const label = await waitFor(targetLabel, 10000, "the SQL target in the status bar");
    check(label === "dbt S2 SQL target: default", `the status bar item: ${label}`);
    check(await clickTargetLabel(), "could not click the SQL target");
    const pick = await waitFor(async () => {
      const p = await quickPickShown();
      return p?.rows.length ? p : undefined;
    }, 10000, "the target picker");
    await sleep(500);
    const shotName = shot("19 target picker");
    check(pick.title === "dbt S2: run orders.sql on target", `the picker's title: ${pick.title}`);
    const labels = pick.rows.map((r) => r.label);
    check(JSON.stringify(labels) === JSON.stringify(["Editor's target", "run", "elsewhere", "loopback", "locked", "Other target…"]), `the picker lists ${JSON.stringify(labels)}`);
    check(pick.rows[0].description === "default · this file", `the editor's target reads: ${pick.rows[0].description}`);
    await escape();
    check((await targetLabel()) === label, `Escape changed the target: ${await targetLabel()}`);
    return { label, title: pick.title, rows: pick.rows, shot: shotName };
  });

  await step("19b a run waits for the question without saying that it runs; a newer run replaces it, and the answer changes nothing", async () => {
    await open(SCRATCH_ORDERS);
    await chooseFromStatusBar("loopback");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    await waitFor(dialogShown, 30000, "the question");
    const waiting = await panelWhileAsked();
    void vscode.commands.executeCommand("dbtS2.previewModel", vscode.Uri.file(path.join(root(), "models/marts/order_payments.sql")));
    const header = await waitForHeader((h) => h.startsWith("order_payments · default · ") && !/Previewing/.test(h), 30000, "the header of the newer preview");
    const question = await dialogShown();
    check(question, "the question closed by itself");
    await sleep(700);
    const shotName = shot("19b newer preview under the open question");
    check(await clickDialogButton("Cancel"), "could not click Cancel");
    await sleep(2000);
    const after = await panelState();
    check(after.header === header && !claimsRunning(after), `the Results panel after the answer: ${JSON.stringify(after)}`);
    check(!(await inResults("(d) => !!d.querySelector('.tone-error')")), "the answer to the replaced run shows a problem");
    const sent = (await statementLog()).slice(before).filter(fromTheUser);
    // The newer preview may open the session of its own lane; the replaced run opened none that ran nothing, and sent no statement.
    check(idleOpenings(sent).length === 0 && !sent.some((e) => e.sql.startsWith("select order_id, amount")), `the replaced run sent: ${JSON.stringify(sent.map((e) => e.head))}`);
    return { waiting, header, shot: shotName };
  });

  await step("20 a target not said yes to asks Run on <host>:<port> as <user>?; No, or closing the question, sends nothing and says so", async () => {
    await open(SCRATCH_ORDERS);
    await chooseFromStatusBar("loopback");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const dialog = await waitFor(dialogShown, 30000, "the question");
    const waiting = await panelWhileAsked();
    const questionShot = shot("20 question, nothing runs");
    const expected = asRun(golden("run-consent-prompt")).replace(`${LIVE_HOST}:${LIVE_PORT}`, `${ALIAS_HOST}:${LIVE_PORT}`).replaceAll("{target}", "loopback");
    const shown = `${dialog.title}\n\n${dialog.detail}`;
    check(dialog.title === `Run on ${ALIAS_HOST}:${LIVE_PORT} as ${LIVE_USER}?`, `the question reads: ${dialog.title}`);
    check(oneSpace(shown) === oneSpace(expected), `the question reads:\n${shown}\n--- expected:\n${expected}`);
    check(dialog.buttons.includes("Run on loopback") && dialog.buttons.includes("Cancel"), `buttons: ${dialog.buttons.join(", ")}`);
    check(await clickDialogButton("Cancel"), "could not click Cancel");
    const said = await waitFor(() => inResults("(d) => d.querySelector('.state.tone-error')?.innerText"), 15000, "the Results panel to say that nothing ran");
    await sleep(700);
    const answeredShot = shot("20 answered no");
    const notRun = `dbt S2: ${golden("run-not-said-yes").replaceAll("{target}", "loopback")}`;
    check(oneSpace(said) === oneSpace(notRun), `the Results panel reads: ${said}\n--- expected:\n${notRun}`);
    check(!claimsRunning(await panelState()), "the Results panel still says that a statement runs");
    // Closing the question is the same answer.
    await runScratchFile(SCRATCH_ORDERS);
    await waitFor(dialogShown, 30000, "the question asked again");
    await panelWhileAsked();
    await escape();
    await waitFor(async () => ((await dialogShown()) ? undefined : true), 5000, "the question to close");
    await sleep(1500);
    const closed = await panelState();
    check(!claimsRunning(closed), `the Results panel after closing the question: ${JSON.stringify(closed)}`);
    check(oneSpace(await inResults("(d) => d.querySelector('.state.tone-error')?.innerText")) === oneSpace(notRun), "closing the question did not end in the same message");
    const sent = (await statementLog()).slice(before).filter(fromTheUser);
    check(sent.length === 0, `the statement log gained: ${JSON.stringify(sent)}`);
    return { question: dialog.title, waiting, said: oneSpace(said), shots: [questionShot, answeredShot] };
  });

  await step("21 running again asks again; Run on loopback runs it, and the header names the target", async () => {
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const dialog = await waitFor(dialogShown, 30000, "the question asked again");
    check(dialog.title === `Run on ${ALIAS_HOST}:${LIVE_PORT} as ${LIVE_USER}?`, `the question reads: ${dialog.title}`);
    check(await clickDialogButton("Run on loopback"), "could not click Run on loopback");
    const header = await waitForHeader((h) => h.startsWith("orders.sql · line 1 · loopback · "), 30000, "the header of the run on loopback");
    check(new RegExp(`^orders\\.sql · line 1 · loopback · ${capped} · [\\d.]+ s$`).test(header), `header: ${header}`);
    await headerWhole(header);
    await settled();
    const heads = await inResults("(d) => [...d.querySelectorAll('.head-cell .head-name')].map(h => h.innerText)");
    check(["order_id", "amount"].every((column) => heads.includes(column)), `the grid's columns: ${JSON.stringify(heads)}`);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_orders\``);
    return { header, heads, sent: sent.length, shot: shot("21 run on loopback") };
  });

  await step("22 a second run on that target is not asked about again", async () => {
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_orders\``, true);
    const header = await headerUnasked((h) => new RegExp(`^orders\\.sql · line 1 · loopback · ${capped} · [\\d.]+ s$`).test(h), "the header of the second run");
    await settled();
    return { header, sent: sent.length, shot: shot("22 second run, not asked") };
  });

  await step("23 a target of the host, port and user of going live runs without a question", async () => {
    await open(SCRATCH_ORDERS);
    await chooseFromStatusBar("run");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_orders\``, true);
    const header = await headerUnasked((h) => h.startsWith("orders.sql · line 1 · run · "), "the header of the run on run");
    check(new RegExp(`^orders\\.sql · line 1 · run · ${capped} · [\\d.]+ s$`).test(header), `header: ${header}`);
    await settled();
    return { header, sent: sent.length, shot: shot("23 run target, same host") };
  });

  await step("24 ref follows the chosen target: the table of the model under another database, and the model is not built there", async () => {
    await open(SCRATCH_ORDERS);
    await chooseFromStatusBar("elsewhere");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const sent = await sentSince(before, `\`${SCALE_DB}\`.\`stg_orders\``, true);
    const header = await headerUnasked((h) => h.startsWith("orders.sql · line 1 · elsewhere · "), "the header of the run on elsewhere");
    check(/^orders\.sql · line 1 · elsewhere · failed after [\d.]+ s$/.test(header), `header: ${header}`);
    const problem = await waitFor(() => inResults("(d) => d.querySelector('.problem')?.innerText"), 10000, "the problem in the Results panel");
    await sleep(700);
    const shotName = shot("24 model not built on elsewhere");
    const expected = golden("scratch-model-not-built")
      .replace("dbt_s2_fixture.stg_customers", `${SCALE_DB}.stg_orders`)
      .replace("model stg_customers", "model stg_orders")
      .replace("target default", "target elsewhere");
    check(oneSpace(problem) === oneSpace(expected), `the problem reads:\n${problem}\n--- expected:\n${expected}`);
    check(!sent.some((e) => e.sql.includes(`\`${LIVE_DB}\``)), `a statement named the editor's database: ${JSON.stringify(sent)}`);
    check(/live \(default\)/.test(await statusBarText()), `the editor's target changed: ${await statusBarText()}`);
    return { header, problem: oneSpace(problem), sent: sent.map((e) => e.sql), shot: shotName };
  });

  await step("25 the choice is per file: a second scratch file runs on the editor's target", async () => {
    await open(SCRATCH_PAYMENTS);
    const label = await waitFor(targetLabel, 10000, "the SQL target in the status bar");
    check(label === "dbt S2 SQL target: default", `the status bar item of payments.sql: ${label}`);
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_PAYMENTS);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_payments\``, true);
    const header = await headerUnasked((h) => h.startsWith("payments.sql · line 1 · default · "), "the header of payments.sql");
    check(new RegExp(`^payments\\.sql · line 1 · default · ${someRows} · [\\d.]+ s$`).test(header), `header: ${header}`);
    await settled();
    const shotName = shot("25 second file on the editor's target");
    await open(SCRATCH_ORDERS);
    const first = await waitFor(async () => ((await targetLabel()) === "dbt S2 SQL target: elsewhere" ? true : undefined), 5000, "orders.sql to keep its target");
    return { header, sent: sent.length, firstFileKeeps: first, shot: shotName };
  });

  await step("26 Editor's target goes back: the next run names the editor's target, and asks nothing", async () => {
    await open(SCRATCH_ORDERS);
    await vscode.commands.executeCommand("workbench.action.showCommands");
    await waitFor(async () => ((await quickPickShown())?.rows.length ? true : undefined), 10000, "the command palette");
    await pickQuick("dbt S2: Choose Target for This SQL File");
    const pick = await waitFor(async () => {
      const p = await quickPickShown();
      return p?.title === "dbt S2: run orders.sql on target" && p.rows.length ? p : undefined;
    }, 10000, "the target picker");
    await sleep(500);
    const pickShot = shot("26 picker, elsewhere chosen");
    check(pick.rows.find((r) => r.label === "elsewhere")?.description === "this file", `the picker marks: ${JSON.stringify(pick.rows)}`);
    check(pick.rows[0].description === "default", `the editor's target reads: ${pick.rows[0].description}`);
    await pickQuick("Editor's target");
    await waitFor(async () => ((await targetLabel()) === "dbt S2 SQL target: default" ? true : undefined), 10000, "the status bar to name default");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_orders\``, true);
    const header = await headerUnasked((h) => h.startsWith("orders.sql · line 1 · default · "), "the header of the run on the editor's target");
    check(new RegExp(`^orders\\.sql · line 1 · default · ${capped} · [\\d.]+ s$`).test(header), `header: ${header}`);
    await settled();
    return { header, sent: sent.length, shots: [pickShot, shot("26 back on the editor's target")] };
  });

  await step("27 Run Statement on Target… in the run button's menu asks for the target, then runs", async () => {
    const ed = await open(SCRATCH_PAYMENTS);
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    await focusEditor();
    const items = await clickRunMenu("Run Statement on Target…");
    const pick = await waitFor(async () => {
      const p = await quickPickShown();
      return p?.title === "dbt S2: run payments.sql on target" && p.rows.length ? p : undefined;
    }, 10000, "the target picker");
    await sleep(500);
    const pickShot = shot("27 picker from the run menu");
    const before = (await statementLog()).length;
    await pickQuick("run");
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_payments\``, true);
    const header = await headerUnasked((h) => h.startsWith("payments.sql · line 1 · run · "), "the header of the run on run");
    check(new RegExp(`^payments\\.sql · line 1 · run · ${someRows} · [\\d.]+ s$`).test(header), `header: ${header}`);
    check((await targetLabel()) === "dbt S2 SQL target: run", `the status bar item: ${await targetLabel()}`);
    await settled();
    return { menu: items, picker: pick.rows.map((r) => r.label), header, shots: [pickShot, shot("27 run from the menu")] };
  });

  await step("28 offline, a run on a chosen target is refused with the way to go live, and nothing is sent", async () => {
    await vscode.commands.executeCommand("dbtS2.goOffline");
    await waitFor(async () => (/100\.0% certain · offline/.test(await statusBarText()) ? true : undefined), 20000, "the status bar to read offline");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_PAYMENTS);
    check((await targetLabel()) === "dbt S2 SQL target: run", `payments.sql is not on a chosen target: ${await targetLabel()}`);
    const state = await waitFor(
      () => inResults("(d) => { const b = [...d.querySelectorAll('button')].find(b => b.innerText.trim() === 'Go Live'); return b ? d.querySelector('.state')?.innerText : undefined; }"),
      15000,
      "the Go Live button in the Results panel",
    );
    await sleep(700);
    const shotName = shot("28 offline run refused");
    check(oneSpace(state).includes(golden("preview-offline")), `the Results panel reads: ${state}`);
    const dialog = await dialogShown();
    check(!dialog, `a question was asked: ${dialog?.title}`);
    await sleep(1500);
    const sent = (await statementLog()).slice(before).filter(fromTheUser);
    check(sent.length === 0, `the statement log gained: ${JSON.stringify(sent)}`);
    return { shown: oneSpace(state), shot: shotName };
  });

  await step("29 Go Live in the Results panel runs the waiting statement on its target", async () => {
    const before = (await statementLog()).length;
    check(await clickInResults("Go Live"), "no Go Live button in the Results panel");
    const header = await waitFor(async () => {
      const dialog = await dialogShown();
      if (dialog) throw new Error(`asked: ${dialog.title}`);
      const h = await resultsHeader();
      return h && /^payments\.sql · line 1 · run · /.test(h) ? h : undefined;
    }, 90000, "the header of the run on run after going live");
    check(new RegExp(`^payments\\.sql · line 1 · run · ${someRows} · [\\d.]+ s$`).test(header), `header: ${header}`);
    const sent = await sentSince(before, `\`${LIVE_DB}\`.\`stg_payments\``, true);
    await settled();
    return { header, sent: sent.length, shot: shot("29 live again, statement run") };
  });

  await step("30 Other target… takes a name by hand; a target the profile cannot connect to says why, and nothing is sent", async () => {
    await open(SCRATCH_ORDERS);
    const inputShot = await chooseTypedTarget("locked");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const said = await waitFor(() => inResults("(d) => d.querySelector('.state.tone-error')?.innerText"), 30000, "the Results panel to say why nothing ran");
    await sleep(700);
    const shotName = shot("30 locked target");
    const expected = golden("missing-variable").replace("Cannot go live:", "Cannot run on target locked:").replace("SINGLESTORE_PASS", "E2E_LOCKED_PASS");
    check(oneSpace(said).includes(oneSpace(expected)), `the Results panel reads:\n${said}\n--- expected:\n${expected}`);
    check(!(await dialogShown()), "a question was asked");
    await sleep(1000);
    const sent = (await statementLog()).slice(before).filter(fromTheUser);
    check(sent.length === 0, `the statement log gained: ${JSON.stringify(sent)}`);
    return { said: oneSpace(said), shots: [inputShot, shotName] };
  });

  await step("31 a name the profile does not have is refused by name, and nothing is sent", async () => {
    await open(SCRATCH_ORDERS);
    const inputShot = await chooseTypedTarget("nightly");
    const before = (await statementLog()).length;
    await runScratchFile(SCRATCH_ORDERS);
    const said = await waitFor(
      () => inResults("(d) => { const t = d.querySelector('.state.tone-error')?.innerText ?? ''; return t.includes('nightly') ? t : undefined; }"),
      30000,
      "the Results panel to name nightly",
    );
    await sleep(700);
    const shotName = shot("31 unknown target");
    check(oneSpace(said) === "dbt S2: Not run: target nightly not found in profile live_shop", `the Results panel reads: ${said}`);
    check(!(await dialogShown()), "a question was asked");
    await sleep(1000);
    const sent = (await statementLog()).slice(before).filter(fromTheUser);
    check(sent.length === 0, `the statement log gained: ${JSON.stringify(sent)}`);
    return { said: oneSpace(said), shots: [inputShot, shotName] };
  });

  // ---- Run Selection or File (Shift+Enter): a repository of three projects joins the window; the extra folder holds one and the loose files ----
  const extra = process.env.E2E_LIVE_EXTRA;
  const repo = extra && path.join(extra, "repo");
  const projectDir = (relative) => path.join(repo, relative);
  const loose = { team: path.join(repo ?? "", "team"), outside: path.join(extra ?? "", "elsewhere") };
  const openLoose = async (file) => vscode.window.showTextDocument(await vscode.workspace.openTextDocument(file), { viewColumn: vscode.ViewColumn.One, preview: false });
  const runFileKey = () => pressKeys("Enter", "Enter", 13, SHIFT);
  const analysedBy = new Map();
  const tabsOfRun = () => inResults("(d) => [...d.querySelectorAll('.strip [role=tab]')].map(t => t.innerText.trim())");
  const openEntryHeader = () => inResults("(d) => d.querySelector('.entry-header')?.innerText ?? ''");

  /** The statement log is the server's own: its entries, oldest first, read from the file the server names. */
  const logOf = async (server) => {
    const { exists, path: logFile } = await server.request("dbtS2/statementLog");
    if (!exists) return [];
    return fs
      .readFileSync(logFile, "utf8")
      .split(/^-- \d{4}-\d\d-\d\d \d\d:\d\d:\d\d UTC · /m)
      .slice(1)
      .map((entry) => {
        const [head, ...sql] = entry.split("\n");
        return { channel: head.split(" · ")[0], head, sql: sql.join("\n").trim() };
      });
  };

  /** Goes live for the project of the file in front; the yes for going live was kept, so nothing is asked. */
  const goLiveHere = async (server) => {
    if (server.status?.connection.phase === "live") return;
    void vscode.commands.executeCommand("dbtS2.goLive");
    await waitFor(async () => {
      const dialog = await dialogShown();
      if (dialog) await clickDialogButton("Go live");
      return server.status?.connection.phase === "live";
    }, 120000, `${server.name} to be live`);
    // Its report of the columns it read opens in front of the file, a little after it is live.
    await waitFor(
      () => vscode.window.tabGroups.all.flatMap((g) => g.tabs).map((t) => t.label).find((l) => l.includes("Warehouse columns") && l.includes(` ${server.name}.`)),
      60000,
      `the report of ${server.name}`,
    );
    await sleep(1000);
    // The notice of the columns it read would cover the Results panel in the screenshots.
    await clearNotifications();
  };

  await step("32 a repository of three projects joins the window: a loose file goes to the nearest one, and one server answers it", async () => {
    check(extra, "E2E_LIVE_EXTRA is not set: scripts/e2e.sh live makes the repository");
    check(vscode.workspace.updateWorkspaceFolders(1, 0, { uri: vscode.Uri.file(repo) }), "the window did not take the repository as a folder");
    await waitFor(() => api.projects.all().length === 4, 60000, "the three projects of the repository");
    for (const s of api.projects.all()) {
      s.onDidAnalyse((p) => {
        if (!analysedBy.has(p.uri)) analysedBy.set(p.uri, new Set());
        analysedBy.get(p.uri).add(s.projectDir);
      });
    }
    // team/b and team/c are equally near: the first in the window's order.
    const restartsBefore = api.projects.restarts.length;
    const file = path.join(loose.team, "problems.sql");
    const text = "select * from {{ ref('no_such_model') }};\nselect upper(order_id), count(*) from {{ ref('stg_orders') }};\n";
    fs.writeFileSync(file, text);
    const ed = await openLoose(file);
    await waitFor(() => analysedBy.get(ed.document.uri.toString())?.size >= 1, 180000, "a server to analyse the loose file");
    await sleep(2500);
    const route = api.projects.routeFor(ed.document);
    check(route?.scratch === true && route.server.projectDir === projectDir("team/b"), `the loose file goes to ${route?.server.projectDir}, scratch ${route?.scratch}`);
    const servers = [...analysedBy.get(ed.document.uri.toString())];
    check(servers.length === 1 && servers[0] === projectDir("team/b"), `analysed by ${JSON.stringify(servers)}`);
    const position = new vscode.Position(1, text.split("\n")[1].indexOf("upper") + 2);
    const hovers = await waitFor(async () => {
      const found = await vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, position);
      return found?.length ? found : undefined;
    }, 60000, "a hover on the function upper");
    await sleep(1500);
    const again = await vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, position);
    check(hovers.length === 1 && again.length === 1, `${hovers.length} then ${again.length} hover cards`);
    const problems = vscode.languages.getDiagnostics(ed.document.uri).map((d) => `${d.source}: ${d.message}`);
    check(problems.length >= 1 && new Set(problems).size === problems.length, `problems: ${JSON.stringify(problems)}`);
    const tooltip = await statusTooltipLine("Scratch SQL: names come from the project b.");
    check(tooltip, "the status bar's tooltip does not name the project");
    // A model of a project is no scratch SQL, and not the loose file's.
    const model = await openLoose(path.join(projectDir("a"), "models/marts/order_payments.sql"));
    const modelRoute = api.projects.routeFor(model.document);
    check(modelRoute?.scratch === false && modelRoute.server.projectDir === projectDir("a"), `a model goes to ${modelRoute?.server.projectDir}, scratch ${modelRoute?.scratch}`);
    await openLoose(file);
    const restarts = api.projects.restarts.slice(restartsBefore);
    check(restarts.length === 0, `a loose file inside the window restarted ${JSON.stringify(restarts.map((r) => `${path.basename(r.project)}: ${r.why}${r.detail ? ` (${r.detail})` : ""}`))}`);
    await sleep(800);
    const shotName = shot("32 loose file among three projects");
    // Away from the status bar, so that its tooltip does not cover the panel in the screenshots after this one.
    await cdp.hover(700, 300);
    await sleep(500);
    return { servers, hover: hoverText(hovers).split("\n")[0], problems, tooltip, shot: shotName };
  });

  await step("33 a file outside the window goes to the nearest project, and runs there with Shift+Enter", async () => {
    fs.mkdirSync(loose.outside, { recursive: true });
    const file = path.join(loose.outside, "checks.sql");
    fs.writeFileSync(file, "select order_id, amount\nfrom {{ ref('stg_orders') }}\norder by order_id;\nselect * from {{ ref('stg_payments') }} order by order_id;\n");
    check(!vscode.workspace.workspaceFolders.some((f) => file.startsWith(f.uri.fsPath + path.sep)), "the file is inside a workspace folder");
    const restartsBefore = api.projects.restarts.length;
    const ed = await openLoose(file);
    // Nearest: shares the extra folder with the projects of the repository, and only /work with live_shop; the first of the three is a.
    await waitFor(() => api.projects.routeFor(ed.document), 20000, "a route for the file");
    const route = api.projects.routeFor(ed.document);
    check(route.scratch === true && route.server.projectDir === projectDir("a"), `the file goes to ${route.server.projectDir}`);
    await waitFor(() => analysedBy.get(ed.document.uri.toString())?.size >= 1, 180000, "a server to analyse the file");
    await sleep(2500);
    const servers = [...analysedBy.get(ed.document.uri.toString())];
    check(servers.length === 1 && servers[0] === projectDir("a"), `analysed by ${JSON.stringify(servers)}`);
    await waitFor(() => route.server.status?.phase === "ready", 120000, "project a to be ready");
    await goLiveHere(route.server);
    // Going live opens its report in front of the file.
    await openLoose(file);
    const lenses = await waitFor(async () => {
      const found = await vscode.commands.executeCommand("vscode.executeCodeLensProvider", ed.document.uri, 10);
      const titles = (found ?? []).map((l) => l.command?.title).filter(Boolean);
      return titles.includes("Run") ? titles : undefined;
    }, 60000, "the Run lens of the file outside the window");
    const front = vscode.window.activeTextEditor;
    check(front?.document.uri.fsPath === file, `the file is not in front: ${front?.document.uri.fsPath}`);
    front.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    const header = await waitForHeader((h) => /^checks\.sql · 2 statements · default · 2 succeeded · [\d.]+ s$/.test(h), 90000, "the header of the run of the whole file");
    await settled();
    const tabs = await tabsOfRun();
    check(tabs.length === 2 && tabs.every((t, i) => new RegExp(`^${i + 1} · \\d[\\d,]* rows?$`).test(t)), `the strip reads ${JSON.stringify(tabs)}`);
    const restarts = api.projects.restarts.slice(restartsBefore);
    return { servers, restarts: restarts.map((r) => `${path.basename(r.project)}: ${r.why}${r.detail ? ` (${r.detail})` : ""}`), lenses, header, tabs, shot: shot("33 file outside the window, run") };
  });

  const pointsAtStatement = (ed, line) => ed.visibleRanges.some((r) => r.start.line <= line && line <= r.end.line);

  let restartsAtSelection = 0;
  await step("34 Shift+Enter on a selection of two statements runs exactly those two: the summary, then 1 and 2, the first open", async () => {
    restartsAtSelection = api.projects.restarts.length;
    const file = path.join(loose.team, "pick.sql");
    fs.writeFileSync(file, "select order_id, amount\nfrom {{ ref('stg_orders') }}\norder by order_id;\nselect * from {{ ref('stg_payments') }} order by order_id;\nselect 3 as three;\n");
    const ed = await openLoose(file);
    const server = api.projects.routeFor(ed.document).server;
    check(server.projectDir === projectDir("team/b"), `the file goes to ${server.projectDir}`);
    await waitFor(() => server.status?.phase === "ready", 180000, "project b to be ready");
    await goLiveHere(server);
    const front = await openLoose(file);
    const before = (await logOf(server)).length;
    // The first two statements, not the third.
    front.selection = new vscode.Selection(0, 0, 3, front.document.lineAt(3).text.length);
    await runFileKey();
    const header = await waitForHeader((h) => /^pick\.sql · 2 statements · default · 2 succeeded · [\d.]+ s$/.test(h), 90000, "the summary of the selection");
    await settled();
    const tabs = await tabsOfRun();
    check(tabs.length === 2 && /^1 · \d[\d,]* rows?$/.test(tabs[0]) && /^2 · \d[\d,]* rows?$/.test(tabs[1]), `the strip reads ${JSON.stringify(tabs)}`);
    const open = await openEntryHeader();
    check(new RegExp(`^pick\\.sql · line 1 · default · ${someRows} · [\\d.]+ s$`).test(open), `the open entry's header: ${open}`);
    const sent = statementsOf((await logOf(server)).slice(before));
    check(sent.length === 2 && sent[0].sql.includes("stg_orders") && sent[1].sql.includes("stg_payments"), `sent: ${JSON.stringify(sent.map((e) => e.sql))}`);
    check(!sent.some((e) => e.sql.includes("three")), "the statement outside the selection was sent");
    // A click on the second entry shows its rows and its statement in the editor.
    check(await inResults("(d) => { d.querySelectorAll('.strip [role=tab]')[1].click(); return true; }"), "no strip to click");
    await waitForHeader((h) => /^pick\.sql · 2 statements/.test(h), 10000, "the summary again");
    await waitFor(async () => /line 4 ·/.test(await openEntryHeader()), 10000, "the second entry's own header");
    check(vscode.window.activeTextEditor?.document.uri.fsPath === file && pointsAtStatement(vscode.window.activeTextEditor, 3), "the editor does not show the second statement");
    return { header, tabs, open, sent: sent.length, shot: shot("34 selection of two statements") };
  });

  await step("35 Shift+Enter on the file: a refused statement, a failing one and good ones; the summary equals the golden", async () => {
    const file = path.join(loose.team, "mix.sql");
    const lines = [
      "select order_id from {{ ref('stg_orders') }} order by order_id;",
      "select * from {{ ref('stg_payments') }} order by order_id;",
      "select 3 as three;",
      "create table audit_copy as select 1;",
      "select no_such_col from {{ ref('stg_orders') }};",
      "select 6 as six;",
    ];
    fs.writeFileSync(file, `${lines.join("\n")}\n`);
    const ed = await openLoose(file);
    const server = api.projects.routeFor(ed.document).server;
    const before = (await logOf(server)).length;
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    // The golden's line for mix.sql, with the time of this run.
    const golden6 = golden("run-summary").replace("checks.sql", "mix.sql").replace(/ · [\d.]+ s$/, "");
    const summary = new RegExp(`^${golden6.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} · [\\d.]+ s$`);
    const header = await waitForHeader((h) => summary.test(h), 90000, `the summary ${golden("run-summary")}, with this run's time`);
    await settled();
    const tabs = await tabsOfRun();
    const wanted = [/^1 · \d[\d,]* rows?$/, /^2 · \d[\d,]* rows?$/, /^3 · 1 row$/, /^4 · not sent$/, /^5 · failed$/, /^6 · 1 row$/];
    check(tabs.length === 6 && wanted.every((re, i) => re.test(tabs[i])), `the strip reads ${JSON.stringify(tabs)}`);
    const sent = statementsOf((await logOf(server)).slice(before));
    check(!sent.some((e) => e.sql.includes("audit_copy")), "the refused statement was sent");
    check(sent.filter((e) => /^select/.test(e.sql)).length === 5, `sent ${sent.length}: ${JSON.stringify(sent.map((e) => e.sql.slice(0, 40)))}`);
    const overview = shot("35 six statements, summary");
    // The refused entry says why; the failing one carries SingleStore's code; clicking shows the statement in the editor.
    const stateOfEntry = async (index) => {
      check(await inResults(`(d) => { d.querySelectorAll('.strip [role=tab]')[${index}].click(); return true; }`), "no strip to click");
      await waitFor(async () => (await inResults("(d) => d.querySelector('.strip [role=tab][aria-selected=true]')?.id")) === `entry-${index}`, 10000, `entry ${index + 1} to open`);
      await sleep(500);
      return { header: await openEntryHeader(), message: await inResults("(d) => d.querySelector('.problem')?.innerText ?? ''") };
    };
    const refused = await stateOfEntry(3);
    check(/^mix\.sql · line 4 · default · not sent$/.test(refused.header) && /^Not sent: .*CREATE/.test(refused.message), `the refused entry reads ${JSON.stringify(refused)}`);
    check(pointsAtStatement(vscode.window.activeTextEditor, 3), "the editor does not show the refused statement");
    const refusedShot = shot("35 refused entry");
    const failed = await stateOfEntry(4);
    check(/^mix\.sql · line 5 · default · failed after /.test(failed.header) && failed.message === "Unknown column 'no_such_col' in 'field list' (SingleStore 1054)", `the failed entry reads ${JSON.stringify(failed)}`);
    check(vscode.window.activeTextEditor?.document.uri.fsPath === file && pointsAtStatement(vscode.window.activeTextEditor, 4), "the editor does not show the failed statement");
    return { header, tabs, refused, failed, shots: [overview, refusedShot, shot("35 failed entry")], server: server.name };
  });

  await step("36 Cancel at a select sleep(30) in the middle: it stops within a second, the statements after it did not run, the first keeps its rows", async () => {
    const file = path.join(loose.team, "slow.sql");
    fs.writeFileSync(file, "select order_id from {{ ref('stg_orders') }} order by order_id;\nselect sleep(30) as waited;\nselect 3 as three;\nselect 4 as four;\n");
    const ed = await openLoose(file);
    const server = api.projects.routeFor(ed.document).server;
    const before = (await logOf(server)).length;
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    await waitFor(async () => /^2 · running$/.test((await tabsOfRun())?.[1] ?? ""), 60000, "the second statement to run");
    await sleep(800);
    const runningShot = shot("36 second statement running");
    const asked = Date.now();
    check(await clickInResults("Cancel"), "no Cancel in the Results panel");
    const tabs = await waitFor(async () => {
      const found = await tabsOfRun();
      return found?.length === 4 && found.every((t) => !/running|waiting/.test(t)) ? found : undefined;
    }, 10000, "the run to end");
    const took = Date.now() - asked;
    check(took < 2000, `the run took ${took} ms to stop`);
    check(/^1 · \d[\d,]* rows?$/.test(tabs[0]) && tabs[2] === "3 · not run" && tabs[3] === "4 · not run", `the strip reads ${JSON.stringify(tabs)}`);
    const summary = await resultsHeader();
    check(/^slow\.sql · 4 statements · default · 1 succeeded · 1 cancelled · 2 not run · /.test(summary) && /2 not run/.test(summary), `the summary reads ${summary}`);
    check(await inResults("(d) => { d.querySelectorAll('.strip [role=tab]')[2].click(); return true; }"), "no strip to click");
    await waitFor(async () => /line 3 ·/.test(await openEntryHeader()), 10000, "the third entry");
    const message = await inResults("(d) => d.querySelector('.problem')?.innerText ?? ''");
    check(message === golden("run-cancelled").replace("{n}", "2"), `the third entry reads: ${message}`);
    const sent = statementsOf((await logOf(server)).slice(before));
    check(sent.length === 2, `sent: ${JSON.stringify(sent.map((e) => e.sql.slice(0, 40)))}`);
    const restarts = api.projects.restarts.slice(restartsAtSelection);
    check(restarts.length === 0, `steps 34 to 36, loose files inside the window, restarted ${JSON.stringify(restarts.map((r) => `${path.basename(r.project)}: ${r.why}${r.detail ? ` (${r.detail})` : ""}`))}`);
    return { tabs, tookMs: took, summary, message, restarts: restarts.length, shots: [runningShot, shot("36 cancelled run")] };
  });

  await step("37 dbt S2 restarts the server of a live project for a file outside the window: it is live again on the same target, with no question, and Shift+Enter runs", async () => {
    const a = api.projects.all().find((s) => s.projectDir === projectDir("a"));
    const c = api.projects.all().find((s) => s.projectDir === projectDir("team/c"));
    check(a?.status?.connection.phase === "live", `a is ${a?.status?.connection.phase} before`);
    const folder = path.join(extra, "elsewhere2");
    fs.mkdirSync(folder, { recursive: true });
    const file = path.join(folder, "again.sql");
    fs.writeFileSync(file, "select order_id from {{ ref('stg_orders') }} order by order_id;\nselect * from {{ ref('stg_payments') }} order by order_id;\n");
    check(!vscode.workspace.workspaceFolders.some((f) => file.startsWith(f.uri.fsPath + path.sep)), "the file is inside a workspace folder");
    const restartsBefore = api.projects.restarts.length;
    const ed = await openLoose(file);
    check(api.projects.routeFor(ed.document).server === a, "the file does not go to a");
    const asked = Date.now();
    await waitFor(() => api.projects.restarts.length > restartsBefore, 20000, "the restart of a");
    const sawOffline = await waitFor(() => (a.status?.connection.phase !== "live" ? a.status?.connection.phase ?? "restarting" : undefined), 20000, "a to be offline while it restarts").catch(() => undefined);
    // Live again by itself: the same target, and nothing asked.
    await waitFor(async () => {
      const dialog = await dialogShown();
      if (dialog) throw new Error(`asked: ${dialog.title}`);
      return a.status?.connection.phase === "live" && a.status.connection.target === "default";
    }, 120000, "a to be live again on target default");
    const backAfterMs = Date.now() - asked;
    check(!(await dialogShown()), "a question was asked");
    check(vscode.window.activeTextEditor?.document.uri.fsPath === file, `a report took the place of the file: ${vscode.window.activeTextEditor?.document.uri.fsPath}`);
    check(c?.status?.connection.phase !== "live", `team/c came live by itself: ${c?.status?.connection.phase}`);
    const restarts = api.projects.restarts.slice(restartsBefore);
    check(restarts.length === 1 && restarts[0].project === a.projectDir, `restarts: ${JSON.stringify(restarts)}`);
    await sleep(1500);
    const status = await statusBarText();
    check(/live \(default\)/.test(status), `the status bar reads ${status}`);
    const before = (await logOf(a)).length;
    await waitFor(async () => (await vscode.commands.executeCommand("vscode.executeCodeLensProvider", ed.document.uri, 10))?.some((l) => l.command?.title === "Run"), 60000, "the Run lens after the restart");
    const front = await openLoose(file);
    front.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    const header = await waitForHeader((h) => /^again\.sql · 2 statements · default · 2 succeeded · [\d.]+ s$/.test(h), 90000, "the run after the restart");
    await settled();
    const sent = statementsOf((await logOf(a)).slice(before));
    check(sent.length === 2, `sent ${sent.length} after the restart`);
    return { sawOffline, backAfterMs, restart: restarts[0].why, status, header, shot: shot("37 live again after the restart") };
  });

  await step("38 Rerun of a run of a selection is disabled once the file changed; a run of the whole file runs the file as it is now", async () => {
    const file = path.join(loose.team, "pick.sql");
    const ed = await openLoose(file);
    const rerun = () => inResults("(d) => { const b = [...d.querySelectorAll('.toolbar button')].find(b => b.innerText.trim() === 'Rerun'); return b ? { disabled: b.disabled, title: b.title } : undefined; }");
    // The first statement only: a run of one statement of a selection, shown as a single result.
    ed.selection = new vscode.Selection(0, 0, 2, ed.document.lineAt(2).text.length);
    await runFileKey();
    await waitForHeader((h) => /^pick\.sql · line 1 · default · \d[\d,]* rows?(?:, more exist)? · [\d.]+ s$/.test(h), 90000, "the run of the selection");
    await settled();
    const fresh = await rerun();
    check(fresh && !fresh.disabled, `Rerun before the edit: ${JSON.stringify(fresh)}`);
    await ed.edit((edit) => edit.insert(new vscode.Position(0, 0), "-- edited\n"));
    const stale = await waitFor(async () => {
      const state = await rerun();
      return state?.disabled ? state : undefined;
    }, 10000, "Rerun to be disabled after the edit");
    check(stale.title === "The file changed since this run. Press Shift+Enter to run again.", `the title reads: ${stale.title}`);
    await sleep(700);
    const staleShot = shot("38 rerun disabled after an edit");
    // Nothing selected: the whole file, as it is now.
    const front = await openLoose(file);
    front.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    const header = await waitForHeader((h) => /^pick\.sql · 3 statements · default · 3 succeeded · [\d.]+ s$/.test(h), 90000, "the run of the whole file");
    await settled();
    const again = await rerun();
    check(again && !again.disabled, `Rerun after a run of the whole file: ${JSON.stringify(again)}`);
    return { before: fresh, after: stale, header, rerunAgain: again, shot: staleShot };
  });

  await step("39 Go Offline while dbt S2 restarts the server of a live project: it stays offline, and Go Live afterwards goes live", async () => {
    const a = api.projects.all().find((s) => s.projectDir === projectDir("a"));
    check(a?.status?.connection.phase === "live", `a is ${a?.status?.connection.phase} before`);
    const folder = path.join(extra, "elsewhere3");
    fs.mkdirSync(folder, { recursive: true });
    const file = path.join(folder, "offline.sql");
    fs.writeFileSync(file, "select order_id from {{ ref('stg_orders') }} order by order_id;\n");
    await clearNotifications();
    const restartsBefore = api.projects.restarts.length;
    const ed = await openLoose(file);
    check(api.projects.routeFor(ed.document).server === a, "the file does not go to a");
    await waitFor(() => api.projects.restarts.length > restartsBefore, 20000, "the restart of a");
    // Before the restarted server has read the project: the resume waits for that read.
    const whenOffline = { serverRunning: a.running, phase: a.status?.phase ?? "not started yet" };
    check(whenOffline.phase !== "ready", "a was read before Go Offline");
    await vscode.commands.executeCommand("dbtS2.goOffline");
    await waitFor(() => a.status?.phase === "ready", 120000, "a to be read again");
    // Step 37 is live again within a second of the read; five seconds without it.
    const phases = new Set();
    for (const until = Date.now() + 5000; Date.now() < until; ) {
      phases.add(a.status?.connection.phase);
      if (await dialogShown()) throw new Error("a question was asked");
      await sleep(100);
    }
    check(!phases.has("live") && !phases.has("connecting"), `a came live by itself: ${JSON.stringify([...phases])}`);
    const status = await statusBarText();
    check(/offline/.test(status), `the status bar reads ${status}`);
    const notices = await notifications();
    check(notices.length === 0, `notices: ${JSON.stringify(notices)}`);
    await sleep(500);
    const shotName = shot("39 offline after the restart");
    // The user's own Go Live works as before: the yes was kept, so nothing is asked. The columns were read in step 33,
    // so no report opens.
    await openLoose(file);
    void vscode.commands.executeCommand("dbtS2.goLive");
    await waitFor(async () => {
      if (await dialogShown()) throw new Error("Go Live asked again");
      return a.status?.connection.phase === "live";
    }, 120000, "a to be live after Go Live");
    check(a.status.connection.target === "default", `live on ${a.status.connection.target}`);
    return { whenOffline, phases: [...phases], status, restarts: api.projects.restarts.length - restartsBefore, shot: shotName };
  });

  await step("40 a file in a new folder outside the window while a run of the project goes on: the restart waits for the run, then comes", async () => {
    const a = api.projects.all().find((s) => s.projectDir === projectDir("a"));
    check(a?.status?.connection.phase === "live", `a is ${a?.status?.connection.phase} before`);
    // A folder a already serves (step 33): opening this file restarts nothing.
    const runFile = path.join(loose.outside, "slow1.sql");
    fs.writeFileSync(runFile, "select sleep(4) as waited;\nselect 2 as two;\n");
    const ed = await openLoose(runFile);
    check(api.projects.routeFor(ed.document).server === a, "the file does not go to a");
    const restartsBefore = api.projects.restarts.length;
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    await runFileKey();
    await waitFor(async () => /^1 · running$/.test((await tabsOfRun())?.[0] ?? ""), 60000, "the first statement to run");
    const folder = path.join(extra, "elsewhere4");
    fs.mkdirSync(folder, { recursive: true });
    const later = path.join(folder, "later.sql");
    fs.writeFileSync(later, "select 1 as one;\n");
    await openLoose(later);
    // The restart's own wait is half a second.
    await sleep(1500);
    const whileRunning = api.projects.restarts.length - restartsBefore;
    check(whileRunning === 0, `a restarted while its run went on: ${JSON.stringify(api.projects.restarts.slice(restartsBefore))}`);
    const header = await waitForHeader((h) => /^slow1\.sql · 2 statements · default · 2 succeeded · [\d.]+ s$/.test(h), 60000, "the run to end with its rows");
    await waitFor(() => api.projects.restarts.length > restartsBefore, 20000, "the restart of a after the run");
    const restarts = api.projects.restarts.slice(restartsBefore);
    check(restarts.length === 1 && restarts[0].project === a.projectDir, `restarts: ${JSON.stringify(restarts)}`);
    await waitFor(() => a.status?.connection.phase === "live", 120000, "a to be live again after the restart");
    await sleep(500);
    return { whileRunning, header, restart: restarts[0].why, shot: shot("40 the run ended before the restart") };
  });

  // ---- queries side by side (steps 41 to 43): the window's own project, and scratch files of its queries/ folder ----
  const mainServer = () => api.projects.all().find((s) => s.projectDir === vscode.workspace.workspaceFolders[0].uri.fsPath);
  const made = new Set();
  /** A scratch file of the window's project. */
  const scratchFile = (name, sql) => {
    const file = path.join(mainServer().projectDir, "queries", name);
    fs.writeFileSync(file, sql);
    made.add(file);
    return file;
  };
  /** `select sleep(120)` with a name beside it: the query stays on the warehouse until it is ended. */
  const sleeper = (name, label) => scratchFile(name, `select '${label}' as name, sleep(120) as waited;\n`);

  /** Run Statement at Cursor on the first line of a file, once the server has taken the file for scratch SQL. */
  const runStatement = async (file) => {
    const ed = await openLoose(file);
    await waitFor(async () => (api.projects.routeFor(ed.document)?.scratch === true ? true : undefined), 20000, `${path.basename(file)} to be scratch SQL`);
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    await pressKeys("Enter", "Enter", 13, CTRL);
  };

  /** Ends the query of a tab with the Cancel button of the panel, and waits for the tab to say so. */
  const cancelTab = async (name) => {
    check(await clickTab(name, "open"), `no tab ${name}`);
    await waitFor(async () => ((await runningLine()) ? true : undefined), 10000, `${name} to show that it runs`);
    check(await clickInResults("Cancel"), `no Cancel button for ${name}`);
    await waitFor(async () => (tabNamed(await queryTabs(), name)?.state === "cancelled" ? true : undefined), 15000, `${name} to be cancelled`);
  };

  const onALane = (entry) => /^query [1-4]$/.test(entry?.channel ?? "");

  async function sideBySide() {
    const server = mainServer();
    await goLiveHere(server);
    const before = (await logOf(server)).length;
    await runStatement(sleeper("sleep_a.sql", "sleeper"));
    await waitFor(async () => (/^Running line 1 of sleep_a\.sql/.test(await resultsHeader()) ? true : undefined), 20000, "the sleeping query to run");
    await openLoose(path.join(server.projectDir, "models/marts/order_payments.sql"));
    await previewModelKey();
    const rows = /^order_payments · default · 200 rows, more exist · [\d.]+ s$/;
    const header = await waitForHeader((h) => rows.test(h), 30000, "the rows of the model, while the sleep goes on");
    await settled();
    // Only these two: the queries of the steps before are closed.
    const tabs = await closeTabsExcept(["sleep_a.sql:1", "order_payments"]);
    check(tabs.length === 2 && tabNamed(tabs, "sleep_a.sql:1")?.state === "running" && tabNamed(tabs, "order_payments")?.state === "done", `the row of tabs: ${JSON.stringify(tabs.map((t) => t.label))}`);
    check(await clickTab("sleep_a.sql:1", "open"), "no tab for the sleeping query");
    const running = await waitFor(async () => {
      const panel = await panelState();
      return claimsRunning(panel) && /^Running line 1 of sleep_a\.sql/.test(panel.header) ? panel : undefined;
    }, 10000, "the sleeping query's tab to show it running");
    const sleepShot = await painted("41 the sleeping query's tab");
    check(await clickTab("order_payments", "open"), "no tab for the model");
    await waitForHeader((h) => rows.test(h), 10000, "the model's rows again");
    await settled();
    const rowsShot = await painted("41 the model's tab again");
    const sent = statementsOf((await logOf(server)).slice(before));
    const [asleep, model] = [sent.find((e) => e.sql.includes("sleep(120)")), sent.find((e) => e.sql.includes("paid_amount"))];
    check(onALane(asleep) && onALane(model) && asleep.channel !== model.channel, `channels: ${JSON.stringify([asleep?.channel, model?.channel])}`);
    await cancelTab("sleep_a.sql:1");
    return { tabs: tabs.map((t) => t.label), header, running: running.header, channels: [asleep.channel, model.channel], shots: [sleepShot, rowsShot] };
  }

  const LIMIT = 8;
  const WITHOUT_LIMIT = "Run again without the time limit";
  const keptAlive = (line) => / · kept alive$/.test(line);

  async function keepAliveRun() {
    const server = mainServer();
    const before = (await logOf(server)).length;
    await runStatement(sleeper("sleep_b.sql", "kept"));
    await waitFor(async () => (/ · stops at 8 s$/.test(await runningLine()) ? true : undefined), 20000, "the running line to say that it stops at 8 s");
    check(await flipKeepAlive(), "no Keep alive switch");
    await waitFor(async () => ((await keepAliveOn()) && keptAlive(await runningLine()) ? true : undefined), 10000, "Keep alive to be on, and the line to say so");
    const tip = tabNamed(await queryTabs(), "sleep_b.sql:1")?.tip;
    check(tip === "sleep_b.sql:1: running, kept alive", `the tab's tooltip: ${tip}`);
    // Well past the limit, and still running.
    const past = await waitFor(async () => {
      const seconds = secondsOf(await runningLine());
      return seconds >= LIMIT + 6 ? seconds : undefined;
    }, 40000, `the query to run ${LIMIT + 6} s`);
    check(keptAlive(await runningLine()) && (await keepAliveOn()), `after ${past} s the line reads ${await runningLine()}`);
    const keptShot = await painted("42 kept alive, past the limit");
    // Off: the limit counts from the switch.
    const offAt = Date.now();
    check(await flipKeepAlive(), "no Keep alive switch");
    const stops = await waitFor(async () => /stops at (\d+) s$/.exec(await runningLine())?.[1], 10000, "the line to say when it stops");
    check(Number(stops) >= past + LIMIT - 1, `it says it stops at ${stops} s, a limit of ${LIMIT} s after the switch at ${past} s`);
    const stopped = await waitFor(async () => {
      const panel = await problemShown();
      return / \(time limit\)$/.test(panel.header) ? panel : undefined;
    }, 40000, "the time limit to stop the query");
    const took = Date.now() - offAt;
    check(took >= (LIMIT - 1) * 1000 && took <= (LIMIT + 6) * 1000, `the limit stopped it ${took} ms after the switch, for a limit of ${LIMIT} s`);
    check(oneSpace(stopped.text).replace(/^Stopped after \d+ s/, "Stopped after 60 s") === oneSpace(golden("preview-time-limit")), `the sentence reads: ${stopped.text}`);
    check(stopped.buttons.includes(WITHOUT_LIMIT), `the buttons: ${JSON.stringify(stopped.buttons)}`);
    check(tabNamed(await queryTabs(), "sleep_b.sql:1")?.state === "timedOut", "the tab does not say timed out");
    const limitShot = await painted("42 stopped by the time limit");
    check(await clickInResults(WITHOUT_LIMIT), `no ${WITHOUT_LIMIT} button`);
    await waitFor(async () => ((await keepAliveOn()) && keptAlive(await runningLine()) ? true : undefined), 15000, "the query to run again, kept alive");
    await waitFor(async () => (secondsOf(await runningLine()) >= LIMIT + 3 ? true : undefined), 30000, "the second run past the limit");
    check(keptAlive(await runningLine()), `the second run reads ${await runningLine()}`);
    const againShot = await painted("42 run again without the limit");
    await vscode.commands.executeCommand("dbtS2.cancelQuery");
    const ended = await waitForHeader((h) => / · cancelled after [\d.]+ s$/.test(h), 15000, "Cancel Running Query to end it");
    const sleeps = statementsOf((await logOf(server)).slice(before)).filter((e) => e.sql.includes("'kept'"));
    check(sleeps.length === 2 && sleeps.every(onALane), `the statements of the query: ${JSON.stringify(sleeps.map((e) => [e.channel, e.sql.slice(0, 30)]))}`);
    return { limit: LIMIT, pastMs: past, stoppedAfterSwitchMs: took, sentence: stopped.text, ended, channels: sleeps.map((e) => e.channel), shots: [keptShot, limitShot, againShot] };
  }

  let probes = 0;
  const PROCESSES =
    "select count(case when info like '%sleep(%' and info not like '%processlist%' then 1 end) as sleeping, count(case when command = 'Sleep' then 1 end) as idle from information_schema.processlist where user = substring_index(current_user(), '@', 1);\n";

  /** Asks the warehouse through a scratch statement of its own: how many sleeping statements run, how many sessions of the user idle. */
  async function processes() {
    for (let attempt = 0; attempt < 6; attempt++) {
      const name = `ps${++probes}.sql`;
      await runStatement(scratchFile(name, PROCESSES));
      const answer = await waitFor(async () => {
        if (new RegExp(`^${name.replace(".", "\\.")} · line 1 · default · 1 row`).test(await resultsHeader())) return "rows";
        return (await inResults("(d) => d.querySelector('.state.tone-error')?.innerText")) ? "refused" : undefined;
      }, 30000, `the answer of ${name}`);
      if (answer === "rows") {
        const [sleeping, idle] = (await inResults("(d) => [...d.querySelectorAll('[role=gridcell]')].map((c) => Number(c.innerText.replace(/,/g, '')))")) ?? [];
        check(Number.isInteger(sleeping) && Number.isInteger(idle), `the processlist reads ${sleeping}, ${idle}`);
        await closeTab(`${name}:1`);
        return { sleeping, idle };
      }
      await sleep(1000);
    }
    throw new Error("the processlist was refused six times");
  }

  async function fourLanes() {
    const server = mainServer();
    const files = [1, 2, 3, 4, 5].map((n) => sleeper(`sleep_c${n}.sql`, `c${n}`));
    await closeTabsExcept([]);
    const idleBefore = (await processes()).idle;
    const before = (await logOf(server)).length;
    for (const [at, file] of files.slice(0, 4).entries()) {
      await runStatement(file);
      await waitFor(async () => ((await runningTabs()).length === at + 1 ? true : undefined), 20000, `${at + 1} queries to run`);
    }
    await runStatement(files[4]);
    const refusal = await waitFor(() => inResults("(d) => d.querySelector('.state.tone-error')?.innerText"), 15000, "the fifth query to be refused");
    check(oneSpace(refusal).includes(oneSpace(golden("queries-all-lanes-taken"))), `the fifth query reads: ${refusal}`);
    const crowded = (await queryTabs()).map((t) => t.label);
    check((await runningTabs()).length === 4 && tabNamed(await queryTabs(), "sleep_c5.sql:1")?.state === "failed", `the tabs: ${JSON.stringify(crowded)}`);
    const refusedShot = await painted("43 the fifth query is refused");
    check(tabNamed(await queryTabs(), "sleep_c2.sql:1")?.close === "Cancel and close sleep_c2.sql:1", "the ✕ of a running tab does not say that it cancels");
    check(await clickTab("sleep_c2.sql:1", "close"), "no ✕ on the tab of sleep_c2.sql");
    await waitFor(async () => (!tabNamed(await queryTabs(), "sleep_c2.sql:1") && (await runningTabs()).length === 3 ? true : undefined), 10000, "the closed tab to go, and three queries to run");
    await sleep(1500);
    const middle = await processes();
    check(middle.sleeping === 3, `the warehouse runs ${middle.sleeping} sleeping statements after the ✕, not 3`);
    for (const name of ["sleep_c1.sql:1", "sleep_c3.sql:1", "sleep_c4.sql:1"]) await cancelTab(name);
    await waitFor(async () => ((await runningTabs()).length === 0 ? true : undefined), 15000, "no query to run");
    check(!claimsRunning(await panelState()), "the panel still claims that a query runs");
    await sleep(2000);
    const end = await processes();
    check(end.sleeping === 0, `the warehouse still runs ${end.sleeping} sleeping statements`);
    check(end.idle <= idleBefore + 1, `${end.idle} idle sessions of the user, ${idleBefore} before: lanes 2 to 4 keep none`);
    const sent = statementsOf((await logOf(server)).slice(before));
    const sleeps = sent.filter((e) => e.sql.includes("sleep(120)"));
    check(sleeps.length === 4 && sleeps.every(onALane) && new Set(sleeps.map((e) => e.channel)).size === 4, `the sleeping statements: ${JSON.stringify(sleeps.map((e) => [e.channel, e.sql.slice(0, 24)]))}`);
    return { crowded, refusal: oneSpace(refusal), whileThree: middle, idle: [idleBefore, end.idle], channels: sleeps.map((e) => e.channel), shots: [refusedShot, await painted("43 nothing runs")] };
  }

  /** The queries, tabs, editors and files a step made go, whatever the step did. */
  async function cleanUpQueries() {
    await closeTabsExcept([]);
    const mine = vscode.window.tabGroups.all.flatMap((g) => g.tabs).filter((tab) => made.has(tab.input?.uri?.fsPath));
    await vscode.window.tabGroups.close(mine);
    for (const file of made) fs.rmSync(file, { force: true });
    made.clear();
  }

  /** A step on queries: the time limit it needs while it runs, then what it made is gone; a failure is on the screenshot before that. */
  async function queriesStep(name, limit, fn) {
    try {
      return await withTimeLimit(limit, fn);
    } catch (error) {
      shot(`FAIL ${name}`);
      throw error;
    } finally {
      await cleanUpQueries().catch((error) => say(`[e2e]   cleaning up the queries failed: ${error.message}`));
    }
  }

  await step("41 a model preview comes back while a sleeping query runs: two tabs on two lanes, and each tab shows its own query", () => queriesStep("41", 300, sideBySide));
  await step("42 Keep alive: a query kept alive runs past the time limit; switched off it stops one limit later, and Run again without the time limit keeps it alive", () => queriesStep("42", LIMIT, keepAliveRun));
  await step("43 four queries run at once, a fifth is refused, the ✕ of a running tab ends its query on the warehouse, and nothing is left running", () => queriesStep("43", 300, fourLanes));

  await step("17 closing VS Code (checked after exit: no dbt-s2 server left)", async () => ({ servers: api.projects.all().length }));
}

// ---- the lints (scenario lint: lint_vault) -------------------------------------------

const LINT_GOLDENS = path.join(__dirname, "../../server/fixtures/lint/goldens/messages.md");
/** The fenced blocks of a section of the lint goldens. */
function lintGolden(name) {
  const section = fs.readFileSync(LINT_GOLDENS, "utf8").split(`\n## ${name}\n`)[1];
  check(section, `no lint golden ${name}`);
  return section
    .split("\n## ")[0]
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

const LOST = "models/marts/customer_orders_lost.sql";
const MARTS_YAML = "models/marts/_marts.yml";
const SEVERITY = ["error", "warning", "information", "hint"];
const codeOf = (d) => (typeof d.code === "object" && d.code !== null ? d.code.value : d.code);
const lintDiagnostics = (file) =>
  vscode.languages.getDiagnostics(vscode.Uri.file(path.join(root(), file))).filter((d) => d.source === "dbt S2" && /^[a-z]+(-[a-z]+)+$/.test(String(codeOf(d))));
const chunkJoin = () => lintDiagnostics(LOST).find((d) => codeOf(d) === "chunk-join");

async function chunkLensTitle(file) {
  const lenses = await vscode.commands.executeCommand("vscode.executeCodeLensProvider", vscode.Uri.file(path.join(root(), file)));
  return (lenses ?? []).find((lens) => lens.command?.command === "dbtS2.showChunkPlan")?.command.title;
}

/** Title, placeholder and rows (`label description`) of the open quick pick. */
const quickPickShown = () =>
  cdp.workbench(`(() => {
    const widget = document.querySelector('.quick-input-widget');
    if (!widget || widget.style.display === 'none') return undefined;
    const rows = [...widget.querySelectorAll('.quick-input-list .monaco-list-row')].map(r => ({
      label: (r.querySelector('.label-name')?.innerText || '').trim(),
      description: (r.querySelector('.label-description')?.innerText || '').trim(),
    }));
    return {
      title: (widget.querySelector('.quick-input-title')?.innerText || '').trim(),
      placeholder: widget.querySelector('.quick-input-box input')?.getAttribute('placeholder') || '',
      rows,
    };
  })()`);

async function lintChecks() {
  await step("lint 1: the chunk-join warning on line 16 and the chunk lens", async () => {
    await open(LOST);
    const join = await waitFor(chunkJoin, 30000, "the chunk-join warning");
    check(join.range.start.line === 15, `the warning is on line ${join.range.start.line + 1}`);
    check(join.severity === vscode.DiagnosticSeverity.Warning, `severity ${SEVERITY[join.severity]}`);
    const related = (join.relatedInformation ?? []).map((r) => `${path.basename(r.location.uri.fsPath)}:${r.location.range.start.line + 1} ${r.message}`);
    check(related.length === 2, `related places: ${JSON.stringify(related)}`);
    const title = await waitFor(() => chunkLensTitle(LOST), 10000, "the chunk lens");
    check(title === lintGolden("chunk-lens")[1], `lens title "${title}"`);
    cursor(16, "sat_order.hub_order_hkey");
    await focusEditor();
    await vscode.commands.executeCommand("editor.action.showHover");
    await sleep(1500);
    const shotName = shot("lint 1 chunk-join warning and lens");
    await escape();
    return { message: join.message, related, lens: title, shot: shotName };
  });

  await step("lint 2: the light bulb opens the explanation", async () => {
    const ed = await open(LOST);
    const join = chunkJoin();
    check(join, "no chunk-join warning");
    const actions = await vscode.commands.executeCommand("vscode.executeCodeActionProvider", ed.document.uri, join.range);
    const titles = (actions ?? []).map((a) => a.title);
    const explain = (actions ?? []).find((a) => a.title === lintGolden("explain-action")[0]);
    check(explain?.command, `actions: ${JSON.stringify(titles)}`);
    await vscode.commands.executeCommand(explain.command.command, ...(explain.command.arguments ?? []));
    const doc = await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-text" && d.uri.path === "/dbt S2: chunk-join" && d.getText()),
      10000,
      "the explanation document",
    );
    const firstLine = doc.lineAt(0).text;
    check(firstLine === lintGolden("explain")[0].split("\n")[0], `first line "${firstLine}"`);
    const tab = vscode.window.tabGroups.all.flatMap((g) => g.tabs).find((t) => t.input?.uri?.toString() === doc.uri.toString());
    check(tab?.label === "dbt S2: chunk-join", `tab "${tab?.label}"`);
    await sleep(1000);
    const shotName = shot("lint 2 explanation beside");
    await vscode.commands.executeCommand("workbench.action.closeEditorsInOtherGroups");
    return { actions: titles, firstLine, tab: tab.label, shot: shotName };
  });

  await step("lint 3: the lens lists what each chunk reads and goes to sat_order", async () => {
    const ed = await open(LOST);
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    const done = vscode.commands.executeCommand("dbtS2.showChunkPlan", ed.document.uri.toString());
    const shown = await waitFor(async () => {
      const pick = await quickPickShown();
      return pick?.rows.length ? pick : undefined;
    }, 10000, "the quick pick");
    const golden = {
      title: lintGolden("chunk-lens-pick")[0].split("\n")[0].replace("customer_orders", "customer_orders_lost"),
      placeholder: lintGolden("chunk-lens-pick-checked")[1],
      rows: [
        { label: "hub_customer", description: "its part, by hub_customer_hkey" },
        { label: "link_customer_order", description: "its part, by hub_customer_hkey" },
        { label: "sat_order", description: "its part, by hub_order_hkey" },
      ],
    };
    await sleep(500);
    const shotName = shot("lint 3 chunk plan pick");
    check(JSON.stringify(shown) === JSON.stringify(golden), `the pick: ${JSON.stringify(shown)}`);
    await pickQuick("sat_order");
    await done;
    const at = where();
    check(at.file === LOST && at.line === 9, `the cursor is at ${JSON.stringify(at)}`);
    return { pick: shown, at, shot: shotName };
  });

  await step("lint 4: the six findings of _marts.yml and the Problems panel", async () => {
    await open(MARTS_YAML);
    const expected = lintGolden("lint-output")[0]
      .split("\n")
      .filter((line) => line.startsWith(`${MARTS_YAML}:`))
      .map((line) => {
        const [place, severity, rule] = line.split(/\s{2,}/);
        return `${place.split(":")[1]} ${severity === "hint" ? "information" : severity} ${rule}`;
      });
    const found = (await waitFor(() => (lintDiagnostics(MARTS_YAML).length === 6 ? lintDiagnostics(MARTS_YAML) : undefined), 10000, "six findings"))
      .map((d) => `${d.range.start.line + 1} ${SEVERITY[d.severity]} ${codeOf(d)}`)
      .sort((a, b) => parseInt(a) - parseInt(b));
    check(JSON.stringify(found) === JSON.stringify(expected), `found ${JSON.stringify(found)}, expected ${JSON.stringify(expected)}`);
    await vscode.commands.executeCommand("workbench.actions.view.problems");
    await sleep(1200);
    const shotName = shot("lint 4 marts yaml and problems");
    await vscode.commands.executeCommand("workbench.action.closePanel");
    return { found, shot: shotName };
  });

  await step("lint 5: disabling chunk-join hides the warning, resetting brings it back", async () => {
    await open(LOST);
    const config = () => vscode.workspace.getConfiguration("dbtS2", vscode.workspace.workspaceFolders[0].uri);
    await config().update("lint.disabledRules", ["chunk-join"], vscode.ConfigurationTarget.Workspace);
    const [, hiddenMs] = await timed(() => waitFor(() => !chunkJoin(), 10000, "the warning to go"));
    await sleep(800);
    const shotName = shot("lint 5 chunk-join disabled");
    await config().update("lint.disabledRules", undefined, vscode.ConfigurationTarget.Workspace);
    const [, backMs] = await timed(() => waitFor(chunkJoin, 10000, "the warning to come back"));
    check(server().running && phase() === "ready", "the server was not restarted");
    return { hiddenMs, backMs, shot: shotName };
  });

  await step("lint 6: reading sat_order in full clears the warning and changes the lens", async () => {
    const ed = await open(LOST);
    const line = ed.document.lineAt(8);
    check(line.text.includes("import_chunked('sat_order'"), `line 9 is "${line.text}"`);
    await ed.edit((edit) => edit.replace(line.range, "sat_order as (select * from {{ ref('sat_order') }})"));
    const saved = Date.now();
    await ed.document.save();
    await waitFor(() => !chunkJoin(), 10000, "the warning to go");
    const goneMs = Date.now() - saved;
    const title = await waitFor(async () => {
      const t = await chunkLensTitle(LOST);
      return t && t !== lintGolden("chunk-lens")[1] ? t : undefined;
    }, 10000, "the lens to change");
    await sleep(1000);
    const shotName = shot("lint 6 fixed");
    check(goneMs <= 2000, `the warning went after ${goneMs} ms (limit 2000)`);
    check(title === "4 chunks · 2 inputs filtered on hub_customer_hkey · 1 read in full", `lens title "${title}"`);
    return { goneMs, lens: title, shot: shotName };
  });
}

// ---- the Jinja SQL language, on lint_vault with no files.associations ----------------

const CTRL = 2;
const CUSTOMER_ORDERS = "models/marts/customer_orders.sql";
const MACRO = "macros/import_chunked.sql";

const languageOf = (file) => vscode.workspace.textDocuments.find((d) => d.uri.fsPath === path.join(root(), file))?.languageId;

/** Distinct colours of the words on screen in the active editor. */
const editorColours = () =>
  cdp.workbench(`(() => {
    const lines = document.querySelector('.editor-group-container.active .monaco-editor .view-lines');
    if (!lines) return [];
    return [...new Set([...lines.querySelectorAll('span > span')].filter(s => s.innerText.trim()).map(s => getComputedStyle(s).color))];
  })()`);

/** The first and last line numbers on screen in the active editor. */
const linesOnScreen = () =>
  cdp.workbench(`(() => {
    const numbers = [...document.querySelectorAll('.editor-group-container.active .monaco-editor .line-numbers')].map(e => Number(e.innerText)).filter(Boolean);
    return numbers.length ? [Math.min(...numbers), Math.max(...numbers)] : [];
  })()`);

async function setTheme(theme) {
  await vscode.workspace.getConfiguration("workbench").update("colorTheme", theme, vscode.ConfigurationTarget.Global);
  await sleep(1500);
}

/** A model or macro opens as Jinja SQL; one screenshot in the default dark theme, one in the default light. */
async function themedShots(file, lastLine) {
  await open(file);
  await waitFor(() => languageOf(file) === "jinja-sql", 10000, `${file} to open as jinja-sql`);
  await vscode.commands.executeCommand("workbench.action.closePanel");
  await vscode.commands.executeCommand("workbench.action.closeSidebar");
  const ed = editor();
  ed.selection = new vscode.Selection(0, 0, 0, 0);
  ed.revealRange(new vscode.Range(0, 0, 0, 0), vscode.TextEditorRevealType.AtTop);
  await sleep(1500);
  const shown = await linesOnScreen();
  check(shown[0] === 1 && shown[1] >= lastLine, `lines ${shown.join(" to ")} on screen, wanted 1 to ${lastLine}`);
  const dark = await editorColours();
  const darkShot = shot(`language ${path.basename(file)} dark`);
  const light = vscode.workspace.getConfiguration("workbench").inspect("preferredLightColorTheme")?.defaultValue;
  check(light, "no default light theme");
  await setTheme(light);
  try {
    const lightColours = await editorColours();
    const lightShot = shot(`language ${path.basename(file)} light`);
    check(dark.length >= 5 && lightColours.length >= 5, `colours on screen: dark ${dark.length}, light ${lightColours.length}`);
    return { language: languageOf(file), lines: shown, darkColours: dark.length, lightColours: lightColours.length, lightTheme: light, darkShot, lightShot };
  } finally {
    await setTheme(undefined);
  }
}

async function languageChecks() {
  const typing = "models/marts/language_typing.sql";
  const plain = "scripts/setup.sql";

  await step("language 1: customer_orders opens as jinja-sql, dark and light", () => themedShots(CUSTOMER_ORDERS, 47));
  await step("language 2: the macro import_chunked, dark and light", () => themedShots(MACRO, 7));

  await step("language 3: typing {{ closes the tag, ref + Tab writes the call", async () => {
    const ed = await open(typing);
    await waitFor(() => languageOf(typing) === "jinja-sql", 10000, "the model to open as jinja-sql");
    const end = ed.document.lineAt(ed.document.lineCount - 1).range.end;
    ed.selection = new vscode.Selection(end, end);
    await focusEditor();
    await cdp.type("{");
    await cdp.type("{");
    await sleep(300);
    const line = () => editor().document.lineAt(editor().selection.active.line).text;
    const closed = line();
    const column = editor().selection.active.character;
    const closedShot = shot("language 3 typed {{");
    check(closed === "{{ }}" && column === 2, `after typing {{ the line is "${closed}", cursor at ${column}`);
    await vscode.commands.executeCommand("workbench.action.files.revert");
    await waitFor(() => line() === "", 3000, "the line to be empty again");
    editor().selection = new vscode.Selection(end, end);
    await focusEditor();
    await cdp.type("ref");
    await waitFor(() => cdp.workbench("!!document.querySelector('.editor-widget.suggest-widget.visible')"), 5000, "the suggestions");
    await sleep(500);
    const suggestShot = shot("language 3 ref suggestion");
    await cdp.press("Tab", "Tab", 9);
    await sleep(500);
    const expanded = line();
    const at = editor().selection.active.character;
    const afterShot = shot("language 3 ref expanded");
    await vscode.commands.executeCommand("workbench.action.files.revert");
    check(expanded === "{{ ref('') }}" && at === 8, `after ref + Tab the line is "${expanded}", cursor at ${at}`);
    return { closed, expanded, closedShot, suggestShot, afterShot };
  });

  await step("language 4: Ctrl+' opens the compiled SQL beside", async () => {
    await open(CUSTOMER_ORDERS);
    cursor(39, "hub_customer_hkey");
    await focusEditor();
    await cdp.press("'", "Quote", 222, CTRL);
    const compiled = await waitFor(
      () => vscode.window.visibleTextEditors.find((e) => e.document.uri.scheme === "dbt-s2-compiled" && e.document.getText().includes("hub_customer_hkey")),
      15000,
      "the compiled SQL beside",
    );
    await sleep(800);
    const shotName = shot("language 4 compiled sql beside");
    check(compiled.viewColumn === vscode.ViewColumn.Two, `the compiled SQL is in column ${compiled.viewColumn}`);
    check(compiled.document.languageId === "sql", `the compiled SQL is ${compiled.document.languageId}`);
    await vscode.commands.executeCommand("workbench.action.closeEditorsInOtherGroups");
    return { compiled: path.basename(compiled.document.uri.path), language: compiled.document.languageId, shot: shotName };
  });

  await step("language 5: hover and F12 on a column still answer", async () => {
    const ed = await open(CUSTOMER_ORDERS);
    check(ed.document.languageId === "jinja-sql", `language ${ed.document.languageId}`);
    const pos = cursor(39, "hub_customer_hkey");
    const hovers = await vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, pos);
    check(hoverText(hovers).length > 0, "no hover");
    await focusEditor();
    await vscode.commands.executeCommand("editor.action.showHover");
    await sleep(1200);
    const hoverShot = shot("language 5 hover");
    await escape();
    await pressF12(false);
    const at = where();
    check(at.file === CUSTOMER_ORDERS && at.line < 39, `F12 landed at ${JSON.stringify(at)}`);
    return { hover: hoverText(hovers).split("\n")[0], at, hoverShot, f12Shot: shot("language 5 f12") };
  });

  await step("language 6: a plain .sql file outside the project's folders stays sql", async () => {
    await open(plain);
    await sleep(1500);
    check(languageOf(plain) === "sql", `language ${languageOf(plain)}`);
    return { language: languageOf(plain) };
  });

  await step("language 7: Ctrl+Enter offline: the Results panel offers Go Live", async () => {
    await open(CUSTOMER_ORDERS);
    cursor(1, "with");
    await pressKeys("Enter", "Enter", 13, CTRL);
    const shown = await waitFor(
      () => inResults("(d) => { const b = [...d.querySelectorAll('button')].find(b => b.innerText.trim() === 'Go Live'); return b ? d.querySelector('.state')?.innerText : undefined; }"),
      10000,
      "the Go Live button in the Results panel",
    );
    await sleep(500);
    const shotName = shot("language 7 preview offline");
    check(shown.includes("dbt S2 is offline. Go live first"), `the Results panel reads: ${shown}`);
    await vscode.commands.executeCommand("workbench.action.closePanel");
    return { shown: oneSpace(shown), shot: shotName };
  });

  await step("language 8: a model switched to sql by hand stays sql", async () => {
    const ed = await open(CUSTOMER_ORDERS);
    await vscode.languages.setTextDocumentLanguage(ed.document, "sql");
    await sleep(1500);
    check(languageOf(CUSTOMER_ORDERS) === "sql", `language ${languageOf(CUSTOMER_ORDERS)}`);
    await vscode.languages.setTextDocumentLanguage(editor().document, "jinja-sql");
    return { language: "sql" };
  });
}

// ---- errors while you type (scenario typing: lint_vault) -----------------------------

const EDIT_GOLDENS = path.join(__dirname, "../../server/fixtures/edit/goldens");
/** The fenced blocks of a section of one of the editing goldens (`errors.md`, `completions.md`, …). */
function editGolden(file, name) {
  const section = fs.readFileSync(path.join(EDIT_GOLDENS, file), "utf8").split(`\n## ${name}\n`)[1];
  check(section, `no section ${name} in ${file}`);
  return section
    .split("\n## ")[0]
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd());
}

/**
 * The blocks right after the text of a section that holds `sentence` (one line of the golden),
 * up to the next text: picked by what the golden says, so a new block elsewhere shifts nothing.
 */
function goldenAfter(file, name, sentence) {
  const section = fs.readFileSync(path.join(EDIT_GOLDENS, file), "utf8").split(`\n## ${name}\n`)[1];
  check(section, `no section ${name} in ${file}`);
  const parts = section.split("\n## ")[0].split("```\n");
  const at = parts.findIndex((text, i) => i % 2 === 0 && i + 1 < parts.length && text.includes(sentence));
  check(at >= 0, `no block after "${sentence}" in ${file}, section ${name}`);
  const blocks = [];
  for (let i = at + 1; i < parts.length; i += 2) {
    blocks.push(parts[i].trimEnd());
    if (i + 1 >= parts.length || parts[i + 1].trim() !== "") break;
  }
  return blocks;
}

/** A screenshot under a fixed name, for the person who looks at them. */
function namedShot(name) {
  const file = path.join(OUT, name);
  try {
    execFileSync("import", ["-window", "root", file]);
  } catch (error) {
    return `screenshot failed: ${error.message}`;
  }
  return name;
}

/** As errors.md writes places: 1-based, end exclusive. */
const placeOf = (d) => `${d.range.start.line + 1}:${d.range.start.character + 1}-${d.range.end.line + 1}:${d.range.end.character + 1}`;
const problemKey = (d) => `${placeOf(d)} ${SEVERITY[d.severity]} ${codeOf(d)} ${d.message}`;
const problemKeys = (uri) => vscode.languages.getDiagnostics(uri).map(problemKey).sort();
/** Problems of `uri` that are not in `baseline` (a list of keys). */
function newProblems(uri, baseline) {
  const left = [...baseline];
  return vscode.languages.getDiagnostics(uri).filter((d) => {
    const i = left.indexOf(problemKey(d));
    if (i < 0) return true;
    left.splice(i, 1);
    return false;
  });
}

/** Records what a step expected and did not find, and goes on, so one run shows every step. */
function expectations() {
  const missed = [];
  return {
    missed,
    that(condition, message) {
      if (!condition) missed.push(message);
      return condition;
    },
    async wait(probe, timeoutMs, what) {
      try {
        return await waitFor(probe, timeoutMs, what);
      } catch (error) {
        missed.push(error.message);
        return undefined;
      }
    },
    done(detail) {
      check(missed.length === 0, `${missed.join("; ")} (${JSON.stringify(detail)})`);
      return detail;
    },
  };
}

/** The server said the newest text of the document was analysed, with this outcome. */
const analysedAs = (doc, outcome) =>
  api.projects.analysed.version(doc.uri.toString()) >= doc.version && api.projects.analysed.outcome(doc.uri.toString()) === outcome;

/** Centre of the dbt S2 status bar entry. */
const statusBarPoint = () =>
  cdp.workbench(`(() => {
    const e = [...document.querySelectorAll('.statusbar-item')].find(e => (e.getAttribute('aria-label') || e.innerText || '').includes('dbt S2'));
    const r = e && e.getBoundingClientRect();
    return r ? { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) } : undefined;
  })()`);

/** Hovers the status bar entry and returns the tooltip's line holding `text`; the tooltip stays open. */
async function statusTooltipLine(text) {
  const at = await statusBarPoint();
  const line = at ? await cdp.hoverText(at.x, at.y, text, 5000) : undefined;
  // Done fading in before a screenshot.
  await sleep(700);
  return line;
}

/** The rows of the open light bulb menu, and the focused one. */
const codeActionMenu = () =>
  cdp.workbench(`(() => {
    const rows = [...document.querySelectorAll('.action-widget .monaco-list-row.action')].filter(r => r.offsetParent !== null);
    return rows.length ? { rows: rows.map(r => r.innerText.trim()), focused: (rows.find(r => r.classList.contains('focused'))?.innerText || '').trim() } : undefined;
  })()`);

async function typingChecks() {
  const file = path.join(root(), CUSTOMER_ORDERS);
  const uri = vscode.Uri.file(file);
  const saved = fs.readFileSync(file, "utf8");
  let baseline = [];
  const after = (section, sentence) => goldenAfter("errors.md", section, sentence)[0];
  const typo = after("unknown-column", "typed as `links.hub_custmer_hkey`");
  const typoFix = after("unknown-column", "Fix:");
  const openTag = after("jinja", "Line 2 typed up to");
  const jinjaWaits = after("jinja", "While a Jinja error stands");
  const misspelt = after("sql-syntax", "A misspelt keyword");
  const missingAfterFrom = after("sql-syntax", "A scratch file with");

  /** customer_orders in front, as saved, and its problems once the server has seen that text. */
  async function savedModel(e) {
    const ed = await open(CUSTOMER_ORDERS);
    if (ed.document.isDirty) await vscode.commands.executeCommand("workbench.action.files.revert");
    await e.wait(() => analysedAs(ed.document, "current"), 20000, "the server to analyse the open text");
    await sleep(500);
    return ed;
  }

  /** Cursor after the `o` of `customer` in `links.hub_customer_hkey`, line 34. */
  function atTypo(ed) {
    const line = ed.document.lineAt(33).text;
    const start = line.indexOf("links.hub_customer_hkey");
    check(start >= 0, `line 34 is "${line}"`);
    const pos = new vscode.Position(33, start + "links.hub_custo".length);
    ed.selection = new vscode.Selection(pos, pos);
    ed.revealRange(new vscode.Range(pos, pos), vscode.TextEditorRevealType.InCenter);
  }

  await step("typing 1: a mistyped column is underlined before saving", async () => {
    const e = expectations();
    const ed = await savedModel(e);
    baseline = problemKeys(uri);
    atTypo(ed);
    await focusEditor();
    const typed = Date.now();
    await cdp.press("Backspace", "Backspace", 8);
    await waitFor(() => ed.document.lineAt(33).text.includes("links.hub_custmer_hkey"), 2000, "the typo in the text");
    const found = await e.wait(() => newProblems(uri, baseline).find((d) => codeOf(d) === "unknown-column"), 3000, "an unknown-column problem");
    const ms = Date.now() - typed;
    const fresh = newProblems(uri, baseline);
    if (found) {
      e.that(fresh.length === 1, `new problems: ${JSON.stringify(fresh.map(problemKey))}`);
      e.that(found.message === typo, `message "${found.message}"`);
      e.that(placeOf(found) === "34:25-34:41", `place ${placeOf(found)}`);
      e.that(found.severity === vscode.DiagnosticSeverity.Warning, `severity ${SEVERITY[found.severity]}`);
      e.that(found.source === "dbt S2", `source ${found.source}`);
    }
    ed.selection = new vscode.Selection(33, 30, 33, 30);
    await focusEditor();
    await vscode.commands.executeCommand("editor.action.showHover");
    await sleep(1500);
    const shotName = namedShot("typing-1-underlined.png");
    await escape();
    return e.done({ ms, problem: found && problemKey(found), baseline: baseline.length, shot: shotName });
  });

  await step("typing 2: Ctrl+. offers the fix and Enter applies it", async () => {
    const e = expectations();
    const ed = editor();
    const typo = newProblems(uri, baseline).find((d) => codeOf(d) === "unknown-column");
    let viaApi = false;
    if (typo) {
      const actions = (await vscode.commands.executeCommand("vscode.executeCodeActionProvider", uri, typo.range)) ?? [];
      const fix = actions.find((a) => a.title === typoFix);
      e.that(fix, `actions: ${JSON.stringify(actions.map((a) => a.title))}`);
      if (fix) {
        e.that(fix.kind?.value === "quickfix", `kind ${fix.kind?.value}`);
        e.that(fix.edit, "the fix has no edit");
        // Not checked here: fix.diagnostics. VS Code's API command returns no diagnostics on an
        // action; the server's test a_fix_names_the_problem_it_fixes covers it.
      }
    } else e.that(false, "no unknown-column problem to fix");
    ed.selection = new vscode.Selection(33, 30, 33, 30);
    await focusEditor();
    await cdp.press(".", "Period", 190, CTRL);
    const menu = await e.wait(async () => {
      const m = await codeActionMenu();
      return m?.rows.some((r) => r.includes(typoFix)) ? m : undefined;
    }, 5000, `the light bulb menu with ${typoFix}`);
    await sleep(400);
    const shotName = namedShot("typing-2-fix.png");
    if (menu) {
      for (let i = 0; i < 10 && !(await codeActionMenu())?.focused.includes(typoFix); i++) {
        await cdp.press("ArrowDown", "ArrowDown", 40);
        await sleep(150);
      }
      await cdp.press("Enter", "Enter", 13);
    } else {
      await escape();
    }
    if (!(await e.wait(() => ed.document.getText() === saved, 2000, "the text to equal the saved text"))) {
      viaApi = true;
      await vscode.commands.executeCommand("workbench.action.files.revert");
    }
    const back = await e.wait(() => JSON.stringify(problemKeys(uri)) === JSON.stringify(baseline), 3000, "the problems of the saved file");
    return e.done({ menu: menu?.rows, viaApi, problemsBack: !!back, shot: shotName });
  });

  await step("typing 3: cutting the }} of line 2 is one Jinja error, and SQL checks wait", async () => {
    const e = expectations();
    const ed = await savedModel(e);
    const line = ed.document.lineAt(1).text;
    const close = line.lastIndexOf("}}");
    check(close > 0, `line 2 is "${line}"`);
    ed.selection = new vscode.Selection(1, close, 1, close + 2);
    await focusEditor();
    await cdp.press("x", "KeyX", 88, CTRL);
    await waitFor(() => !ed.document.lineAt(1).text.includes("}}"), 2000, "the }} to be cut");
    const found = await e.wait(() => newProblems(uri, baseline).find((d) => codeOf(d) === "jinja"), 3000, "a jinja problem");
    if (found) {
      e.that(found.message === openTag, `message "${found.message}"`);
      e.that(placeOf(found) === "2:19-2:21", `place ${placeOf(found)}`);
      e.that(found.severity === vscode.DiagnosticSeverity.Error, `severity ${SEVERITY[found.severity]}`);
      e.that(newProblems(uri, baseline).length === 1, `new problems: ${JSON.stringify(newProblems(uri, baseline).map(problemKey))}`);
    }
    const now = problemKeys(uri);
    // The house style's hint on the tag whose }} is cut lies inside the change, and goes with it.
    const insideTheCut = (k) => {
      const at = /^(\d+):(\d+)-(\d+):(\d+) /.exec(k);
      return !!at && +at[1] <= 2 && +at[3] >= 2 && +at[2] <= close + 2 && +at[4] >= close + 1;
    };
    const gone = baseline.filter((k) => !now.includes(k) && !insideTheCut(k));
    e.that(gone.length === 0, `problems of the saved file gone: ${JSON.stringify(gone)}`);
    const goneInside = baseline.filter((k) => !now.includes(k) && insideTheCut(k));
    e.that(goneInside.every((k) => / hint /.test(k)), `problems inside the cut gone: ${JSON.stringify(goneInside)}`);
    const wanted = jinjaWaits;
    await e.wait(() => api.projects.analysed.line(uri.toString()) === wanted, 3000, "the tooltip line");
    const hovered = await statusTooltipLine(wanted);
    if (!hovered) {
      await vscode.commands.executeCommand("workbench.actions.view.problems");
      await sleep(800);
    }
    const shotName = namedShot("typing-3-jinja.png");
    e.that(!hovered || hovered.trim() === wanted, `tooltip line "${hovered}"`);
    await vscode.commands.executeCommand("workbench.action.closePanel");
    await cdp.hover(10, 10);
    ed.selection = new vscode.Selection(1, close, 1, close);
    await focusEditor();
    await cdp.press("v", "KeyV", 86, CTRL);
    const pasted = await e.wait(() => ed.document.getText() === saved, 2000, "the }} pasted back");
    if (!pasted) await vscode.commands.executeCommand("workbench.action.files.revert");
    await e.wait(() => JSON.stringify(problemKeys(uri)) === JSON.stringify(baseline), 3000, "the problems of the saved file");
    await e.wait(() => api.projects.analysed.line(uri.toString()) === undefined, 3000, "the tooltip line to go");
    return e.done({ problem: found && problemKey(found), tooltip: hovered ?? "not hovered: Problems panel instead", pasted: !!pasted, shot: shotName });
  });

  await step("typing 4: the compiled SQL follows typing", async () => {
    const e = expectations();
    const ed = await savedModel(e);
    // Room for the model and its compiled SQL side by side.
    await vscode.commands.executeCommand("workbench.action.closeSidebar");
    cursor(39, "hub_customer_hkey");
    await focusEditor();
    await cdp.press("'", "Quote", 222, CTRL);
    const compiled = await waitFor(
      () => vscode.window.visibleTextEditors.find((v) => v.document.uri.scheme === "dbt-s2-compiled" && v.document.getText().includes("hub_customer_hkey")),
      15000,
      "the compiled SQL beside",
    );
    let changes = 0;
    const counting = vscode.workspace.onDidChangeTextDocument((event) => {
      if (event.document === compiled.document && event.contentChanges.length > 0) changes++;
    });
    try {
      const last = ed.document.lineAt(44);
      check(last.text.trim().endsWith("as last_order_ts"), `line 45 is "${last.text}"`);
      ed.selection = new vscode.Selection(last.range.end, last.range.end);
      await focusEditor();
      const typed = Date.now();
      await cdp.keys(", 1 as typed_now");
      e.that(ed.document.lineAt(44).text.endsWith("as last_order_ts, 1 as typed_now"), `line 45 is "${ed.document.lineAt(44).text}"`);
      const shown = await e.wait(() => compiled.document.getText().includes("typed_now"), 3000, "typed_now in the compiled SQL");
      const ms = Date.now() - typed;
      const at = compiled.document.getText().indexOf("typed_now");
      if (at >= 0) compiled.revealRange(new vscode.Range(compiled.document.positionAt(at), compiled.document.positionAt(at)), vscode.TextEditorRevealType.InCenter);
      await sleep(800);
      const shotName = namedShot("typing-4-compiled.png");
      // Nothing changes in the view once it holds the newest text.
      const settledChanges = changes;
      await sleep(2000);
      e.that(changes === settledChanges, `the view changed ${changes - settledChanges} more times without new text`);
      await vscode.commands.executeCommand("workbench.action.files.revert");
      await e.wait(() => !compiled.document.getText().includes("typed_now"), 3000, "the compiled SQL to follow the revert");
      return e.done({ ms: shown ? ms : undefined, changesWhileTyping: settledChanges, shot: shotName });
    } finally {
      counting.dispose();
      await vscode.commands.executeCommand("workbench.action.closeEditorsInOtherGroups");
      await vscode.commands.executeCommand("workbench.view.explorer");
    }
  });

  await step("typing 5: an untitled SQL file is checked with the project's names", async () => {
    const e = expectations();
    const doc = await vscode.workspace.openTextDocument({ language: "sql" });
    await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    try {
      await focusEditor();
      const text = "select 1; selct 2; select 3 from; select 4";
      await cdp.keys(text);
      e.that(doc.getText() === text, `the text is "${doc.getText()}"`);
      e.that(doc.languageId === "sql", `language ${doc.languageId}: scratch SQL is not switched to Jinja SQL`);
      const route = api.projects.routeFor(doc);
      e.that(route?.scratch && route.server.name === "lint_vault", `route ${route && `${route.server.name} scratch ${route.scratch}`}`);
      const found = await e.wait(() => {
        const d = vscode.languages.getDiagnostics(doc.uri);
        return d.length >= 2 ? d : undefined;
      }, 3000, "two problems");
      await sleep(1200);
      const all = vscode.languages.getDiagnostics(doc.uri).map((d) => `${placeOf(d)} ${codeOf(d)} ${d.message}`).sort();
      if (found) {
        const expected = [`1:11-1:16 sql-syntax ${misspelt}`, `1:29-1:33 sql-syntax ${missingAfterFrom}`];
        e.that(JSON.stringify(all) === JSON.stringify(expected), `problems ${JSON.stringify(all)}, expected ${JSON.stringify(expected)}`);
      }
      const scratch = await statusTooltipLine("Scratch SQL:");
      const shotName = namedShot("typing-5-scratch.png");
      e.that(scratch?.trim() === "Scratch SQL: names come from the project lint_vault.", `tooltip line "${scratch}"`);
      const status = await statusBarText();
      e.that(/dbt S2/.test(status), "the status bar entry is hidden");
      await cdp.hover(10, 10);
      return e.done({ problems: all, tooltip: scratch, shot: shotName });
    } finally {
      await vscode.window.showTextDocument(doc);
      await vscode.commands.executeCommand("workbench.action.revertAndCloseActiveEditor");
    }
  });

  await step("typing 6: with dbtS2.diagnostics.asYouType off, the typo shows after saving only", async () => {
    const e = expectations();
    const config = () => vscode.workspace.getConfiguration("dbtS2", vscode.workspace.workspaceFolders[0].uri);
    const restartedWith = async (value) => {
      let restarted = false;
      const sub = api.projects.onDidChange((s) => {
        if (s && !s.status) restarted = true;
      });
      try {
        await config().update("diagnostics.asYouType", value, vscode.ConfigurationTarget.Workspace);
        await waitFor(() => restarted, 10000, "the server to restart");
        await waitFor(() => phase() === "ready", 60000, "ready after the restart");
      } finally {
        sub.dispose();
      }
    };
    await restartedWith(false);
    try {
      const ed = await open(CUSTOMER_ORDERS);
      await sleep(2000);
      const before = problemKeys(uri);
      atTypo(ed);
      await focusEditor();
      await cdp.press("Backspace", "Backspace", 8);
      await waitFor(() => ed.document.lineAt(33).text.includes("links.hub_custmer_hkey"), 2000, "the typo in the text");
      await sleep(3000);
      const unsaved = newProblems(uri, before);
      e.that(unsaved.length === 0, `problems before saving: ${JSON.stringify(unsaved.map(problemKey))}`);
      const unsavedShot = namedShot("typing-6-off-unsaved.png");
      await focusEditor();
      await cdp.press("s", "KeyS", 83, CTRL);
      await waitFor(() => !ed.document.isDirty, 3000, "the save");
      const found = await e.wait(() => newProblems(uri, before).find((d) => codeOf(d) === "unknown-column"), 10000, "the unknown-column problem after saving");
      e.that(!found || placeOf(found) === "34:25-34:41", `place ${found && placeOf(found)}`);
      e.that(!found || found.message === typo, `message "${found?.message}"`);
      ed.selection = new vscode.Selection(33, 30, 33, 30);
      await sleep(800);
      const savedShot = namedShot("typing-6-off-saved.png");
      return e.done({ unsaved: unsaved.length, saved: found && problemKey(found), unsavedShot, savedShot });
    } finally {
      // Back to the file and the setting the scenario started with.
      const doc = await vscode.workspace.openTextDocument(uri);
      const all = new vscode.WorkspaceEdit();
      all.replace(uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), saved);
      await vscode.workspace.applyEdit(all);
      await doc.save();
      await restartedWith(undefined);
      check(fs.readFileSync(file, "utf8") === saved, "customer_orders.sql differs from the fixture at the end");
    }
  });
}

// ---- shared by completion, reading and format (on copies of lint_vault) --------------

/** One golden line `label | grey text | what is inserted` for a completion item. */
function itemLine(item) {
  const label = typeof item.label === "string" ? item.label : `${item.label.label}${item.label.detail ?? ""}`;
  const grey = (typeof item.label === "object" && item.label.description) || item.detail || "";
  const inserted = item.insertText === undefined ? label : typeof item.insertText === "string" ? item.insertText : item.insertText.value;
  return [label, grey, inserted === label ? "" : inserted].filter((part) => part !== "").join(" | ");
}

/** Markdown as read: no bold, links as their text, no trailing spaces. */
const plainMarkdown = (value) =>
  String(typeof value === "object" && value !== null ? value.value : value ?? "")
    .replace(/\*\*/g, "")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .split("\n")
    .map((line) => line.trimEnd())
    .join("\n")
    .trim();

const SNIPPET_PREFIXES = new Set(
  Object.values(JSON.parse(fs.readFileSync(path.join(__dirname, "../snippets/jinja-sql.json"), "utf8"))).map((s) => s.prefix),
);

const compareText = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

/** The list at a place, in the order the suggest widget shows it with nothing typed: our snippets and plain words left out. */
async function completionItems(uri, pos, trigger, resolve = 0) {
  const list = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", uri, pos, trigger, resolve);
  const label = (i) => (typeof i.label === "string" ? i.label : i.label.label);
  return (list?.items ?? [])
    .filter((i) => !(i.kind === vscode.CompletionItemKind.Snippet && SNIPPET_PREFIXES.has(label(i))))
    // VS Code's words of the document, offered when no provider answers.
    .filter((i) => !(i.kind === vscode.CompletionItemKind.Text && !i.detail && !i.documentation))
    .sort((a, b) => compareText(a.sortText ?? label(a), b.sortText ?? label(b)) || compareText(label(a), label(b)));
}

/**
 * Opens `file` with its saved text changed by `edit(lines)`, which returns the cursor as a line and
 * a `▮` in it; runs `fn(editor, position)`; reverts the file.
 */
async function withTyped(file, edit, fn) {
  const ed = await open(file);
  const doc = ed.document;
  if (doc.isDirty) await vscode.commands.executeCommand("workbench.action.files.revert");
  const lines = doc.getText().split("\n");
  const at = edit(lines);
  const line = lines.findIndex((l) => l.includes("▮"));
  check(line >= 0, "no ▮ in the typed text");
  const character = lines[line].indexOf("▮");
  lines[line] = lines[line].replace("▮", "");
  const whole = new vscode.WorkspaceEdit();
  whole.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), lines.join("\n"));
  await vscode.workspace.applyEdit(whole);
  const pos = new vscode.Position(line, character);
  ed.selection = new vscode.Selection(pos, pos);
  ed.revealRange(new vscode.Range(pos, pos), vscode.TextEditorRevealType.InCenter);
  // The server has read the newest text, whatever it made of it.
  await waitFor(() => (api.projects.analysed.version(doc.uri.toString()) ?? -1) >= doc.version, 5000, "the server to read the typed text").catch(() => undefined);
  try {
    return await fn(ed, pos, at);
  } finally {
    await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    await vscode.commands.executeCommand("workbench.action.files.revert");
  }
}

/** `actual` against a golden block: all of it, its first lines, or its last lines. */
function compareLines(e, what, actual, block, mode = "all") {
  const expected = block.split("\n");
  const got = mode === "prefix" ? actual.slice(0, expected.length) : mode === "suffix" ? actual.slice(-expected.length) : actual;
  e.that(JSON.stringify(got) === JSON.stringify(expected), `${what}: got ${JSON.stringify(got)}, expected ${JSON.stringify(expected)}`);
}

// ---- completion and signature help (scenario completion) ------------------------------

const completionAfter = (name, sentence) => goldenAfter("completions.md", name, sentence)[0];
const MARTS_YML = "models/marts/_marts.yml";
const label = (item) => (typeof item.label === "string" ? item.label : item.label.label);
const fromCte = (name) => (l) => l.splice(19, 0, `${name} as (`, "    select * from ▮", "),");

/**
 * The cases of completions.md: the text as typed (`▮` is the cursor), and the blocks it must show,
 * each named by the sentence above it, all of it or its first or last lines.
 */
const COMPLETION_CASES = [
  { name: "from", edit: fromCte("recent"), blocks: [["The CTEs above, in the order they are defined", "all"]] },
  { name: "from", label: "a CTE named like a model", edit: fromCte("link_customer_order"), blocks: [["What is named like the CTE leads", "prefix"]] },
  {
    name: "join-condition",
    edit: (l) => l.splice(19, 0, "pairs as (", "    select customers.customer_bk, links.hub_order_hkey", "    from customers", "    join links on ▮", "),"),
    blocks: [["First the condition other models use", "all"]],
  },
  { name: "column-of-input", edit: (l) => (l[25] = "        links.▮,"), trigger: ".", blocks: [["The input's columns in the order", "all"]] },
  { name: "select-item", edit: (l) => l.splice(27, 0, "        ▮"), blocks: [["Columns input by input", "prefix"], ["After these come every other function", "suffix"]] },
  { name: "after-from", edit: (l) => (l.splice(45, 2, "from joined ▮"), l), blocks: [["The words the statement can continue with", "all"]] },
  { name: "group-by", edit: (l) => (l[46] = "group by ▮"), blocks: [["Line 47 is retyped", "all"]] },
  { name: "all-columns", edit: (l) => (l[1] = "    select ▮ from {{ ref('hub_customer') }}"), blocks: [["Line 2 is retyped", "prefix"]] },
  { name: "ref", edit: (l) => (l[1] = "    select * from {{ ref('▮') }}"), trigger: "'", blocks: [["Models by use, then by name", "all"]] },
  { name: "source", edit: (l) => (l[1] = "    select * from {{ source('▮') }}"), trigger: "'", blocks: [["source('▮')", "all"]] },
  { name: "source", label: "tables", edit: (l) => (l[1] = "    select * from {{ source('raw', '▮') }}"), trigger: "'", blocks: [["source('raw', '▮')", "all"]] },
  { name: "jinja", edit: (l) => (l[2] = "    {{ ▮ }}"), blocks: [["the macros this project calls", "prefix"]] },
  {
    name: "jinja-tag",
    edit: (l) => l.splice(11, 0, "    {% if is_incremental() %}", "    {% ▮ %}"),
    blocks: [["The tag that closes the open block", "all"]],
  },
  {
    name: "jinja-tag",
    label: "after the word of a tag, the list of section jinja",
    edit: (l) => l.splice(11, 0, "    {% if ▮ %}{% endif %}"),
    blocks: [["the macros this project calls", "prefix", "jinja"]],
  },
  { name: "config", edit: (l) => l.splice(0, 0, "{{ config(▮) }}"), trigger: "(", blocks: [["How it is built; the table on SingleStore", "prefix"]] },
  {
    name: "config",
    label: "a setting that takes columns",
    edit: (l) => l.splice(0, 0, "{{ config(shard_key=[▮]) }}"),
    blocks: [["Inside the brackets of a setting that takes columns", "all"]],
  },
  {
    name: "config",
    label: "the same inside quotes",
    edit: (l) => l.splice(0, 0, "{{ config(shard_key=['▮']) }}"),
    trigger: "'",
    // Inserted without the quotes: the label itself.
    blocks: [["Inside the brackets of a setting that takes columns", "all", undefined, (line) => line.replace(/ \| '[^']*'$/, "")]],
  },
  { name: "config", label: "materialized values", edit: (l) => l.splice(0, 0, "{{ config(materialized='▮') }}"), trigger: "'", blocks: [["Inside the quotes of `materialized=", "all"]] },
  {
    name: "yaml-columns",
    file: MARTS_YML,
    yaml: true,
    edit: (l) => l.splice(9, 0, "    columns:", "      - name: ▮"),
    blocks: [["The columns the model returns that the YAML does not list", "all"]],
  },
];

async function completionChecks() {
  for (const c of COMPLETION_CASES) {
    await step(`completion ${c.name}${c.label ? ` (${c.label})` : ""}: the golden list in the golden order`, async () => {
      if (c.yaml && !api.projects.sendsYaml) return { skipped: "the project's YAML does not go to the server yet (PROJECT_YAML_TO_SERVER)" };
      const e = expectations();
      return withTyped(c.file ?? CUSTOMER_ORDERS, c.edit, async (ed, pos) => {
        const items = await completionItems(ed.document.uri, pos, c.trigger);
        const lines = items.map(itemLine);
        for (const [sentence, mode, section, transform] of c.blocks) {
          const block = completionAfter(section ?? c.name, sentence);
          compareLines(e, `the block after "${sentence}" (${mode})`, lines, transform ? block.split("\n").map(transform).join("\n") : block, mode);
        }
        return e.done({ count: lines.length, first: lines.slice(0, 5) });
      });
    });
  }

  await step("completion jinja-tag: an open tag gets its ` %}`, no block open starts at if, a for offers else", async () => {
    const e = expectations();
    const inserted = (i) => (i.insertText === undefined ? label(i) : typeof i.insertText === "string" ? i.insertText : i.insertText.value);
    const listAt = (edit) => withTyped(CUSTOMER_ORDERS, edit, async (ed, pos) => completionItems(ed.document.uri, pos));
    const open = await listAt((l) => l.splice(11, 0, "    {% if is_incremental() %}", "    {% ▮"));
    e.that(open.length > 0 && open.every((i) => inserted(i).endsWith(" %}")), `inserted while the tag is open: ${JSON.stringify(open.slice(0, 4).map(inserted))}`);
    const none = await listAt((l) => l.splice(11, 0, "    {% ▮ %}"));
    e.that(none[0] && label(none[0]) === "if", `with no block open the list starts at ${none[0] && label(none[0])}`);
    const loop = (await listAt((l) => l.splice(11, 0, "    {% for x in [1] %}", "    {% ▮ %}"))).map(label);
    e.that(loop.includes("else") && !loop.includes("elif"), `in a for: ${JSON.stringify(loop.slice(0, 6))}`);
    return e.done({ open: open.slice(0, 3).map(inserted), none: none.slice(0, 3).map(label), loop: loop.slice(0, 4) });
  });

  /** The panel beside an item is the hover card of the same thing, word for word. */
  const caseOf = (name) => COMPLETION_CASES.find((c) => c.name === name);
  const cardIsHover = (caseName, edit, trigger, itemLabel, hoverAt) =>
    step(`completion ${caseName}: the card of ${itemLabel} is its hover card`, async () => {
      const e = expectations();
      const uri = vscode.Uri.file(path.join(root(), CUSTOMER_ORDERS));
      const hover = hoverText(await vscode.commands.executeCommand("vscode.executeHoverProvider", uri, hoverAt));
      e.that(hover, `no hover at ${hoverAt.line + 1}:${hoverAt.character + 1}`);
      return withTyped(CUSTOMER_ORDERS, edit, async (ed, pos) => {
        const items = await completionItems(ed.document.uri, pos, trigger, 100);
        const item = items.find((i) => label(i) === itemLabel);
        e.that(item, `no item ${itemLabel}`);
        const card = item && (typeof item.documentation === "string" ? item.documentation : item.documentation?.value);
        if (item) e.that(card === hover, `card ${JSON.stringify(card)}, hover ${JSON.stringify(hover)}`);
        return e.done({ card });
      });
    });
  // sat_order in `ref('sat_order')` of line 15; links.hub_customer_hkey of line 34.
  await cardIsHover("from", caseOf("from").edit, undefined, "sat_order", new vscode.Position(14, 28));
  await cardIsHover("column-of-input", caseOf("column-of-input").edit, ".", "hub_customer_hkey", new vscode.Position(33, 26));

  await step("completion select-item: distinct only directly after select", async () => {
    const e = expectations();
    const lines = await withTyped(CUSTOMER_ORDERS, caseOf("select-item").edit, async (ed, pos) => (await completionItems(ed.document.uri, pos)).map(itemLine));
    e.that(!lines.some((l) => l.startsWith("distinct |")), "distinct offered inside a select list");
    const afterSelect = await withTyped(CUSTOMER_ORDERS, (l) => (l[37] = "select ▮"), async (ed, pos) => (await completionItems(ed.document.uri, pos)).map(itemLine));
    const at = afterSelect.indexOf("distinct | keyword");
    e.that(at > 0 && afterSelect[at - 1].startsWith("cast |") && afterSelect[at + 1]?.startsWith("exists |"), `directly after select: ${JSON.stringify(afterSelect.slice(Math.max(0, at - 1), at + 2))}`);
    return e.done({ afterSelect: afterSelect.length });
  });

  await step("completion from in a scratch file: models insert their table names", async () => {
    const e = expectations();
    const golden = completionAfter("from", "The same position in a scratch file");
    const doc = await vscode.workspace.openTextDocument({ language: "sql", content: "select * from " });
    await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    try {
      await waitFor(() => (api.projects.analysed.version(doc.uri.toString()) ?? -1) >= doc.version, 5000, "the server to read the scratch file").catch(() => undefined);
      const lines = (await completionItems(doc.uri, new vscode.Position(0, 14), " ")).map(itemLine);
      e.that(lines.includes(golden), `no "${golden}" in ${JSON.stringify(lines.slice(0, 12))}`);
      return e.done({ found: lines.filter((l) => l.startsWith("sat_order")) });
    } finally {
      await vscode.commands.executeCommand("workbench.action.revertAndCloseActiveEditor");
    }
  });

  await step("completion: dbtS2.completion.modelsAsRef off inserts table names, without a restart", async () => {
    const e = expectations();
    const config = () => vscode.workspace.getConfiguration("dbtS2", vscode.workspace.workspaceFolders[0].uri);
    let restarted = false;
    const sub = api.projects.onDidChange((s) => {
      if (s && !s.status) restarted = true;
    });
    await config().update("completion.modelsAsRef", false, vscode.ConfigurationTarget.Workspace);
    try {
      await sleep(1000);
      const lines = await withTyped(CUSTOMER_ORDERS, caseOf("from").edit, async (ed, pos) => (await completionItems(ed.document.uri, pos)).map(itemLine));
      const satOrder = lines.find((l) => l.startsWith("sat_order |"));
      e.that(satOrder === completionAfter("from", "The same position in a scratch file"), `sat_order is "${satOrder}"`);
      e.that(!restarted, "the server was restarted");
      return e.done({ satOrder });
    } finally {
      sub.dispose();
      await config().update("completion.modelsAsRef", undefined, vscode.ConfigurationTarget.Workspace);
    }
  });

  const signatures = [
    { name: "signature-function", label: "date_format", edit: (l) => (l[44] = "    max(date_format(order_ts, ▮"), trigger: ",", sentence: "The second parameter is the active one", active: 1 },
    { name: "signature-function", label: "nullif", edit: (l) => (l[44] = "    max(nullif(▮"), trigger: "(", sentence: "parameters nobody named yet", active: 0 },
    { name: "signature-function", label: "coalesce", edit: (l) => (l[44] = "    max(coalesce(▮"), trigger: "(", sentence: "takes any number", active: 0 },
    { name: "signature-macro", label: "import_chunked", edit: (l) => (l[2] = "    {{ import_chunked('sat_order', ▮"), trigger: ",", sentence: "The second parameter is the active one", active: 1 },
  ];
  for (const sig of signatures) {
    await step(`completion ${sig.name} (${sig.label}): the signature and its active parameter`, async () => {
      const e = expectations();
      const expected = completionAfter(sig.name, sig.sentence);
      return withTyped(CUSTOMER_ORDERS, sig.edit, async (ed, pos) => {
        const help = await vscode.commands.executeCommand("vscode.executeSignatureHelpProvider", ed.document.uri, pos, sig.trigger);
        const shown = help?.signatures?.[help.activeSignature ?? 0];
        const text = shown ? [shown.label, plainMarkdown(shown.documentation)].filter(Boolean).join("\n") : undefined;
        e.that(text === expected, `signature ${JSON.stringify(text)}, expected ${JSON.stringify(expected)}`);
        const active = shown?.activeParameter ?? help?.activeParameter;
        e.that(active === sig.active, `active parameter ${active}`);
        return e.done({ text, active });
      });
    });
  }

  await step("completion with real keys: typing from and a space opens the list, Enter writes the ref", async () => {
    const e = expectations();
    const ed = await open(CUSTOMER_ORDERS);
    try {
      await ed.edit((b) => b.insert(new vscode.Position(19, 0), "recent as (\n    select * \n),\n"));
      const pos = new vscode.Position(20, "    select * ".length);
      ed.selection = new vscode.Selection(pos, pos);
      ed.revealRange(new vscode.Range(pos, pos), vscode.TextEditorRevealType.InCenter);
      await focusEditor();
      await cdp.keys("from ");
      const open = await e.wait(() => cdp.workbench("!!document.querySelector('.editor-widget.suggest-widget.visible')"), 3000, "the list to open after `from `");
      await sleep(600);
      const shotName = namedShot("completion-from.png");
      const shown = await cdp.workbench("[...document.querySelectorAll('.suggest-widget.visible .monaco-list-row')].map(r => r.innerText.replace(/\\s+/g, ' ').trim()).slice(0, 8)");
      await cdp.keys("sat_or");
      await sleep(500);
      await cdp.press("Enter", "Enter", 13);
      await sleep(500);
      const line = ed.document.lineAt(20).text;
      e.that(line === "    select * from {{ ref('sat_order') }}", `line 21 is "${line}"`);
      return e.done({ open: !!open, shown, line, shot: shotName });
    } finally {
      await vscode.commands.executeCommand("workbench.action.files.revert");
    }
  });
}

// ---- reading aids (scenario reading) -------------------------------------------------

const readingAfter = (name, sentence) => goldenAfter("reading.md", name, sentence);
/** `line:col-line:col` places in a golden, 1-based, end exclusive, from a 0-based range. */
const placeOfRange = (r) => `${r.start.line + 1}:${r.start.character + 1}-${r.end.line + 1}:${r.end.character + 1}`;
const FORMAT_BEFORE = "models/marts/format_before.sql";

/** The semantic tokens of a file as `place kind marks` lines, by line. */
async function semanticTokens(uri) {
  const legend = await vscode.commands.executeCommand("vscode.provideDocumentSemanticTokensLegend", uri);
  const tokens = await vscode.commands.executeCommand("vscode.provideDocumentSemanticTokens", uri);
  const byLine = new Map();
  if (!legend || !tokens) return byLine;
  let line = 0;
  let char = 0;
  const d = tokens.data;
  for (let i = 0; i < d.length; i += 5) {
    line += d[i];
    char = d[i] === 0 ? char + d[i + 1] : d[i + 1];
    const marks = legend.tokenModifiers.filter((_, bit) => d[i + 4] & (1 << bit));
    const text = [`${line + 1}:${char + 1}-${line + 1}:${char + 1 + d[i + 2]}`, legend.tokenTypes[d[i + 3]], ...marks].join(" ");
    byLine.set(line + 1, [...(byLine.get(line + 1) ?? []), text]);
  }
  return byLine;
}

/** The folds VS Code made from indentation alone, for "at least what the editor did alone". */
function indentationFolds(text) {
  const lines = text.split("\n");
  const indent = (l) => (l.trim() === "" ? -1 : l.length - l.trimStart().length);
  const folds = [];
  for (let i = 0; i < lines.length; i++) {
    if (indent(lines[i]) < 0) continue;
    let end = i;
    for (let j = i + 1; j < lines.length; j++) {
      if (indent(lines[j]) < 0) continue;
      if (indent(lines[j]) <= indent(lines[i])) break;
      end = j;
    }
    if (end > i) folds.push(`${i + 1}-${end + 1}`);
  }
  return folds;
}

/** Colour of the text at a 1-based line and column of the active editor, from the screen. */
const colourAt = (line, column) =>
  cdp.workbench(`(() => {
    const editor = document.querySelector('.editor-group-container.active .monaco-editor');
    if (!editor) return undefined;
    const top = (e) => parseFloat(e.parentElement.style.top || e.style.top || '0');
    const number = [...editor.querySelectorAll('.margin-view-overlays .line-numbers')].find(e => Number(e.innerText) === ${line});
    if (!number) return undefined;
    const row = [...editor.querySelectorAll('.view-lines .view-line')].find(v => parseFloat(v.style.top) === top(number));
    if (!row) return undefined;
    let at = 0;
    for (const span of row.querySelectorAll('span > span')) {
      const length = span.textContent.length;
      if (${column} - 1 < at + length) return getComputedStyle(span).color;
      at += length;
    }
    return undefined;
  })()`);

async function readingChecks() {
  await step("reading colours: the semantic tokens of reading.md", async () => {
    const e = expectations();
    const golden = fs.readFileSync(path.join(EDIT_GOLDENS, "reading.md"), "utf8").split("\n## colours\n")[1].split("\n## ")[0];
    // Each block of places, with the file named in the paragraph before it.
    const parts = golden.split("```\n");
    const checked = [];
    for (let i = 1; i < parts.length; i += 2) {
      const block = parts[i].trimEnd();
      if (!/^\d+:\d+-/.test(block)) continue;
      const file = /In `((?:models|macros)\/[^`]+)`/.exec(parts[i - 1])?.[1] ?? CUSTOMER_ORDERS;
      const uri = vscode.Uri.file(path.join(root(), file));
      await open(file);
      const tokens = await e.wait(async () => {
        const t = await semanticTokens(uri);
        return t.size > 0 ? t : undefined;
      }, 15000, `semantic tokens of ${file}`);
      if (!tokens) break;
      const expected = block.split("\n").map((l) => l.trim().split(/\s+/).join(" "));
      const lines = [...new Set(expected.map((l) => Number(l.split(":")[0])))];
      const got = lines.flatMap((n) => tokens.get(n) ?? []);
      e.that(JSON.stringify(got) === JSON.stringify(expected), `${file}: got ${JSON.stringify(got)}, expected ${JSON.stringify(expected)}`);
      checked.push(`${file} ${lines.join(",")}`);
    }
    return e.done({ checked });
  });

  await step("reading colours: Dark Modern and Light Modern, a CTE, a column and a function apart", async () => {
    const e = expectations();
    await open(CUSTOMER_ORDERS);
    await vscode.commands.executeCommand("workbench.action.closeSidebar");
    await vscode.commands.executeCommand("workbench.action.closePanel");
    editor().selection = new vscode.Selection(0, 0, 0, 0);
    editor().revealRange(new vscode.Range(0, 0, 0, 0), vscode.TextEditorRevealType.AtTop);
    const seen = {};
    try {
      for (const [theme, file] of [["Default Dark Modern", "reading-dark-modern.png"], ["Default Light Modern", "reading-light-modern.png"]]) {
        await vscode.workspace.getConfiguration("workbench").update("colorTheme", theme, vscode.ConfigurationTarget.Global);
        await sleep(2500);
        const colours = {
          cte: await colourAt(1, 6),
          column: await colourAt(22, 19),
          function: await colourAt(28, 9),
          modelInRef: await colourAt(2, 27),
          sqlString: await colourAt(11, 26),
        };
        seen[theme] = { colours, shot: namedShot(file) };
        e.that(new Set([colours.cte, colours.column, colours.function]).size === 3, `${theme}: ${JSON.stringify(colours)}`);
        e.that(colours.modelInRef && colours.modelInRef !== colours.sqlString, `${theme}: the model in ref( ) has the colour of a string`);
      }
    } finally {
      await vscode.workspace.getConfiguration("workbench").update("colorTheme", undefined, vscode.ConfigurationTarget.Global);
      await vscode.commands.executeCommand("workbench.view.explorer");
    }
    const semantic = vscode.workspace.getConfiguration("editor", { languageId: "jinja-sql" }).get("semanticHighlighting.enabled");
    e.that(semantic === true, `editor.semanticHighlighting.enabled for jinja-sql is ${semantic}`);
    return e.done(seen);
  });

  await step("reading folding: the golden folds, and every fold indentation gave", async () => {
    const e = expectations();
    const checked = {};
    for (const [file, sentence] of [[CUSTOMER_ORDERS, "`models/marts/customer_orders.sql`, in order"]]) {
      const uri = vscode.Uri.file(path.join(root(), file));
      await open(file);
      const folds = await e.wait(async () => {
        const f = await vscode.commands.executeCommand("vscode.executeFoldingRangeProvider", uri);
        return f?.length ? f : undefined;
      }, 15000, `folds of ${file}`);
      const got = (folds ?? []).map((f) => `${f.start + 1}-${f.end + 1}`);
      const expected = readingAfter("folding", sentence)[0].split("\n").map((l) => l.trim().split(/\s+/)[0]);
      e.that(JSON.stringify(got) === JSON.stringify(expected), `${file}: got ${JSON.stringify(got)}, expected ${JSON.stringify(expected)}`);
      if (file === CUSTOMER_ORDERS) {
        const lost = indentationFolds(fs.readFileSync(uri.fsPath, "utf8")).filter((f) => !got.includes(f));
        e.that(lost.length === 0, `folds indentation gave that are gone: ${JSON.stringify(lost)}`);
      }
      checked[file] = got;
    }
    return e.done(checked);
  });

  await step("reading folding while half typed: the folds above the open bracket stay, in the editor too", async () => {
    const e = expectations();
    // The `)` that closes `joined` (line 37) is not typed yet.
    return withTyped(CUSTOMER_ORDERS, (l) => (l[36] = "▮"), async (ed) => {
      await sleep(1500);
      const folds = ((await vscode.commands.executeCommand("vscode.executeFoldingRangeProvider", ed.document.uri)) ?? []).map((f) => `${f.start + 1}-${f.end + 1}`);
      for (const f of ["1-3", "5-7", "9-12", "14-15", "17-18"]) e.that(folds.includes(f), `fold ${f} is gone while half typed: ${JSON.stringify(folds)}`);
      await focusEditor();
      await vscode.commands.executeCommand("editor.foldAll");
      await sleep(800);
      const visible = ed.visibleRanges.map((r) => `${r.start.line + 1}-${r.end.line + 1}`);
      const shotName = namedShot("reading-folded-half-typed.png");
      await vscode.commands.executeCommand("editor.unfoldAll");
      e.that(visible.length > 1, `nothing folded in the editor: ${JSON.stringify(visible)}`);
      return e.done({ folds, visible, shot: shotName });
    });
  });

  await step("reading selection: Shift+Alt+Right grows by what the text means", async () => {
    const e = expectations();
    const ed = await open(CUSTOMER_ORDERS);
    const expected = readingAfter("selection", "each press gives")[0].split("\n").map((l) => l.trim().split(/\s+/)[0]);
    const pos = new vscode.Position(33, 30);
    const chain = (await vscode.commands.executeCommand("vscode.executeSelectionRangeProvider", ed.document.uri, [pos]))?.[0];
    const fromProvider = [];
    for (let r = chain; r; r = r.parent) fromProvider.push(placeOfRange(r.range));
    ed.selection = new vscode.Selection(pos, pos);
    await focusEditor();
    const pressed = [];
    for (let i = 0; i < expected.length; i++) {
      await cdp.press("ArrowRight", "ArrowRight", 39, ALT | SHIFT);
      await sleep(250);
      pressed.push(placeOfRange(ed.selection));
    }
    const shotName = namedShot("reading-selection.png");
    e.that(JSON.stringify(pressed) === JSON.stringify(expected), `presses gave ${JSON.stringify(pressed)}, expected ${JSON.stringify(expected)}`);
    ed.selection = new vscode.Selection(pos, pos);
    return e.done({ pressed, provider: fromProvider, shot: shotName });
  });

  await step("reading symbols: Go to Symbol in Workspace", async () => {
    const e = expectations();
    const queries = ["hub_cust", "chunk", "sat_c.seg"];
    const found = {};
    for (const query of queries) {
      const symbols = (await vscode.commands.executeCommand("vscode.executeWorkspaceSymbolProvider", query)) ?? [];
      const expected = readingAfter("symbols", `\`${query}\``)[0].split("\n").map((l) => l.trim().split(/\s+/));
      // `name  what  path[:line]`, what it is in the container name. VS Code sorts the answers itself: a set.
      const got = symbols.map((s) => {
        const where = path.relative(root(), s.location.uri.fsPath);
        const withLine = expected.find((x) => x[0] === s.name)?.[2]?.includes(":") ? `${where}:${s.location.range.start.line + 1}` : where;
        return [s.name, s.containerName, withLine];
      });
      const asSet = (rows) => JSON.stringify(rows.map((r) => r.join(" ")).sort());
      e.that(asSet(got) === asSet(expected), `${query}: got ${JSON.stringify(got)}, expected ${JSON.stringify(expected)}`);
      // What the user reads: the picker's rows, each with what it is in words.
      await vscode.commands.executeCommand("workbench.action.quickOpen", `#${query}`);
      const shown = await e.wait(async () => {
        const q = await quickPickShown();
        return q && q.rows.filter((r) => r.label).length >= expected.length ? q : undefined;
      }, 5000, `the picker's rows for ${query}`);
      const rows = (shown?.rows ?? []).map((r) => `${r.label} ${r.description}`);
      for (const [name, kind] of expected) e.that(rows.some((r) => r.startsWith(`${name} ${kind}`)), `${query}: no row "${name} ${kind} …" in ${JSON.stringify(rows)}`);
      const shot = query === "sat_c.seg" ? namedShot("reading-symbols.png") : undefined;
      await vscode.commands.executeCommand("workbench.action.closeQuickOpen");
      found[query] = { provider: got, picker: rows, shot };
    }
    return e.done(found);
  });

  await step("reading highlights: every place of the name under the cursor", async () => {
    const e = expectations();
    const ed = await open(CUSTOMER_ORDERS);
    const blocks = [readingAfter("highlights", "On `customers`, line 1")[0], readingAfter("highlights", "On `order_rank`, line 45")[0]];
    const kinds = ["text", "read", "write"];
    const got = {};
    for (const [i, pos] of [new vscode.Position(0, 7), new vscode.Position(44, 20)].entries()) {
      const marks = (await vscode.commands.executeCommand("vscode.executeDocumentHighlights", ed.document.uri, pos)) ?? [];
      const lines = marks
        .sort((a, b) => a.range.start.compareTo(b.range.start))
        .map((m) => `${placeOfRange(m.range)} ${kinds[m.kind ?? 0]}`);
      const expected = blocks[i].split("\n").map((l) => l.trim().split(/\s+/).join(" "));
      e.that(JSON.stringify(lines) === JSON.stringify(expected), `got ${JSON.stringify(lines)}, expected ${JSON.stringify(expected)}`);
      got[placeOfRange(new vscode.Range(pos, pos))] = lines;
    }
    return e.done(got);
  });

  await step("reading links: ref( ) and source( ) open what they name", async () => {
    const e = expectations();
    const blocks = [readingAfter("links", "`ref('hub_customer')` on line 2")[0], ...readingAfter("links", "two links")];
    const linksOf = async (file) => {
      const uri = vscode.Uri.file(path.join(root(), file));
      await open(file);
      const links = (await vscode.commands.executeCommand("vscode.executeLinkProvider", uri, 50)) ?? [];
      return links.map((l) => ({ place: placeOfRange(l.range), tooltip: l.tooltip, target: l.target && `${path.relative(root(), l.target.fsPath)}${l.target.fragment ? `#${l.target.fragment}` : ""}` }));
    };
    const model = await linksOf(CUSTOMER_ORDERS);
    const ref = model.find((l) => l.place === "2:27-2:39");
    e.that(ref?.tooltip === blocks[0], `the link of ref('hub_customer'): ${JSON.stringify(ref)}`);
    e.that(ref?.target?.startsWith("models/raw_vault/hub_customer.sql"), `it opens ${ref?.target}`);
    const hub = await linksOf("models/raw_vault/hub_customer.sql");
    for (const [place, block] of [["1:67-1:70", 1], ["1:74-1:86", 2]]) {
      const link = hub.find((l) => l.place === place);
      e.that(link?.tooltip === blocks[block], `the link at ${place}: ${JSON.stringify(link)}`);
      e.that(link?.target?.startsWith("models/sources.yml"), `it opens ${link?.target}`);
    }
    return e.done({ model: model.slice(0, 6), hub });
  });

  await step("reading hints: how many columns a star stands for, and the setting that hides them", async () => {
    const e = expectations();
    const blocks = [readingAfter("hints", "after `2:13`")[0], readingAfter("hints", "Its tooltip")[0]];
    const hintsOf = async (file) => {
      const uri = vscode.Uri.file(path.join(root(), file));
      const doc = await vscode.workspace.openTextDocument(uri);
      const hints = (await vscode.commands.executeCommand("vscode.executeInlayHintProvider", uri, new vscode.Range(0, 0, doc.lineCount, 0))) ?? [];
      const label = (h) => (typeof h.label === "string" ? h.label : h.label.map((p) => p.value).join(""));
      return hints.map((h) => ({ at: `${h.position.line + 1}:${h.position.character + 1}`, label: label(h).trim(), tooltip: plainMarkdown(h.tooltip) }));
    };
    await open(CUSTOMER_ORDERS);
    const hints = await e.wait(async () => {
      const h = await hintsOf(CUSTOMER_ORDERS);
      return h.length ? h : undefined;
    }, 15000, "the hints of customer_orders");
    const star = (hints ?? []).find((h) => h.at === "2:13");
    e.that(star?.label === blocks[0], `the hint after 2:13: ${JSON.stringify(star)}`);
    e.that(star?.tooltip === blocks[1], `its tooltip: ${JSON.stringify(star?.tooltip)}`);
    const counts = { 6: "5 columns", 10: "4 columns", 18: "2 columns" };
    for (const [line, label] of Object.entries(counts)) {
      e.that((hints ?? []).some((h) => h.at.startsWith(`${line}:`) && h.label === label), `line ${line}: ${JSON.stringify((hints ?? []).filter((h) => h.at.startsWith(`${line}:`)))}`);
    }
    e.that((await hintsOf("models/staging/stg_orders_stream.sql")).length === 0, "a hint in stg_orders_stream");
    await focusEditor();
    await sleep(800);
    const shotName = namedShot("reading-hints.png");
    const config = () => vscode.workspace.getConfiguration("dbtS2", vscode.workspace.workspaceFolders[0].uri);
    await config().update("inlayHints.starColumns", false, vscode.ConfigurationTarget.Workspace);
    try {
      await e.wait(async () => (await hintsOf(CUSTOMER_ORDERS)).length === 0, 5000, "the hints to go with the setting off");
    } finally {
      await config().update("inlayHints.starColumns", undefined, vscode.ConfigurationTarget.Workspace);
    }
    return e.done({ hints, shot: shotName });
  });

  await step("reading model graph: Show Call Hierarchy, read by and reads", async () => {
    const e = expectations();
    const blocks = [readingAfter("model graph", "The item for")[0], readingAfter("model graph", "Incoming")[0], readingAfter("model graph", "Outgoing")[0]];
    const rel = (uri) => path.relative(root(), uri.fsPath);
    const hubUri = vscode.Uri.file(path.join(root(), "models/raw_vault/hub_customer.sql"));
    const results = {};
    for (const [where, uri, pos] of [
      ["in hub_customer.sql", hubUri, new vscode.Position(0, 0)],
      ["on ref('hub_customer')", vscode.Uri.file(path.join(root(), CUSTOMER_ORDERS)), new vscode.Position(1, 28)],
    ]) {
      const items = (await vscode.commands.executeCommand("vscode.prepareCallHierarchy", uri, pos)) ?? [];
      const item = items[0];
      const itemLineText = item ? `${item.name} ${rel(item.uri)}` : undefined;
      e.that(itemLineText === blocks[0].split(/\s+/).join(" "), `${where}: item ${itemLineText}`);
      if (!item) continue;
      const incoming = ((await vscode.commands.executeCommand("vscode.provideIncomingCalls", item)) ?? []).map(
        (c) => `${c.from.name} ${rel(c.from.uri)}:${(c.fromRanges[0] ?? c.from.selectionRange).start.line + 1}`,
      );
      const outgoing = ((await vscode.commands.executeCommand("vscode.provideOutgoingCalls", item)) ?? []).map(
        (c) => `${c.to.name} ${rel(c.to.uri)}:${c.to.selectionRange.start.line + 1}`,
      );
      const oneSpaced = (block) => block.split("\n").map((l) => l.trim().split(/\s+/).join(" "));
      e.that(JSON.stringify(incoming) === JSON.stringify(oneSpaced(blocks[1])), `${where}: incoming ${JSON.stringify(incoming)}`);
      e.that(JSON.stringify(outgoing) === JSON.stringify(oneSpaced(blocks[2])), `${where}: outgoing ${JSON.stringify(outgoing)}`);
      results[where] = { item: itemLineText, incoming, outgoing };
    }
    await open("models/raw_vault/hub_customer.sql");
    await vscode.commands.executeCommand("references-view.showCallHierarchy").then(undefined, () => undefined);
    await sleep(1500);
    results.shot = namedShot("reading-call-hierarchy.png");
    return e.done(results);
  });
}

/**
 * A real project, read-only: speed of symbol search and of colours and hovers on its largest
 * model. Counts and times only; no name of the project reaches the results.
 */
async function corpusChecks() {
  const spread = (values) => {
    const sorted = [...values].sort((a, b) => a - b);
    const at = (p) => sorted[Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1)];
    return { count: sorted.length, p50: at(50), p95: at(95), max: sorted.at(-1) };
  };
  await step("corpus symbols: Go to Symbol in Workspace over the whole project", async () => {
    const e = expectations();
    const queries = ["a", "e", "_", "id", "hub", "sat", "link", "dim", "fct", "stg", "ts", "key", "hub_", "sat_", "a.b", "s.id", "x"];
    const times = [];
    const answers = [];
    for (let round = 0; round < 3; round++) {
      for (const query of queries) {
        const [found, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeWorkspaceSymbolProvider", query));
        times.push(ms);
        if (round === 0) answers.push((found ?? []).length);
      }
    }
    const took = spread(times);
    e.that(took.p95 <= 100, `symbol search p95 ${took.p95} ms`);
    return e.done({ ms: took, answers: spread(answers) });
  });
  await step("corpus colours and hovers: the largest model", async () => {
    const e = expectations();
    const models = [];
    const walk = (dir) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) walk(full);
        else if (entry.name.endsWith(".sql")) models.push({ full, bytes: fs.statSync(full).size });
      }
    };
    const modelsDir = path.join(root(), "models");
    check(fs.existsSync(modelsDir), `no models directory in ${root()}`);
    walk(modelsDir);
    models.sort((a, b) => b.bytes - a.bytes);
    check(models.length > 0, `no .sql models found under ${modelsDir}`);
    const largest = models[0];
    const doc = await vscode.workspace.openTextDocument(largest.full);
    await vscode.window.showTextDocument(doc, { preview: false });
    const tokens = await e.wait(async () => {
      const found = await vscode.commands.executeCommand("vscode.provideDocumentSemanticTokens", doc.uri);
      return found?.data?.length ? found : undefined;
    }, 60000, "the colours of the largest model");
    const colourTimes = [];
    for (let i = 0; i < 5; i++) {
      const [, ms] = await timed(() => vscode.commands.executeCommand("vscode.provideDocumentSemanticTokens", doc.uri));
      colourTimes.push(ms);
    }
    // After a change: the cache cannot answer.
    const ed = vscode.window.activeTextEditor;
    const changedTimes = [];
    for (let i = 0; i < 3; i++) {
      await ed.edit((b) => b.insert(new vscode.Position(doc.lineCount - 1, 0), " "));
      const [, ms] = await timed(() => vscode.commands.executeCommand("vscode.provideDocumentSemanticTokens", doc.uri));
      changedTimes.push(ms);
    }
    await vscode.commands.executeCommand("workbench.action.files.revert");
    const hoverTimes = [];
    let cards = 0;
    const lines = doc.lineCount;
    for (let i = 1; i <= 40; i++) {
      const line = Math.floor((i * lines) / 41);
      const text = doc.lineAt(line).text;
      const column = text.search(/[A-Za-z_]/);
      if (column < 0) continue;
      const [hovers, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeHoverProvider", doc.uri, new vscode.Position(line, column + 1)));
      hoverTimes.push(ms);
      if ((hovers ?? []).length) cards += 1;
    }
    const colours = spread(colourTimes);
    const changed = spread(changedTimes);
    e.that(changed.max <= 500, `colours after a change took ${changed.max} ms`);
    return e.done({
      model: { bytes: largest.bytes, lines, tokens: (tokens?.data?.length ?? 0) / 5 },
      coloursMs: colours,
      coloursAfterChangeMs: changed,
      hoverMs: spread(hoverTimes),
      hoversWithCard: cards,
    });
  });
}

/** The cards of hovers.md as the server's own session test places them, read in this VS Code. */
async function readingHoverChecks() {
  await step("reading hover: every card of hovers.md that names a place in lint_vault", async () => {
    const e = expectations();
    const session = fs.readFileSync(path.join(__dirname, "../../server/crates/s2-lsp/tests/hover_session.rs"), "utf8");
    const files = Object.fromEntries([...session.matchAll(/^const ([A-Z_]+): &str = "([^"]+)";/gm)].map((m) => [m[1], m[2]]));
    const body = session.slice(session.indexOf("fn golden_places()"));
    const places = [...body.slice(0, body.indexOf("\n}\n")).matchAll(/Place \{\s*sentence: "((?:[^"\\]|\\.)*)",\s*file: (\w+),\s*marker: "((?:[^"\\]|\\.)*)",\s*shift: (\d+),\s*\}/g)].map((m) => ({
      sentence: m[1].replace(/\\"/g, '"'),
      file: files[m[2]],
      marker: m[3].replace(/\\"/g, '"'),
      shift: Number(m[4]),
    }));
    // Cards of YAML files need the extension to send them to the server.
    const yamlSent = /PROJECT_YAML_TO_SERVER = true/.test(fs.readFileSync(path.join(__dirname, "../src/scratch.ts"), "utf8"));
    // Blocks fenced by four backticks, each with the text above it.
    const cards = [];
    let above = [];
    let block;
    for (const line of fs.readFileSync(path.join(EDIT_GOLDENS, "hovers.md"), "utf8").split("\n")) {
      if (line === "````") {
        if (block) {
          cards.push({ above: above.join("\n"), text: block.join("\n") });
          above = [];
          block = undefined;
        } else block = [];
      } else if (block) block.push(line);
      else above.push(line);
    }
    // As s2_cards::strip_link_targets: `[text](target)` keeps `[text]`, outside code blocks.
    const strip = (markdown) => {
      let code = false;
      return markdown
        .split("\n")
        .map((line) => {
          if (line.startsWith("```")) code = !code;
          return code || line.startsWith("```") ? line : line.replace(/(\\.)|\]\([^)]*\)/g, (all, escaped) => escaped ?? "]");
        })
        .join("\n")
        .trimEnd();
    };
    const checked = [];
    e.that(places.length >= 17, `places read from the session test: ${places.length}`);
    for (const place of places) {
      if (place.file.endsWith(".yml") && !yamlSent) continue;
      const golden = cards.filter((card) => card.above.includes(place.sentence));
      if (golden.length !== 1) {
        e.that(false, `${golden.length} blocks after "${place.sentence}"`);
        continue;
      }
      const ed = await open(place.file);
      const offset = ed.document.getText().indexOf(place.marker);
      const at = ed.document.positionAt(offset + place.shift);
      const hovers = await e.wait(async () => {
        const found = (await vscode.commands.executeCommand("vscode.executeHoverProvider", ed.document.uri, at)) ?? [];
        return found.length ? found : undefined;
      }, 10000, `a card at "${place.sentence}"`);
      const text = (hovers ?? []).flatMap((h) => h.contents).map((c) => (typeof c === "string" ? c : c.value)).join("\n");
      e.that(strip(text) === golden[0].text, `${place.sentence}: got ${JSON.stringify(strip(text))}, expected ${JSON.stringify(golden[0].text)}`);
      checked.push(place.sentence);
    }
    // One card as the user sees it.
    const ed = await open(CUSTOMER_ORDERS);
    const offset = ed.document.getText().indexOf("as total_amount") + 4;
    ed.selection = new vscode.Selection(ed.document.positionAt(offset), ed.document.positionAt(offset));
    await focusEditor();
    await vscode.commands.executeCommand("editor.action.showHover");
    await sleep(1500);
    const shot = namedShot("reading-hover-column.png");
    await vscode.commands.executeCommand("editor.action.hideHover").then(undefined, () => undefined);
    return e.done({ checked, yamlSent, shot });
  });
}

async function readingBeforeSqlFolds() {
  await step("reading folding of format/before.sql: config over two lines and an if block", async () => {
    const e = expectations();
    // Written only now: as a model it would change what the steps above count.
    const file = path.join(root(), FORMAT_BEFORE);
    fs.writeFileSync(file, fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/format/before.sql"), "utf8"));
    try {
      await open(FORMAT_BEFORE);
      const folds = await e.wait(async () => {
        const f = await vscode.commands.executeCommand("vscode.executeFoldingRangeProvider", vscode.Uri.file(file));
        return f?.length ? f : undefined;
      }, 15000, "folds of before.sql");
      const got = (folds ?? []).map((f) => `${f.start + 1}-${f.end + 1}`);
      const expected = readingAfter("folding", "`server/fixtures/edit/format/before.sql`")[0].split("\n").map((l) => l.trim().split(/\s+/)[0]);
      e.that(JSON.stringify(got) === JSON.stringify(expected), `got ${JSON.stringify(got)}, expected ${JSON.stringify(expected)}`);
      return e.done({ folds: got });
    } finally {
      await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
      fs.rmSync(file, { force: true });
    }
  });
}

// ---- format (scenario format: stand-ins for sqlfmt written by scripts/e2e.sh) --------

const formatAfter = (sentence) => goldenAfter("format.md", "Refused, with what the user reads", sentence);
const FORMAT_FILE = "models/marts/format_me.sql";
const FORMAT_DIR = path.join(__dirname, "../../server/fixtures/edit/format");
/** The stand-ins scripts/e2e.sh wrote beside the workspace. */
const standIn = (name) => path.join(root(), "..", "bin", name);

async function useSqlfmt(name) {
  await vscode.workspace.getConfiguration("dbtS2").update("format.sqlfmtPath", name ? standIn(name) : undefined, vscode.ConfigurationTarget.Global);
  await sleep(800);
}

/** format_me.sql as before.sql, in front, not dirty. */
async function freshFormatFile() {
  fs.writeFileSync(path.join(root(), FORMAT_FILE), fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"));
  const ed = await open(FORMAT_FILE);
  await vscode.commands.executeCommand("workbench.action.files.revert");
  await waitFor(() => ed.document.getText() === fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"), 3000, "format_me.sql as before.sql");
  return ed;
}

/** Format Document's key differs per platform (on Linux, Ctrl+Shift+I opens the developer tools here). */
const formatByHand = async () => {
  await focusEditor();
  void vscode.commands.executeCommand("editor.action.formatDocument");
};

/** A change of layout alone, so that a save has something to save. */
async function touch(ed) {
  const end = ed.document.lineAt(ed.document.lineCount - 1).range.end;
  await ed.edit((b) => b.insert(end, " "));
}

async function saveByKey(ed) {
  await focusEditor();
  const started = Date.now();
  await cdp.press("s", "KeyS", 83, CTRL);
  await waitFor(() => !ed.document.isDirty, 20000, "the save to end");
  return Date.now() - started;
}

async function formatChecks() {
  const after = fs.readFileSync(path.join(FORMAT_DIR, "after.sql"), "utf8");
  const anotherWord = formatAfter("result has another word")[0];
  const foundNone = formatAfter("was not found")[0];
  // By hand, then on save.
  const [tooSlowByHand, tooSlowOnSave] = formatAfter("did not finish");
  const file = path.join(root(), FORMAT_FILE);
  const note = () => api.projects.formatNote(vscode.Uri.file(file).toString());

  await step("format 1: Format Document writes sqlfmt's layout", async () => {
    const e = expectations();
    await useSqlfmt("sqlfmt-good");
    const ed = await freshFormatFile();
    await formatByHand();
    await e.wait(() => ed.document.getText() === after, 10000, "the text to equal after.sql");
    await sleep(500);
    const shotName = namedShot("format-1-by-hand.png");
    await clearNotifications();
    await formatByHand();
    await sleep(2000);
    const n = await notifications();
    e.that(ed.document.getText() === after && !n.some((m) => m.startsWith("Not formatted")), `formatted again: ${JSON.stringify(n)}`);
    await vscode.commands.executeCommand("workbench.action.files.revert");
    return e.done({ shot: shotName });
  });

  await step("format 2: format on save writes the same", async () => {
    const e = expectations();
    const ed = await freshFormatFile();
    await touch(ed);
    const ms = await saveByKey(ed);
    e.that(ed.document.getText() === after, "the text is not after.sql");
    e.that(fs.readFileSync(file, "utf8") === after, "the file on disk is not after.sql");
    const shotName = namedShot("format-2-on-save.png");
    return e.done({ saveMs: ms, shot: shotName });
  });

  await step("format 3: a result with another word is refused, by hand as a notification", async () => {
    const e = expectations();
    await useSqlfmt("sqlfmt-amont");
    const ed = await freshFormatFile();
    await clearNotifications();
    await formatByHand();
    const shown = await e.wait(async () => (await notifications()).find((m) => m.includes(anotherWord)), 10000, "the notification");
    e.that(ed.document.getText() === fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"), "the text changed");
    await vscode.commands.executeCommand("notifications.showList");
    await sleep(600);
    const shotName = namedShot("format-3-refused-by-hand.png");
    await vscode.commands.executeCommand("notifications.hideList");
    e.that(note() === undefined, "a note in the status bar after formatting by hand");
    return e.done({ shown, shot: shotName });
  });

  await step("format 4: refused on save, in the status bar only, until the file formats", async () => {
    const e = expectations();
    const ed = await freshFormatFile();
    await clearNotifications();
    await touch(ed);
    const typed = ed.document.getText();
    await saveByKey(ed);
    e.that(fs.readFileSync(file, "utf8") === typed, "the saved file is not the text as typed");
    await e.wait(() => note() === anotherWord, 3000, "the note in the status bar");
    const n = await notifications();
    e.that(!n.some((m) => m.includes("Not formatted")), `a notification on save: ${JSON.stringify(n)}`);
    // lint_vault already has a warning sign (missing environment variables): the note is checked in the tooltip.
    const status = await statusBarText();
    const line = await statusTooltipLine("Not formatted");
    const shotName = namedShot("format-4-refused-on-save.png");
    e.that(line?.trim() === anotherWord, `tooltip line "${line}"`);
    await cdp.hover(10, 10);
    await useSqlfmt("sqlfmt-good");
    await formatByHand();
    await e.wait(() => note() === undefined, 10000, "the note to go once the file formats");
    await vscode.commands.executeCommand("workbench.action.files.revert");
    return e.done({ line, status, shot: shotName });
  });

  await step("format 5: no sqlfmt at all says where it looked", async () => {
    const e = expectations();
    await useSqlfmt(undefined);
    const ed = await freshFormatFile();
    await clearNotifications();
    await formatByHand();
    const expected = foundNone;
    const shown = await e.wait(async () => (await notifications()).find((m) => m.includes(expected)), 10000, "the notification");
    e.that(ed.document.getText() === fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"), "the text changed");
    const shotName = namedShot("format-5-no-sqlfmt.png");
    return e.done({ shown, shot: shotName });
  });

  /** Saves by key and records, every half second, what VS Code shows while it waits. */
  async function watchedSave(ed, shotFile) {
    await focusEditor();
    const started = Date.now();
    await cdp.press("s", "KeyS", 83, CTRL);
    const seen = [];
    let shotName;
    while (ed.document.isDirty && Date.now() - started < 25000) {
      const toasts = await cdp.workbench("[...document.querySelectorAll('.notification-toast')].map(e => e.innerText.replace(/\\s+/g, ' ').trim())");
      const status = await cdp.workbench("[...document.querySelectorAll('.statusbar-item')].map(e => (e.innerText || '').trim()).filter(t => /Saving|Running/.test(t)).join(' | ')");
      const now = [status, ...(toasts ?? [])].filter(Boolean).join(" · ");
      if (seen.at(-1)?.split(": ").slice(1).join(": ") !== now) seen.push(`${Date.now() - started} ms: ${now}`);
      if (!shotName && Date.now() - started > 1500) shotName = namedShot(shotFile);
      await sleep(500);
    }
    return { ms: Date.now() - started, seen, shot: shotName };
  }

  await step("format 6: a sqlfmt that takes 2 s formats on save", async () => {
    const e = expectations();
    await useSqlfmt("sqlfmt-slow2");
    const ed = await freshFormatFile();
    await touch(ed);
    const saved = await watchedSave(ed, "format-6-slow-2s.png");
    e.that(!ed.document.isDirty, "the save did not end");
    e.that(ed.document.getText() === after, "the slow result was not written");
    await vscode.commands.executeCommand("workbench.action.files.revert");
    return e.done(saved);
  });

  await step("format 7: a sqlfmt that takes 12 s: on save the save goes through after 3 s, unformatted", async () => {
    const e = expectations();
    await useSqlfmt("sqlfmt-slow12");
    const ed = await freshFormatFile();
    const beforeSave = await clearNotifications();
    await touch(ed);
    const typed = ed.document.getText();
    const saved = await watchedSave(ed, "format-7-slow-on-save.png");
    saved.beforeSave = beforeSave;
    e.that(saved.ms < 4000, `the save took ${saved.ms} ms`);
    e.that(fs.readFileSync(file, "utf8") === typed, "the saved file is not the text as typed");
    await e.wait(() => note() === tooSlowOnSave, 3000, "the on-save sentence in the status bar");
    const n = await notifications();
    e.that(!n.some((m) => m.includes("Not formatted")), `a notification on save: ${JSON.stringify(n)}`);
    const line = await statusTooltipLine("Not formatted");
    const shotName = namedShot("format-7-slow-tooltip.png");
    e.that(line?.trim() === tooSlowOnSave, `tooltip line "${line}"`);
    await cdp.hover(10, 10);
    return e.done({ ...saved, line, tooltipShot: shotName });
  });

  await step("format 8: the same sqlfmt by hand gets 10 s, then a notification", async () => {
    const e = expectations();
    const ed = await freshFormatFile();
    await clearNotifications();
    const started = Date.now();
    await formatByHand();
    const shown = await e.wait(async () => (await notifications()).find((m) => m.includes(tooSlowByHand)), 16000, "the notification");
    const ms = Date.now() - started;
    e.that(ed.document.getText() === fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"), "the text changed");
    const shotName = namedShot("format-8-slow-by-hand.png");
    return e.done({ ms, shown, shot: shotName });
  });

  await step("format 9: the file is unchanged at the end", async () => {
    await useSqlfmt(undefined);
    fs.writeFileSync(file, fs.readFileSync(path.join(FORMAT_DIR, "before.sql"), "utf8"));
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    return { ok: true };
  });
}

// ---- rename and the other changes, on a copy of rename_vault ---------------------------

const FIXTURE = path.join(__dirname, "../../server/fixtures/rename_vault");
const HUB = "models/raw_vault/hub_customer.sql";
const ORDERS_RV = "models/marts/customer_orders.sql";
const LOST_RV = "models/marts/customer_orders_lost.sql";
const SAT_ORDER = "models/raw_vault/sat_order.sql";
const REF_COUNTRY = "models/raw_vault/ref_country.sql";
const COUNTRY_RANKED = "models/marts/country_ranked.sql";
const COUNTRY_NAMES = "models/marts/country_names.sql";
const STAR_YML = "models/marts/marts.yml";
const STAR_SECTION = "a column that a model passes on with `*`";

/** The fenced blocks of a section of changes.md. */
function changesGolden(section, index) {
  const text = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/goldens/changes.md"), "utf8");
  const part = text.split(`\n## ${section}\n`)[1].split("\n## ")[0];
  return part.split("```\n").filter((_, i) => i % 2 === 1).map((b) => b.trimEnd())[index];
}

const oneLine = (text) => text.split(/\s+/).filter(Boolean).join(" ");

/** `file line:column old → new` for each edit of a report. */
function goldenEdits(report) {
  const edits = [];
  let file = "";
  for (const line of report.split("\n")) {
    if (!line.startsWith(" ") && /\.(sql|yml)$/.test(line) && !line.includes(" → ")) {
      file = line;
      continue;
    }
    const m = /^  +(\d+):(\d+) +(\S+) → (.+?)(?:   +.*)?$/.exec(line);
    if (m) edits.push(`${file} ${m[1]}:${m[2]} ${m[3]} → ${m[4].trim()}`);
  }
  return edits;
}

/** The text edits of a workspace edit in the same form. */
async function describeEdits(edit) {
  const lines = [];
  for (const [uri, edits] of edit.entries()) {
    const doc = await vscode.workspace.openTextDocument(uri);
    const file = path.relative(root(), uri.fsPath);
    for (const e of edits) {
      if (!e.range) continue;
      lines.push(`${file} ${e.range.start.line + 1}:${e.range.start.character + 1} ${oneLine(doc.getText(e.range))} → ${oneLine(e.newText)}`);
    }
  }
  return lines;
}

/** Every .sql and .yml file of the project that differs from the fixture, or is missing. */
function differingFromFixture() {
  const differ = [];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(path.join(FIXTURE, dir), { withFileTypes: true })) {
      const relative = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(relative);
      else if (/\.(sql|yml)$/.test(entry.name)) {
        const here = path.join(root(), relative);
        if (!fs.existsSync(here) || fs.readFileSync(here, "utf8") !== fs.readFileSync(path.join(FIXTURE, relative), "utf8")) differ.push(relative);
      }
    }
  };
  walk("");
  return differ;
}

/** F2 at the cursor, the new name typed over the old, then Enter. */
async function renameByKeys(newName) {
  await focusEditor();
  await cdp.press("F2", "F2", 113);
  await sleep(1200);
  await cdp.type(newName);
  await sleep(300);
  await cdp.press("Enter", "Enter", 13);
}

const bodyText = () => cdp.workbench("document.body.innerText");

/** Clicks a button of the workbench by its text. */
const clickButton = (label) =>
  cdp.workbench(`(() => {
    const button = [...document.querySelectorAll('.monaco-button')].find(b => b.innerText.trim() === ${JSON.stringify(label)});
    if (!button) return false;
    button.click();
    return true;
  })()`);

/** Every changed document read again from its file. */
async function revertAll() {
  for (const doc of vscode.workspace.textDocuments.filter((d) => d.isDirty)) {
    await vscode.window.showTextDocument(doc, { preview: false });
    await vscode.commands.executeCommand("workbench.action.files.revert");
  }
}

/** Replaces `from` by `to` on a 1-based line of a file and saves it: a change by hand. */
async function changeByHand(file, line, from, to) {
  const ed = await open(file);
  const text = ed.document.lineAt(line - 1);
  check(text.text.includes(from), `line ${line} of ${file} is "${text.text}"`);
  await ed.edit((edit) => edit.replace(text.range, text.text.replace(from, to)));
  await ed.document.save();
}

/** A model file renamed as the explorer does, and the message the change leaves. */
async function renameModelFile(from, to) {
  if (api.changes) api.changes.lastMessage = undefined;
  await clearNotifications();
  const edit = new vscode.WorkspaceEdit();
  edit.renameFile(vscode.Uri.file(path.join(root(), from)), vscode.Uri.file(path.join(root(), to)));
  check(await vscode.workspace.applyEdit(edit), `${from} was not renamed`);
}

const allRead = () => waitFor(() => phase() === "ready", 60000, "the project read again");

async function renameChecks() {
  await step("rename 1: F2 on the hub key gives the golden's edits in the preview", async () => {
    const report = changesGolden("a column of a model", 0);
    const title = report.split("\n")[0];
    api.changes.lastMessage = undefined;
    await open(HUB);
    const pos = cursor(1, "hub_customer_hkey");
    const [edit, ms] = await timed(() => vscode.commands.executeCommand("vscode.executeDocumentRenameProvider", editor().document.uri, pos, "customer_hkey"));
    const found = (await describeEdits(edit)).filter((line) => !/ 0?\d+:\d+  → $/.test(line));
    // The editor's edit groups its changes by file, the places left to the user first.
    const expected = goldenEdits(report);
    check(JSON.stringify([...found].sort()) === JSON.stringify([...expected].sort()), `edits ${JSON.stringify(found)}`);
    await open(HUB);
    cursor(1, "hub_customer_hkey");
    await renameByKeys("customer_hkey");
    await waitFor(async () => (await bodyText())?.includes("Refactor Preview"), 20000, "the preview");
    await vscode.commands.executeCommand("refactorPreview.groupByType");
    const shown = await waitFor(async () => {
      const text = await bodyText();
      return text?.includes(title) && text.includes("Change by hand: models/marts/customers_with_orders.sql:3:5") ? text : undefined;
    }, 10000, "the report's first line and the place to change by hand in the preview");
    await sleep(800);
    const shotName = shot("rename 1 preview of the hub key");
    check(api.changes.lastMessage === undefined, "the message came before the change was made");
    check(await clickButton("Apply"), "no Apply button");
    const changed = await waitFor(() => (differingFromFixture().length === 12 ? differingFromFixture() : undefined), 10000, "12 files changed");
    const hub = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === path.join(root(), HUB));
    check(hub.lineAt(0).text.startsWith("select hub_customer_hkey as customer_hkey,"), `line 1: ${hub.lineAt(0).text}`);
    const message = await waitFor(() => api.changes.lastMessage, 10000, "the message after the change");
    check(message === "Renamed. 1 place to change by hand, 1 to look at.", `message "${message}"`);
    // VS Code saves the files of a refactoring; the place to change by hand keeps the rename
    // from being undone by another, so the fixture's files are put back.
    for (const file of changed) fs.copyFileSync(path.join(FIXTURE, file), path.join(root(), file));
    await revertAll();
    await allRead();
    check(differingFromFixture().length === 0, `differ: ${differingFromFixture()}`);
    return { edits: found.length, providerMs: ms, changed: changed.length, message, groupedByType: shown.includes(title), shot: shotName };
  });

  await step("rename 2: the light bulb offers Expand `*`", async () => {
    await open(ORDERS_RV);
    const pos = cursor(2, "*");
    const at = new vscode.Position(pos.line, pos.character - 1);
    // A request made while VS Code reloads a file the last step put back is cancelled.
    const ask = () =>
      vscode.commands.executeCommand("vscode.executeCodeActionProvider", editor().document.uri, new vscode.Range(at, at)).then(
        (actions) => actions,
        () => undefined,
      );
    const actions = await waitFor(ask, 10000, "the code actions at the star");
    const titles = actions.map((a) => a.title);
    check(titles.includes("Expand `*` to 3 columns"), `actions ${JSON.stringify(titles)}`);
    editor().selection = new vscode.Selection(at, at);
    await focusEditor();
    await vscode.commands.executeCommand("editor.action.quickFix");
    await sleep(1500);
    const menu = await bodyText();
    const shotName = shot("rename 2 light bulb expand star");
    await escape();
    check(menu.includes("Expand `*` to 3 columns"), "the light bulb menu does not offer it");
    return { titles, shot: shotName };
  });

  await step("rename 3: a CTE rename applies at once, and renaming back restores the file", async () => {
    const ed = await open(ORDERS_RV);
    cursor(1, "customers");
    await renameByKeys("hubs");
    await waitFor(() => ed.document.lineAt(0).text === "with hubs as (", 10000, "the CTE renamed in the editor");
    const count = (ed.document.getText().match(/\bhubs\b/g) ?? []).length;
    await sleep(500);
    const shotName = shot("rename 3 CTE renamed at once");
    check(count === 7, `${count} places say hubs`);
    check(!(await bodyText()).includes("Refactor Preview"), "no preview for a change inside one file");
    cursor(1, "hubs");
    await renameByKeys("customers");
    await waitFor(() => ed.document.lineAt(0).text === "with customers as (", 10000, "the CTE renamed back");
    await ed.document.save();
    check(differingFromFixture().length === 0, `differ: ${differingFromFixture()}`);
    return { count, shot: shotName };
  });

  await step("rename 4: a refusal shows its sentence in place", async () => {
    await open(LOST_RV);
    cursor(12, "sat_order");
    await focusEditor();
    await cdp.press("F2", "F2", 113);
    const expected = oneLine(changesGolden("refused", 2));
    const shown = await waitFor(
      async () => {
        const text = await cdp.workbench("[...document.querySelectorAll('.monaco-editor-overlaymessage')].map(e => e.innerText).join(' ')");
        return text && oneLine(text).includes(expected) ? oneLine(text) : undefined;
      },
      10000,
      "the refusal under the name",
    );
    const shotName = shot("rename 4 refusal in place");
    await escape();
    return { shown, shot: shotName };
  });

  await step("rename 5: a model file renamed updates its refs, says what is left, and Show goes there", async () => {
    await renameModelFile(SAT_ORDER, "models/raw_vault/sat_order_v2.sql");
    const orders = await vscode.workspace.openTextDocument(path.join(root(), ORDERS_RV));
    await waitFor(() => orders.getText().includes("ref('sat_order_v2')"), 20000, "the ref in customer_orders");
    const message = await waitFor(() => api.changes.lastMessage, 10000, "the message after the change");
    check(message === "Renamed. 1 place to change by hand.", `message "${message}"`);
    await sleep(800);
    const listed = await notifications();
    check(listed.some((n) => n.includes(message)), `notifications ${JSON.stringify(listed)}`);
    check(await clickNotificationButton("Show"), "no Show button");
    const pick = await waitFor(async () => {
      const q = await quickPickShown();
      return q?.rows.length ? q : undefined;
    }, 10000, "the places");
    await sleep(500);
    const shotName = shot("rename 5 places of the model rename");
    check(pick.rows[0].label === "models/marts/customer_orders_lost.sql:9:1", `places ${JSON.stringify(pick.rows)}`);
    await pickQuick("models/marts/customer_orders_lost.sql:9:1");
    await waitFor(() => where()?.file === LOST_RV && where().line === 9, 10000, "the editor at the place");
    await vscode.commands.executeCommand("workbench.action.files.saveAll");
    await changeByHand(LOST_RV, 9, "'sat_order'", "'sat_order_v2'");
    await allRead();
    return { message, places: pick.rows, shot: shotName };
  });

  await step("rename 6: the model file renamed back restores the files byte for byte", async () => {
    await sleep(2000);
    await renameModelFile("models/raw_vault/sat_order_v2.sql", SAT_ORDER);
    const orders = await vscode.workspace.openTextDocument(path.join(root(), ORDERS_RV));
    await waitFor(() => orders.getText().includes("ref('sat_order')"), 20000, "the ref back in customer_orders");
    await vscode.commands.executeCommand("workbench.action.files.saveAll");
    await changeByHand(LOST_RV, 9, "'sat_order_v2'", "'sat_order'");
    await allRead();
    const differ = differingFromFixture();
    check(differ.length === 0, `differ from the fixture: ${differ}`);
    return { differ };
  });

  await step("rename 7: a model that ends with select * from final writes its star out, the YAML and the readers follow; the name that as writes in a CTE begins there", async () => {
    // country_names is `with final as (select * from ref_country) select * from final`, with a
    // contract and a constraint in marts.yml; country_ranked reads `label` in its order by.
    const report = changesGolden(STAR_SECTION, 0);
    await open(STAR_YML);
    const pos = cursor(37, "country_name");
    const [edit] = await timed(() => vscode.commands.executeCommand("vscode.executeDocumentRenameProvider", editor().document.uri, pos, "title"));
    const found = (await describeEdits(edit)).filter((line) => !/ 0?\d+:\d+  → $/.test(line));
    const expected = goldenEdits(report);
    check(JSON.stringify([...found].sort()) === JSON.stringify([...expected].sort()), `edits ${JSON.stringify(found)} against ${JSON.stringify(expected)}`);
    check(found.some((line) => line.startsWith(`${STAR_YML} 37:15 country_name → title`)), `the entry of country_names in YAML: ${JSON.stringify(found)}`);
    check(found.some((line) => line.startsWith(`${COUNTRY_NAMES} 4:7 * → country_code, country_name as title`)), `the star of country_names is written out: ${JSON.stringify(found)}`);
    check(!found.some((line) => line.startsWith(REF_COUNTRY)), "ref_country, which country_names reads, gets no edit");

    // F2 on the name that `as` writes in the CTE: the new name begins there, and the order by that
    // reads it follows.
    const ranked = changesGolden(STAR_SECTION, 2);
    const ed = await open(COUNTRY_RANKED);
    const labelAt = cursor(2, "label");
    const [rankedEdit] = await timed(() => vscode.commands.executeCommand("vscode.executeDocumentRenameProvider", ed.document.uri, labelAt, "caption"));
    const rankedFound = await describeEdits(rankedEdit);
    check(JSON.stringify(rankedFound) === JSON.stringify(goldenEdits(ranked)), `edits ${JSON.stringify(rankedFound)}`);
    await renameByKeys("caption");
    await waitFor(() => ed.document.lineAt(5).text === "order by caption", 15000, "the order by renamed with the CTE's column");
    check(ed.document.lineAt(1).text.endsWith("as caption"), `line 2: ${ed.document.lineAt(1).text}`);
    check(!(await bodyText()).includes("Refactor Preview"), "no preview for a change inside one file");
    const shotName = shot("rename 7 star model column and order by");
    // The file is saved and read again before the name goes back.
    await ed.document.save();
    await sleep(800);
    await allRead();
    cursor(2, "caption");
    await renameByKeys("label");
    await waitFor(() => ed.document.lineAt(5).text === "order by label", 15000, "the order by renamed back");
    await ed.document.save();
    check(differingFromFixture().length === 0, `differ: ${differingFromFixture()}`);
    return { edits: found.length, rankedEdits: rankedFound.length, shot: shotName };
  });
}

// ---- running dbt (running.md) --------------------------------------------------------

function runningGolden(section, index) {
  const text = fs.readFileSync(path.join(EDIT_GOLDENS, "running.md"), "utf8");
  const part = text.split(`\n## ${section}\n`)[1].split("\n## ")[0];
  return part
    .split("```\n")
    .filter((_, i) => i % 2 === 1)
    .map((block) => block.trimEnd())[index];
}

const AFTER_BROKEN = "models/marts/after_broken.sql";
const BROKEN_ORDERS = "models/marts/broken_orders.sql";
const STG_ORDERS = "models/staging/stg_orders.sql";
const STG_ORDERS_YML = "models/staging/stg_orders.yml";
const SLOW_TABLE = "models/marts/slow_table.sql";
const CLOCK = "\\d\\d:\\d\\d";
const fileUri = (file) => vscode.Uri.file(path.join(root(), file));
const dbtProblems = (file) =>
  vscode.languages
    .getDiagnostics(fileUri(file))
    .filter((d) => d.source === "dbt")
    .map(problemKey)
    .sort();

/** Of an open file: VS Code asks for the lenses of open documents only. */
async function lensTitles(file) {
  await vscode.workspace.openTextDocument(fileUri(file));
  const lenses = await vscode.commands.executeCommand("vscode.executeCodeLensProvider", fileUri(file)).then(
    (found) => found,
    (error) => {
      throw new Error(`the lenses of ${file}: ${error.message}`);
    },
  );
  return (lenses ?? []).map((lens) => lens.command?.title ?? "");
}

async function setBuildArgs(args) {
  await vscode.workspace.getConfiguration("dbtS2").update("dbt.buildArgs", args, vscode.ConfigurationTarget.Workspace);
}

/** Runs a dbt command on the file and waits for the server to have read the run's end. */
async function runDbt(command, file, during) {
  const ended = new Promise((resolve) => {
    const subscription = api.runs.onDidEndRun((result) => {
      subscription.dispose();
      resolve(result);
    });
  });
  await open(file);
  const started = Date.now();
  await vscode.commands.executeCommand(command, fileUri(file));
  if (during) await during();
  const result = await Promise.race([ended, sleep(240000).then(() => undefined)]);
  check(result, `${command} did not end within 240 s`);
  return { result, ms: Date.now() - started };
}

async function runningChecks() {
  await step("running 1: Build with Upstream on after_broken fails on broken_orders, with the problem and the lenses", async () => {
    // The unique test of stg_orders fails on the fixture's data and would skip broken_orders.
    await setBuildArgs(["--exclude-resource-type", "test"]);
    await clearNotifications();
    const { result, ms } = await runDbt("dbtS2.buildWithUpstream", AFTER_BROKEN).catch((error) => {
      throw new Error(`the run: ${error.message}`);
    });
    const message = runningGolden("when a run ends", 0).replace("dbt run:", "dbt build:");
    check(result.message === message, `message "${result.message}"`);
    check(result.showRuns === true, "no Show Runs button");
    const expected = `1:18-1:32 error build-failed ${runningGolden("problems", 0).replace("dbt run ", "dbt build ")}`;
    const problems = dbtProblems(BROKEN_ORDERS);
    check(JSON.stringify(problems) === JSON.stringify([expected]), `problems ${JSON.stringify(problems)}`);
    const broken = await lensTitles(BROKEN_ORDERS);
    const after = await lensTitles(AFTER_BROKEN);
    const staging = await lensTitles(STG_ORDERS);
    check(broken[0] === "Build" && new RegExp(`^failed( after [\\d.]+ s)? · ${CLOCK}$`).test(broken[1]), `broken_orders lenses ${JSON.stringify(broken)}`);
    check(new RegExp(`^skipped: broken_orders failed · ${CLOCK}$`).test(after[1]), `after_broken lenses ${JSON.stringify(after)}`);
    check(new RegExp(`^built in .+ · ${CLOCK}$`).test(staging[1]), `stg_orders lenses ${JSON.stringify(staging)}`);
    await open(BROKEN_ORDERS);
    await sleep(800);
    const listed = await notifications();
    check(listed.some((n) => n.includes(message)), `notifications ${JSON.stringify(listed)}`);
    return { ms, message: result.message, problems, lenses: { broken, after, staging }, shot: shot("running 1 broken_orders failed") };
  });

  await step("running 2: Test Model on stg_orders gives the two test problems", async () => {
    await setBuildArgs(undefined);
    const { result, ms } = await runDbt("dbtS2.testModel", STG_ORDERS);
    check(result.message === "dbt test: 1 test failed, 1 warned. See Problems.", `message "${result.message}"`);
    const [failed, warned] = runningGolden("problems", 2).split("\n");
    const expected = [`16:13-16:19 error test-failed ${failed}`, `9:13-9:28 warning test-failed ${warned}`].sort();
    const problems = dbtProblems(STG_ORDERS_YML);
    check(JSON.stringify(problems) === JSON.stringify(expected), `problems ${JSON.stringify(problems)}`);
    const lenses = await lensTitles(STG_ORDERS);
    const tested = runningGolden("on the model", 3).split(" · ")[0];
    check(new RegExp(`^${tested} · ${CLOCK}$`).test(lenses[1]), `stg_orders lenses ${JSON.stringify(lenses)}`);
    await open(STG_ORDERS_YML);
    await sleep(800);
    return { ms, message: result.message, problems, lenses, shot: shot("running 2 test problems in the YAML") };
  });

  await step("running 3: Ctrl+C in the task's terminal stops dbt during slow_table", async () => {
    const stop = async () => {
      const terminal = await waitFor(() => vscode.window.terminals.find((t) => t.name.includes("slow_table")), 20000, "the task's terminal");
      await sleep(4000);
      terminal.show();
      terminal.sendText("\u0003", false);
    };
    const { result, ms } = await runDbt("dbtS2.buildModel", SLOW_TABLE, stop);
    check(/^dbt build was stopped after .+ s\. No model finished\.$/.test(result.message ?? ""), `message "${result.message}"`);
    check(ms < 14000, `dbt ran for ${ms} ms, not stopped before the statement's 15 s`);
    await sleep(800);
    return { ms, message: result.message, shot: shot("running 3 stopped in its terminal") };
  });

  await step("running 4: Show Runs lists the three runs, newest first", async () => {
    const rows = await api.runs.listRuns(server());
    const labels = rows.map((row) => row.label);
    const expected = ["Build Model slow_table", "Test Model stg_orders", "Build with Upstream after_broken"];
    check(JSON.stringify(labels) === JSON.stringify(expected), `labels ${JSON.stringify(labels)}`);
    const shapes = [
      new RegExp(`^stopped after .+ s · ${CLOCK}$`),
      new RegExp(`^1 of 3 tests passed, 1 failed, 1 warned · ${CLOCK}$`),
      new RegExp(`^1 failed, 1 skipped · ${CLOCK}$`),
    ];
    rows.forEach((row, i) => check(shapes[i].test(row.description), `row ${i + 1}: "${row.description}"`));
    // The kept line is the command and its selection, without settings or build arguments.
    check(rows[2].detail === "dbt build --select +after_broken", `detail "${rows[2].detail}"`);
    void vscode.commands.executeCommand("dbtS2.showRuns");
    const pick = await waitFor(async () => {
      const q = await quickPickShown();
      return q?.rows.length === 3 ? q : undefined;
    }, 10000, "the list of runs");
    await sleep(500);
    const shotName = shot("running 4 show runs");
    await escape();
    return { rows: pick.rows, shot: shotName };
  });

  await step("running 5: a target in the workspace's build arguments is asked about once", async () => {
    // A dialog with a message and no detail has no .dialog-message-text: the message is in .dialog-message-detail.
    const readDialog = () =>
      cdp.workbench("(() => { const d = document.querySelector('.monaco-dialog-box'); return d ? { message: d.querySelector('.dialog-message-container')?.innerText ?? '', buttons: [...d.querySelectorAll('.dialog-buttons .monaco-button')].map(b => b.innerText.trim()) } : undefined; })()");
    const clickDialog = (label) =>
      cdp.workbench(`(() => { const b = [...document.querySelectorAll('.monaco-dialog-box .dialog-buttons .monaco-button')].find(b => b.innerText.trim() === ${JSON.stringify(label)}); if (!b) return false; b.click(); return true; })()`);
    const [message, buttonLine] = runningGolden("the command line", 3).replaceAll("prod", "default").split("\n");
    const button = buttonLine.replace(/^button: /, "");
    const tested = "dbt test: 1 test failed, 1 warned. See Problems.";
    await setBuildArgs(["--target", "default"]);
    const runsBefore = (await api.runs.listRuns(server())).length;
    const tasksBefore = vscode.tasks.taskExecutions.length;
    await open(STG_ORDERS);

    // Declined: nothing runs.
    const declined = vscode.commands.executeCommand("dbtS2.testModel", fileUri(STG_ORDERS));
    const asked = await waitFor(readDialog, 10000, "the question about the target");
    const shotName = shot("running 5 the target question");
    check(oneSpace(asked.message) === message, `the question reads "${asked.message}"`);
    check(asked.buttons.includes(button) && asked.buttons.includes("Cancel"), `buttons ${JSON.stringify(asked.buttons)}`);
    check(await clickDialog("Cancel"), "could not click Cancel");
    await declined;
    await sleep(1500);
    check(vscode.tasks.taskExecutions.length === tasksBefore, "a task runs although the question was declined");
    check((await api.runs.listRuns(server())).length === runsBefore, "a run was kept although the question was declined");

    // Accepted: dbt runs with the target.
    const ended = new Promise((resolve) => {
      const subscription = api.runs.onDidEndRun((result) => {
        subscription.dispose();
        resolve(result);
      });
    });
    const accepted = vscode.commands.executeCommand("dbtS2.testModel", fileUri(STG_ORDERS));
    await waitFor(readDialog, 10000, "the question, asked again after a no");
    check(await clickDialog(button), `could not click ${button}`);
    await accepted;
    const first = await Promise.race([ended, sleep(240000).then(() => undefined)]);
    check(first?.message === tested, `after yes: "${first?.message}"`);

    // The same target again: no question.
    const second = runDbt("dbtS2.testModel", STG_ORDERS);
    const askedAgain = await waitFor(readDialog, 4000, "no question").then(() => true, () => false);
    check(!askedAgain, "the question was asked a second time for the same target");
    check((await second).result.message === tested, "the run after the remembered yes");
    await setBuildArgs(undefined);
    return { question: asked.message, buttons: asked.buttons, shot: shotName };
  });
}

// ---- download: the thin package, installed, fetching its server from a release folder -------

/** The lines of the HTTP server's log (e2e/serve.mjs): "<ms> <method> <path> <status>". */
function requestLog() {
  try {
    return fs.readFileSync(path.join(OUT, "requests.log"), "utf8").split("\n").filter(Boolean);
  } catch {
    return [];
  }
}

/** Each change of dbt S2's status bar text, sampled until stopped. */
function watchStatusBar() {
  const seen = [];
  let stopped = false;
  const watcher = { seen, held: false };
  const loop = (async () => {
    while (!stopped) {
      const text = watcher.held ? "" : await statusBarText().catch(() => "");
      if (text && seen[seen.length - 1] !== text) seen.push(text);
      await sleep(50);
    }
  })();
  return Object.assign(watcher, {
    /** Reading the window opens a session, which closes an open tooltip: a step that needs one holds the sampling. */
    hold: async (held) => {
      watcher.held = held;
      await sleep(200);
    },
    stop: async () => {
      stopped = true;
      await loop;
    },
  });
}

async function downloadChecks() {
  const goodBase = process.env.E2E_DOWNLOAD_BASE;
  const damagedBase = process.env.E2E_DOWNLOAD_DAMAGED_BASE;
  check(goodBase && damagedBase, "E2E_DOWNLOAD_BASE and E2E_DOWNLOAD_DAMAGED_BASE are not set");
  const storage = path.join(process.env.E2E_STATE, "user-data", "User", "globalStorage", "jimvekemans.dbt-s2");
  const watcher = watchStatusBar();
  let version;
  let asset;
  let managedServer;

  await step("the thin package is what is installed", async () => {
    const ext = vscode.extensions.getExtension("jimvekemans.dbt-s2");
    check(ext, "the extension is not installed");
    check(ext.extensionPath.startsWith(path.join(process.env.E2E_STATE, "extensions") + path.sep), `it runs from ${ext.extensionPath}, not from the profile's extensions folder`);
    version = ext.packageJSON.version;
    const files = fs.readdirSync(ext.extensionPath);
    check(!files.includes("server"), `the package carries a server folder: ${files.join(", ")}`);
    const manifest = JSON.parse(fs.readFileSync(path.join(ext.extensionPath, "binaries.json"), "utf8"));
    check(manifest.version === version, `binaries.json is for ${manifest.version}, the extension is ${version}`);
    asset = manifest.targets["linux-x64"].server;
    managedServer = path.join(storage, "runtime", `v${version}`, "bin", "dbt-s2");
    check(vscode.workspace.getConfiguration("dbtS2").get("server.downloadBaseUrl") === damagedBase, "the profile does not point at the damaged copy");
    api = ext.isActive ? ext.exports : await ext.activate();
    check(api?.projects, "the extension exports no API");
    return { version, files, serverGz: asset.file, base: damagedBase, shot: shot("installed") };
  });
  if (!api) return;

  await step("a damaged server is refused, and nothing is kept", async () => {
    await waitFor(() => server(), 20000, "a project");
    const refused = await waitFor(() => server().state.kind === "missing" && server().state, 90000, "the server to be refused");
    await sleep(500);
    const status = await statusBarText();
    const sentence = `${asset.file} arrived damaged: its checksum does not match`;
    await watcher.hold(true);
    const tooltip = await statusTooltipLine("dbt S2 could not download its server");
    const shotName = shot("damaged server refused");
    await watcher.hold(false);
    check(tooltip?.includes(sentence), `the tooltip says ${JSON.stringify(tooltip)}`);
    check(refused.problem.includes(sentence), `the problem is ${JSON.stringify(refused.problem)}`);
    check(refused.problem.startsWith("dbt S2 could not download its server: "), `the problem is ${JSON.stringify(refused.problem)}`);
    check(/server not found/.test(status), `the status bar says ${JSON.stringify(status)}`);
    const bin = path.dirname(managedServer);
    const left = fs.existsSync(bin) ? fs.readdirSync(bin) : [];
    check(left.length === 0, `the refused download left ${left.join(", ")} in ${bin}`);
    const asked = requestLog().filter((line) => line.endsWith(`/damaged/v${version}/${asset.file} 200`));
    check(asked.length >= 1, `the damaged copy was never asked for: ${JSON.stringify(requestLog())}`);
    return { problem: refused.problem, status, tooltip, requests: requestLog(), shot: shotName };
  });

  const mark = watcher.seen.length;
  await step("the right copy: the status bar passes downloading server and reaches ready", async () => {
    const changedAt = Date.now();
    await vscode.workspace.getConfiguration("dbtS2").update("server.downloadBaseUrl", goodBase, vscode.ConfigurationTarget.Global);
    const downloading = await waitFor(() => watcher.seen.slice(mark).find((text) => /downloading server/.test(text)), 30000, "the status bar to say downloading server");
    const shotDownloading = shot("downloading server");
    await waitFor(() => phase() === "ready", 180000, "ready after the download");
    facts.downloadToReadyMs = Date.now() - changedAt;
    await sleep(1000);
    await watcher.stop();
    const sequence = watcher.seen.slice(mark);
    const last = sequence[sequence.length - 1];
    check(/models/.test(last), `the status bar ends as ${JSON.stringify(last)}`);
    const shotReady = shot("ready after the download");
    facts.models = server().status.models;
    facts.statusBar = last;
    check(facts.models > 0, "the project has no models");
    return { downloading, sequence, models: facts.models, downloadToReadyMs: facts.downloadToReadyMs, shotDownloading, shot: shotReady };
  });

  await step("the server is a file of the extension's storage, whole and executable", async () => {
    const bin = path.dirname(managedServer);
    check(server().serverPath === managedServer, `the server runs from ${server().serverPath}, not ${managedServer}`);
    check(managedServer.endsWith(path.join("runtime", `v${version}`, "bin", "dbt-s2")), managedServer);
    const stat = fs.statSync(managedServer);
    check(stat.isFile() && (stat.mode & 0o777) === 0o755, `${managedServer} has mode ${(stat.mode & 0o777).toString(8)}`);
    check(stat.size === asset.size, `${stat.size} bytes, not ${asset.size}`);
    const digest = require("node:crypto").createHash("sha256").update(fs.readFileSync(managedServer)).digest("hex");
    check(digest === asset.sha256, `its sha256 is ${digest}, not ${asset.sha256}`);
    check(fs.readdirSync(bin).join() === "dbt-s2", `${bin} holds ${fs.readdirSync(bin).join(", ")}`);
    const lib = path.join(storage, "runtime", `v${version}`, "lib");
    check(!fs.existsSync(lib), "the driver was downloaded before anyone went live");
    const log = requestLog();
    check(!log.some((line) => /libadbc_driver/.test(line)), `the driver was asked for: ${JSON.stringify(log)}`);
    const running = execSync(`pgrep -f '${managedServer} ls[p]' | wc -l`).toString().trim();
    check(Number(running) >= 1, "no process runs the downloaded server");
    return { path: managedServer, mode: "0755", size: stat.size, sha256: digest, requests: log };
  });

  await step("a restart uses the file and downloads nothing", async () => {
    const asks = () => requestLog().filter((line) => line.includes(`/v${version}/${asset.file} `)).length;
    const before = asks();
    await api.projects.restart(server());
    await waitFor(() => phase() === "ready", 120000, "ready after the restart");
    check(asks() === before, `the server was asked for again: ${JSON.stringify(requestLog())}`);
    return { requestsForTheServer: before, status: await statusBarText(), shot: shot("restarted") };
  });
  await watcher.stop();
}

// ---- entry ---------------------------------------------------------------------------


// ---- the house style: Refactor File, the lens, the findings, dbt_s2.yml ----------------

const STYLE_VAULT = path.join(__dirname, "../../server/fixtures/style_vault");

/** The fenced blocks of one section of the style goldens. */
/** The report of `customer_orders.sql` in an editor that has not read the warehouse's conversion level: the cast is left, with the sentence to go live once. */
function reportWithoutConversionLevel() {
  const goLiveOnce =
    "whether `cast(… as date)` and `… :> date` are the same thing depends on how the warehouse converts a value that is no date, and dbt S2 has not read that from the warehouse yet: go live once";
  return styleGolden("report", 0).replace(/^(  line 21   cast-function     ).*$/m, `$1${goLiveOnce}`);
}

function styleGolden(section, index) {
  const text = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/goldens/style.md"), "utf8");
  const part = text.split(`\n## ${section}\n`)[1].split("\n## ")[0];
  return part.split("```\n").filter((_, i) => i % 2 === 1).map((block) => block.trimEnd())[index];
}

/** Clicks the lens of the editor that has this text, with the mouse; false when none is there. */
async function clickLens(title) {
  const point = await cdp.workbench(`(() => {
    const lens = [...document.querySelectorAll('.codelens-decoration a')].find(a => a.innerText.trim() === ${JSON.stringify(title)});
    if (!lens) return null;
    const box = lens.getBoundingClientRect();
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  })()`);
  if (!point) return false;
  await cdp.click(point.x, point.y);
  return true;
}

/** Clicks the row of a file in the Refactor Preview, which opens the file before and after. */
async function clickPreviewFile(name) {
  const point = await cdp.workbench(`(() => {
    const row = [...document.querySelectorAll('.monaco-list-row')]
      .find(r => r.innerText.includes(${JSON.stringify(name)}) && r.innerText.includes('models/marts'));
    const label = row && row.querySelector('.monaco-icon-label');
    if (!label) return null;
    const box = label.getBoundingClientRect();
    return { x: box.x + Math.min(box.width / 2, 60), y: box.y + box.height / 2 };
  })()`);
  if (!point) return false;
  await cdp.click(point.x, point.y);
  return true;
}

async function styleChecks() {
  const MODEL = "models/marts/customer_orders.sql";
  const CHECKS = "models/marts/order_checks.sql";
  const original = fs.readFileSync(path.join(STYLE_VAULT, MODEL), "utf8");
  const after = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/style/customer_orders.after.sql"), "utf8");
  const styleProblems = (file) =>
    vscode.languages.getDiagnostics(fileUri(file)).filter((d) => d.source === "dbt S2");

  await step("style 1: a model with something to change has the lens `House style · 18 changes`", async () => {
    await open(MODEL);
    const titles = await waitFor(async () => {
      const found = await lensTitles(MODEL);
      return found.includes(styleGolden("lens", 0)) ? found : undefined;
    }, 60000, "the style lens");
    const hints = await waitFor(() => (styleProblems(MODEL).length === 19 ? styleProblems(MODEL) : undefined), 30000, "18 hints and one place to decide");
    await sleep(800);
    const shotName = shot("style 1 the lens above customer_orders");
    check(hints.filter((d) => d.severity === vscode.DiagnosticSeverity.Hint).length === 18, "18 findings of the model are hints");
    check(hints.filter((d) => d.severity === vscode.DiagnosticSeverity.Information).length === 1, "one place is the author's to decide");
    return { titles, hints: hints.length, shot: shotName };
  });

  await step("style 2: the lens opens Refactor Preview, one group of the file before and after, nothing written", async () => {
    await open(MODEL);
    await focusEditor();
    api.refactors.lastMessage = undefined;
    const clicked = await clickLens(styleGolden("lens", 0));
    // Not awaited: the command ends when the preview is applied or discarded.
    if (!clicked) void vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(MODEL));
    await sleep(4000);
    shot("style 2 four seconds after the click");
    await waitFor(async () => /refactor preview/i.test((await bodyText()) ?? ""), 30000, "the preview");
    await vscode.commands.executeCommand("refactorPreview.groupByType");
    const title = "Refactor File to the house style: 18 changes by 10 rules";
    await waitFor(async () => (await bodyText())?.includes(title), 15000, "the group of the change in the preview");
    await sleep(800);
    const shotName = shot("style 2 the refactor preview");
    // The model gains imports and a CTE `final`: the reader looks at the file before and after.
    check(await clickPreviewFile("customer_orders.sql"), "no row of the file in the preview");
    await waitFor(
      () => cdp.workbench("!!document.querySelector('.monaco-diff-editor, .multiDiffEditor')"),
      15000,
      "the file before and after",
    );
    // The panel is hidden for the picture, so that the editor has the height of the window.
    await vscode.commands.executeCommand("workbench.action.togglePanel");
    await sleep(1200);
    const diffShot = shot("style 2 the file before and after in the preview");
    await vscode.commands.executeCommand("workbench.action.togglePanel");
    await waitFor(() => cdp.workbench("[...document.querySelectorAll('.monaco-button')].some(b => b.innerText.trim() === 'Apply')"), 15000, "the preview again");
    check(api.refactors.lastMessage === undefined, "the message came before the change was made");
    check(fs.readFileSync(path.join(root(), MODEL), "utf8") === original, "the file was written before Apply");
    return { clickedTheLens: clicked, shot: shotName, diffShot };
  });

  await step("style 3: Apply writes the golden text, the message counts it, one undo takes it back", async () => {
    check(await clickButton("Apply"), "no Apply button");
    const message = await waitFor(() => api.refactors.lastMessage, 20000, "the message after the change");
    check(message === styleGolden("messages", 0), `message "${message}"`);
    const doc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === path.join(root(), MODEL));
    await waitFor(() => doc.getText() === after, 10000, "the golden text in the editor");
    check(doc.isDirty || fs.readFileSync(path.join(root(), MODEL), "utf8") === after, "applied");
    await open(MODEL);
    await waitFor(async () => !(await lensTitles(MODEL)).some((t) => t.startsWith("House style")), 30000, "no style lens once applied");
    await sleep(800);
    const shotName = shot("style 3 applied: the model and the message");
    await open(MODEL);
    await focusEditor();
    await vscode.commands.executeCommand("undo");
    await waitFor(() => doc.getText() === original, 10000, "one undo to give the file back");
    await sleep(300);
    await vscode.commands.executeCommand("undo");
    check(doc.getText() === original, "a second undo changed more than the refactoring");
    return { message, shot: shotName };
  });

  await step("style 4: Show Report opens the report, as the golden has it", async () => {
    // The message of step 3 has its Show Report; the undo did not take the message away.
    await open(MODEL);
    void vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(MODEL));
    await waitFor(async () => /refactor preview/i.test((await bodyText()) ?? ""), 30000, "the preview again");
    check(await clickButton("Apply"), "no Apply button");
    await waitFor(() => api.refactors.lastReport, 20000, "the report");
    check(api.refactors.lastReport === reportWithoutConversionLevel(), `report:\n${api.refactors.lastReport}`);
    const shown = await clickNotificationButton("Show Report");
    check(shown, "no Show Report button");
    const doc = await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-text" && d.getText().startsWith("Refactor File · models/marts/customer_orders.sql")),
      15000,
      "the report document",
    );
    check(doc.getText() === reportWithoutConversionLevel(), "the report document is not the golden");
    await sleep(800);
    const shotName = shot("style 4 the report");
    await restoreFile(MODEL, original);
    return { shot: shotName };
  });

  await step("style 5: a finding's light bulb offers Fix, Fix all and Explain, and the fix is made", async () => {
    const ed = await open(CHECKS);
    const hint = await waitFor(
      () => styleProblems(CHECKS).find((d) => d.code === "coalesce"),
      60000,
      "the hint on ifnull",
    );
    ed.selection = new vscode.Selection(hint.range.start, hint.range.start);
    ed.revealRange(hint.range, vscode.TextEditorRevealType.InCenter);
    await focusEditor();
    const actions = await vscode.commands.executeCommand("vscode.executeCodeActionProvider", ed.document.uri, hint.range);
    const titles = actions.map((a) => a.title).sort();
    check(
      JSON.stringify(titles.filter((t) => /coalesce/.test(t))) ===
        JSON.stringify([
          "Explain coalesce",
          "Fix all coalesce in this file",
          "Fix: write `coalesce`",
          "Turn off coalesce for this project (dbt_s2.yml)",
          "Turn off coalesce in this workspace's settings",
        ]),
      `actions ${JSON.stringify(titles)}`,
    );
    await vscode.commands.executeCommand("editor.action.quickFix");
    await sleep(1500);
    const menu = await bodyText();
    const shotName = shot("style 5 the light bulb on a finding");
    await escape();
    check(menu.includes("Fix: write `coalesce`") && menu.includes("Explain coalesce"), "the light bulb menu does not offer them");
    const fix = actions.find((a) => a.title === "Fix: write `coalesce`");
    await vscode.workspace.applyEdit(fix.edit);
    check(ed.document.getText().includes("coalesce(o.amount, 0) as amount"), "the fix was not made");
    await vscode.commands.executeCommand("workbench.action.files.revert");
    const explain = actions.find((a) => a.title === "Explain coalesce");
    await vscode.commands.executeCommand(explain.command.command, ...explain.command.arguments);
    const text = await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-text" && d.getText().startsWith("coalesce (wording)")),
      15000,
      "the explanation",
    );
    await sleep(600);
    const explainShot = shot("style 5 Explain coalesce");
    return { titles, explains: text.getText().split("\n")[0], shot: shotName, explainShot };
  });

  await step("style 6: the author's decisions are information in Problems, with their fixes", async () => {
    await open(CHECKS);
    const found = await waitFor(
      () => (styleProblems(CHECKS).filter((d) => d.severity === vscode.DiagnosticSeverity.Information).length === 6 ? styleProblems(CHECKS) : undefined),
      60000,
      "six pieces of information",
    );
    await vscode.commands.executeCommand("workbench.actions.view.problems");
    await sleep(1200);
    const shotName = shot("style 6 Problems of order_checks");
    const codes = found.filter((d) => d.severity === vscode.DiagnosticSeverity.Information).map((d) => d.code).sort();
    check(JSON.stringify(codes) === JSON.stringify(["avoid-function", "comma-join", "join-using", "length-bytes", "pipes-concat", "union-distinct"]), `codes ${codes}`);
    await vscode.commands.executeCommand("workbench.action.closePanel");
    return { codes, shot: shotName };
  });

  await step("style 7: a problem in dbt_s2.yml is on its line, and a saved change applies without a restart", async () => {
    const file = path.join(root(), "dbt_s2.yml");
    const saved = fs.readFileSync(file, "utf8");
    const mistakes = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/style/dbt_s2_mistakes.yml"), "utf8");
    fs.writeFileSync(file, mistakes);
    const problems = await waitFor(
      () => {
        const found = vscode.languages.getDiagnostics(vscode.Uri.file(file)).filter((d) => d.source === "dbt S2");
        return found.length === 14 ? found : undefined;
      },
      30000,
      "14 problems in dbt_s2.yml",
    );
    const doc = await vscode.workspace.openTextDocument(file);
    await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
    await vscode.commands.executeCommand("workbench.actions.view.problems");
    await sleep(1500);
    const shotName = shot("style 7 problems in dbt_s2.yml");
    await vscode.commands.executeCommand("workbench.action.closePanel");
    const lines = problems.map((d) => `${d.range.start.line + 1}:${d.range.start.character + 1}-${d.range.end.line + 1}:${d.range.end.character + 1}  ${d.message}`).sort();
    const wanted = styleGolden("project file", 0).split("\n").sort();
    check(JSON.stringify(lines) === JSON.stringify(wanted), `problems ${JSON.stringify(lines)}`);
    // A saved file that is right: no problem, and `off` applies to the open model.
    await open(CHECKS);
    await waitFor(() => styleProblems(CHECKS).some((d) => d.code === "coalesce"), 30000, "the coalesce hint");
    fs.writeFileSync(file, "rules:\n  coalesce: off\n");
    await waitFor(() => vscode.languages.getDiagnostics(vscode.Uri.file(file)).length === 0, 30000, "no problem in dbt_s2.yml");
    await waitFor(() => !styleProblems(CHECKS).some((d) => d.code === "coalesce"), 30000, "no coalesce hint after the save");
    fs.writeFileSync(file, saved);
    await waitFor(() => styleProblems(CHECKS).some((d) => d.code === "coalesce"), 30000, "the hint again once the file is put back");
    return { problems: problems.length, shot: shotName };
  });

  await step("style 8: dbtS2.style.enabled hides the lens and the findings, and Refactor File still works", async () => {
    await open(MODEL);
    const config = vscode.workspace.getConfiguration("dbtS2");
    await config.update("style.enabled", false, vscode.ConfigurationTarget.Workspace);
    try {
      await waitFor(async () => !(await lensTitles(MODEL)).some((t) => t.startsWith("House style")), 30000, "no style lens");
      await waitFor(() => styleProblems(MODEL).length === 0, 30000, "no style finding");
      void vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(MODEL));
      await waitFor(async () => /refactor preview/i.test((await bodyText()) ?? ""), 30000, "the preview, though the setting is off");
      await vscode.commands.executeCommand("refactorPreview.discard");
    } finally {
      await config.update("style.enabled", undefined, vscode.ConfigurationTarget.Workspace);
    }
    await waitFor(async () => (await lensTitles(MODEL)).some((t) => t.startsWith("House style")), 30000, "the lens again");
    return {};
  });

  await step("style 9: the packaged server answers Refactor File on a model of 1,000 lines within 2 s", async () => {
    const LONG = "models/marts/thousand.sql";
    // The model of the session test of the same name: 995 `nvl` columns with an alias without `as`.
    const columns = Array.from({ length: 995 }, (_, n) => `    nvl(o.amount, ${n}) c${String(n).padStart(4, "0")},\n`).join("");
    const text = `select\n    o.order_id,\n${columns}    o.status\nfrom {{ ref('stg_orders') }} o\nwhere o.status <> 'x'\n`;
    check(text.split("\n").length - 1 === 1000, "the model has 1,000 lines");
    fs.writeFileSync(path.join(root(), LONG), text);
    const ask = () => server().request("dbtS2/refactorFile", { uri: fileUri(LONG).toString() });
    await waitFor(async () => (await ask()).outcome === "changes", 120000, "the new model read by the server");
    const times = [];
    let answer;
    for (let round = 0; round < 3; round++) {
      const started = Date.now();
      answer = await ask();
      times.push(Date.now() - started);
    }
    fs.rmSync(path.join(root(), LONG));
    check(answer.places === 1994, `places ${answer.places}`);
    check(Math.max(...times) < 2000, `Refactor File took ${times.join(", ")} ms`);
    return { milliseconds: times, places: answer.places };
  });

  await step("style 10: in the macro style, import CTEs written by hand become entries of the call", async () => {
    const HAND = "models/marts/hand_imports.sql";
    const file = path.join(root(), "dbt_s2.yml");
    const saved = fs.readFileSync(file, "utf8");
    const handBefore = fs.readFileSync(path.join(root(), HAND), "utf8");
    const handAfter = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/style/imports/hand_another_name.after.sql"), "utf8");
    fs.writeFileSync(file, fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/style/dbt_s2_macro.yml"), "utf8"));
    try {
      await open(HAND);
      await waitFor(async () => (await lensTitles(HAND)).some((t) => t.startsWith("House style")), 60000, "the style lens in the macro style");
      await focusEditor();
      api.refactors.lastMessage = undefined;
      void vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(HAND));
      await waitFor(async () => /refactor preview/i.test((await bodyText()) ?? ""), 30000, "the preview");
      check(await clickPreviewFile("hand_imports.sql"), "no row of the file in the preview");
      await waitFor(() => cdp.workbench("!!document.querySelector('.monaco-diff-editor, .multiDiffEditor')"), 15000, "the file before and after");
      await vscode.commands.executeCommand("workbench.action.togglePanel");
      await sleep(1200);
      const diffShot = shot("style 10 hand-written imports before and after");
      await vscode.commands.executeCommand("workbench.action.togglePanel");
      await waitFor(() => cdp.workbench("[...document.querySelectorAll('.monaco-button')].some(b => b.innerText.trim() === 'Apply')"), 15000, "the preview again");
      check(await clickButton("Apply"), "no Apply button");
      const message = await waitFor(() => api.refactors.lastMessage, 20000, "the message after the change");
      const doc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === path.join(root(), HAND));
      await waitFor(() => doc.getText() === handAfter, 10000, "the import CTEs as entries of the call");
      await open(HAND);
      await sleep(800);
      const shotName = shot("style 10 hand-written imports applied");
      return { message, shot: shotName, diffShot };
    } finally {
      await restoreFile(HAND, handBefore);
      fs.writeFileSync(file, saved);
    }
  });

  await step("style 11: a decided rule is a hint and a step of its own, nothing changed still offers the report, and the palette says Explain Rule", async () => {
    const settingsFile = path.join(root(), "dbt_s2.yml");
    const saved = fs.readFileSync(settingsFile, "utf8");
    const checksText = fs.readFileSync(path.join(root(), CHECKS), "utf8");
    // The settings of the golden "report of a project's decision": the structure rules off, three rules on `fix`.
    fs.writeFileSync(
      settingsFile,
      `${saved.trimEnd()}\nrules:\n  imports-first: off\n  subquery-to-cte: off\n  final-cte: off\n  qualify-columns: off\n  length-bytes: fix\n  pipes-concat: fix\n  comma-join: fix\n`,
    );
    let decided;
    try {
      await open(CHECKS);
      const hint = await waitFor(
        () => styleProblems(CHECKS).find((d) => d.code === "length-bytes" && d.severity === vscode.DiagnosticSeverity.Hint),
        60000,
        "length-bytes as a hint",
      );
      check(!!hint, "no hint for the decided rule");
      api.refactors.lastReport = undefined;
      void vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(CHECKS));
      await waitFor(async () => /refactor preview/i.test((await bodyText()) ?? ""), 30000, "the preview of order_checks");
      check(await clickButton("Apply"), "no Apply button");
      await waitFor(() => api.refactors.lastReport, 20000, "the report of order_checks");
      check(api.refactors.lastReport === styleGolden("report of a project's decision", 0), `report:\n${api.refactors.lastReport}`);
      check(api.refactors.lastMessage === styleGolden("report of a project's decision", 1), `message "${api.refactors.lastMessage}"`);
      check(await clickNotificationButton("Show Report"), "no Show Report button");
      await waitFor(
        () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-text" && d.getText().includes("By the project's decision")),
        15000,
        "the report document",
      );
      await sleep(800);
      decided = shot("style 11 the report of a project's decision");
    } finally {
      await restoreFile(CHECKS, checksText);
      fs.writeFileSync(settingsFile, saved);
    }
    // A model that follows the style but for a length(): nothing to change, one place to decide.
    const ONLY = "models/marts/only_decide.sql";
    const followed = fs.readFileSync(path.join(__dirname, "../../server/fixtures/edit/style/followed.sql"), "utf8");
    fs.writeFileSync(path.join(root(), ONLY), followed.replace("o.order_id, o.amount", "o.order_id, length(o.status) as status_length"));
    const ask = () => server().request("dbtS2/refactorFile", { uri: fileUri(ONLY).toString() });
    await waitFor(async () => (await ask()).outcome === "nothingToDo", 120000, "the new model read by the server");
    await open(ONLY);
    api.refactors.lastMessage = undefined;
    await vscode.commands.executeCommand("dbtS2.refactorFile", fileUri(ONLY));
    const message = await waitFor(() => api.refactors.lastMessage, 20000, "the message");
    check(message === "Nothing was changed in only_decide.sql: 1 place is for you to decide.", `message "${message}"`);
    await vscode.commands.executeCommand("notifications.showList");
    await sleep(800);
    const nothingShot = shot("style 11 nothing changed, one place to decide");
    await vscode.commands.executeCommand("notifications.hideList");
    check(await clickNotificationButton("Show Report"), "no Show Report with the message");
    await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-text" && d.getText().startsWith("Refactor File · models/marts/only_decide.sql")),
      15000,
      "the report of the model with nothing changed",
    );
    await sleep(1000);
    const nothingReportShot = shot("style 11 the report of a model with nothing changed");
    // The report takes the focus when it opens; the palette is opened once it is closed.
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
    await sleep(500);
    await vscode.commands.executeCommand("workbench.action.showCommands");
    await waitFor(async () => ((await quickPickShown())?.rows.length ? true : undefined), 10000, "the command palette");
    await cdp.type("dbt S2: Explain");
    const rows = await waitFor(async () => {
      const shown = await quickPickShown();
      return shown?.rows.some((r) => /Explain/.test(r.label)) ? shown.rows : undefined;
    }, 10000, "the explain command in the palette");
    await sleep(500);
    const paletteShot = shot("style 11 the palette names Explain Rule");
    await escape();
    const labels = rows.map((r) => r.label);
    check(labels.includes("dbt S2: Explain Rule") && !labels.some((l) => /Explain Lint Rule/.test(l)), `palette rows ${JSON.stringify(labels)}`);
    fs.rmSync(path.join(root(), ONLY));
    return { decidedShot: decided, nothingShot, nothingReportShot, paletteShot, message, labels };
  });

  // ---- the rules of a project: the places, their order, and the commands that show and change them ----

  const FILE = () => path.join(root(), "dbt_s2.yml");
  const rules = () => vscode.workspace.getConfiguration("dbtS2");
  const aliasHints = (file) => styleProblems(file).filter((d) => d.code === "alias-as");
  const showRulesText = async () => (await server().request("dbtS2/showRules")).markdown;
  /** The rule's row of Show Rules: its state, the place that named it, what it says. */
  const ruleRow = async (rule) => (await showRulesText()).split("\n").find((line) => line.startsWith(`| ${rule} |`));
  /** Every setting of the rules put back, whatever a step did to them. */
  async function putRulesBack(saved) {
    await rules().update("rules", undefined, vscode.ConfigurationTarget.Workspace);
    await rules().update("rules", undefined, vscode.ConfigurationTarget.Global);
    fs.writeFileSync(FILE(), saved);
    await waitFor(() => aliasHints(MODEL).length === 8, 30000, "the eight hints of alias-as again");
  }

  await step("style 12: Show Rules opens a document that says which place named each rule", async () => {
    await open(MODEL);
    const shown = await server().request("dbtS2/showRules");
    check(shown.title === "Rules of style_vault", `title ${shown.title}`);
    for (const row of [
      "| join-type | on | built in | `join` is written `inner join` |",
      "| remove_comments_starting_with | `Migrated from:` | dbt_s2.yml, line 3 |",
      "| avoid_functions | `str_to_date` | dbt_s2.yml, line 5 |",
    ]) check(shown.markdown.includes(row), `Show Rules lacks ${row}`);
    await vscode.commands.executeCommand("dbtS2.showRules");
    const text = await waitFor(
      async () =>
        cdp.evaluate(
          cdp.isMarkdownPreview,
          "(() => { const f = document.getElementById('active-frame'); return (f && f.contentDocument && f.contentDocument.body) ? f.contentDocument.body.innerText : ''; })()",
        ).then((found) => (/Rules of style_vault/.test(found ?? "") ? found : undefined), () => undefined),
      30000,
      "the Show Rules preview",
    );
    await sleep(1000);
    const shotName = shot("style 12 Show Rules");
    check(/join-type/.test(text) && /built in/.test(text) && /dbt_s2\.yml, line 3/.test(text), "the preview lacks the rows");
    // The preview stays open: step 13 asks for Show Rules again, and the open one must show the new text.
    return { title: shown.title, lines: shown.markdown.split("\n").length, previewLines: text.split("\n").length, shot: shotName };
  });

  await step("style 13: a rule turned off in the workspace's settings: its hints and its place in the lens are gone within 2 s, nothing restarts", async () => {
    await open(MODEL);
    await waitFor(() => aliasHints(MODEL).length === 8, 30000, "the eight hints of alias-as");
    const restartsBefore = api.projects.restarts.length;
    const started = Date.now();
    await rules().update("rules", { "alias-as": "off" }, vscode.ConfigurationTarget.Workspace);
    const written = Date.now() - started;
    await waitFor(() => aliasHints(MODEL).length === 0, 10000, "no hint of alias-as");
    const took = Date.now() - started;
    await waitFor(async () => (await lensTitles(MODEL)).includes(styleGolden("lens", 0).replace("18", "10")), 10000, "the lens without alias-as");
    const lensOnScreen = async () =>
      (await cdp.workbench("[...document.querySelectorAll('.codelens-decoration a')].map(a => a.innerText.trim())")) ?? [];
    await waitFor(async () => (await lensOnScreen()).includes(styleGolden("lens", 0).replace("18", "10")), 15000, "the lens on the screen without alias-as");
    await sleep(500);
    const shotName = shot("style 13 alias-as off in the workspace's settings");
    check(took < 2000, `the hints went ${took} ms after the setting changed`);
    const answer = await server().request("dbtS2/refactorFile", { uri: fileUri(MODEL).toString() });
    check(!answer.report.includes("alias-as"), "Refactor File still writes alias-as");
    check(api.projects.restarts.length === restartsBefore, "the server was restarted");
    const row = await ruleRow("alias-as");
    check(/^\| alias-as \| off \| the workspace's settings \|/.test(row), `Show Rules: ${row}`);
    await rules().update("rules", undefined, vscode.ConfigurationTarget.Workspace);
    await waitFor(() => aliasHints(MODEL).length === 8, 10000, "the hints of alias-as again");
    return { settingWrittenAfterMs: written, hintsGoneAfterMs: took, row, shot: shotName };
  });

  await step("style 14: dbt_s2.yml says the opposite of your user settings, and the file wins, and a message says so once", async () => {
    const saved = fs.readFileSync(FILE(), "utf8");
    await open(MODEL);
    try {
      fs.writeFileSync(FILE(), `rules:\n  alias-as: on\n${saved}`);
      await sleep(1500);
      await clearNotifications();
      const started = Date.now();
      await rules().update("rules", { "alias-as": "off" }, vscode.ConfigurationTarget.Global);
      const said = await waitFor(
        async () => (await notifications()).find((text) => text.startsWith("`alias-as` stays on in style_vault")),
        15000,
        "the message that the setting changes nothing",
      );
      const sayingAfterMs = Date.now() - started;
      check(
        said.includes("dbt_s2.yml names it, and the project file wins over your user settings."),
        `the message: ${said}`,
      );
      // The list draws a new notification twice for a moment; the second reading is the settled one.
      await notifications();
      const listed = await notifications();
      const copies = listed.filter((text) => text === said).length;
      check(copies === 1, `the message stands ${copies} times in the notification centre: ${JSON.stringify(listed)}`);
      await vscode.commands.executeCommand("notifications.showList");
      await sleep(800);
      const messageShot = shot("style 14 the message: the file wins over your user settings");
      await vscode.commands.executeCommand("notifications.hideList");
      check(aliasHints(MODEL).length === 8, "the user's setting took the hints away, though the file names the rule");
      const row = await ruleRow("alias-as");
      check(/^\| alias-as \| on \| dbt_s2\.yml, line 2 \|.*Your user settings say off\./.test(row), `Show Rules: ${row}`);
      // The message offers Show Rules; the setting is read again without a change: nothing more is said.
      await clearNotifications();
      await rules().update("rules", { "alias-as": "off", "coalesce": "on" }, vscode.ConfigurationTarget.Global);
      await sleep(1500);
      check(!(await notifications()).some((text) => text.startsWith("`alias-as` stays")), "the same sentence was said twice");
      // The file without the line: your own setting names the rule, and wins over the built-in state.
      fs.writeFileSync(FILE(), saved);
      await waitFor(() => aliasHints(MODEL).length === 0, 15000, "no hint of alias-as once the file does not name it");
      const afterShot = shot("style 14 the file without the line: the user setting holds");
      return { sayingAfterMs, said, row, messageShot, afterShot };
    } finally {
      await putRulesBack(saved);
    }
  });

  await step("style 15: the workspace's settings win over dbt_s2.yml", async () => {
    const saved = fs.readFileSync(FILE(), "utf8");
    await open(MODEL);
    try {
      fs.writeFileSync(FILE(), `rules:\n  alias-as: on\n${saved}`);
      await sleep(1500);
      check(aliasHints(MODEL).length === 8, "the file names alias-as on");
      await rules().update("rules", { "alias-as": "off" }, vscode.ConfigurationTarget.Workspace);
      await waitFor(() => aliasHints(MODEL).length === 0, 10000, "no hint of alias-as: the workspace wins");
      const row = await ruleRow("alias-as");
      check(/^\| alias-as \| off \| the workspace's settings \|.*dbt_s2\.yml, line 2, says on\./.test(row), `Show Rules: ${row}`);
      await vscode.commands.executeCommand("dbtS2.showRules");
      const previewRow = await waitFor(
        () =>
          cdp
            .evaluate(
              cdp.isMarkdownPreview,
              `(() => { const f = document.getElementById('active-frame'); const d = f && f.contentDocument;
                const row = d && [...d.querySelectorAll('tr')].find((tr) => tr.innerText.trim().startsWith('alias-as'));
                return row ? row.innerText.replace(/\\s+/g, ' ').trim() : ''; })()`,
            )
            .then((text) => (/ off the workspace's settings/.test(text ?? "") ? text : undefined), () => undefined),
        20000,
        "the open preview to show alias-as off",
      );
      const shotName = shot("style 15 Show Rules: the workspace's settings win over dbt_s2.yml");
      await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
      return { row, previewRow, shot: shotName };
    } finally {
      await putRulesBack(saved);
    }
  });

  await step("style 16: the Settings editor on dbtS2.rules", async () => {
    await vscode.commands.executeCommand("workbench.action.openSettings", "@id:dbtS2.rules");
    const listed = await waitFor(
      async () => {
        const text = await cdp.workbench("document.querySelector('.settings-editor') ? document.querySelector('.settings-editor').innerText : ''");
        return /dbt S2/.test(text ?? "") && /rules/i.test(text ?? "") ? text : undefined;
      },
      30000,
      "dbtS2.rules in the Settings editor",
    );
    await sleep(1000);
    const listShot = shot("style 16 the Settings editor on dbtS2.rules");
    // What a click on Add Item offers: the rules, with their descriptions? A real click, then typing.
    const button = await cdp.workbench(`(() => {
      const found = [...document.querySelectorAll('.settings-editor .monaco-button')].find((b) => /add item/i.test(b.innerText));
      if (!found) return null;
      const box = found.getBoundingClientRect();
      return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
    })()`);
    let offered = "";
    let addShot = "no Add Item button";
    let typedShot = "";
    let valueOptions = {};
    let valueShot = "";
    if (button) {
      await cdp.click(button.x, button.y);
      await sleep(1000);
      addShot = shot("style 16 Add Item on dbtS2.rules, before typing");
      await cdp.type("join");
      await sleep(1500);
      typedShot = shot("style 16 Add Item on dbtS2.rules, after typing join");
      offered = (await cdp.workbench(`(() => {
        const rows = [...document.querySelectorAll('.suggest-widget .monaco-list-row, .settings-editor .setting-list-object-row .monaco-select-box, .settings-editor input')]
          .map((e) => (e.innerText || e.value || '').trim()).filter(Boolean);
        return rows.slice(0, 20).join(' | ');
      })()`)) ?? "";
      // A rule to decide with one fix is offered the state `fix` too; the other rules are not.
      const choose = (rule) =>
        cdp.workbench(`(() => {
          const item = document.querySelector('.settings-editor select');
          if (!item) return false;
          item.value = ${JSON.stringify(rule)};
          item.dispatchEvent(new Event('change', { bubbles: true }));
          return true;
        })()`);
      const statesOffered = () =>
        cdp.workbench(`(() => {
          const value = [...document.querySelectorAll('.settings-editor select')][1];
          return value ? [...value.options].map((o) => o.value || o.text).join(', ') : 'no select';
        })()`);
      valueOptions = {};
      for (const rule of ["length-bytes", "union-distinct"]) {
        await choose(rule);
        await sleep(800);
        valueOptions[rule] = await statesOffered();
      }
      valueShot = shot("style 16 Add Item on dbtS2.rules, union-distinct chosen");
      await escape();
    }
    await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
    // And what settings.json completes inside dbtS2.rules: the rules, with their summaries.
    let completions = {};
    try {
      await rules().update("rules", {}, vscode.ConfigurationTarget.Workspace);
      const file = path.join(root(), ".vscode/settings.json");
      const doc = await vscode.workspace.openTextDocument(file);
      const ed = await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
      const text = '{\n  "dbtS2.rules": {\n    "join-type": "o"\n  }\n}\n';
      await ed.edit((edit) => edit.replace(new vscode.Range(0, 0, doc.lineCount, 0), text));
      const at = (line, character) => new vscode.Position(line, character);
      const keys = await waitFor(async () => {
        const found = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", doc.uri, at(2, 9));
        const labels = (found?.items ?? []).map((item) => (typeof item.label === "string" ? item.label : item.label.label));
        return labels.includes("join-type") ? found.items : undefined;
      }, 20000, "completions of the rules in settings.json");
      const documentation = (item) => (typeof item.documentation === "string" ? item.documentation : item.documentation?.value ?? "");
      const joinType = keys.find((item) => (typeof item.label === "string" ? item.label : item.label.label) === "join-type");
      const states = await vscode.commands.executeCommand("vscode.executeCompletionItemProvider", doc.uri, at(2, 19));
      completions = {
        rules: keys.length,
        joinTypeSummary: documentation(joinType),
        statesAfterJoinType: (states?.items ?? []).map((item) => (typeof item.label === "string" ? item.label : item.label.label)),
      };
      await focusEditor();
      await vscode.commands.executeCommand("workbench.action.files.revert");
    } catch (error) {
      completions = { error: error.message };
    } finally {
      await rules().update("rules", undefined, vscode.ConfigurationTarget.Workspace);
    }
    return { listed: listed.split("\n").filter(Boolean).slice(0, 12).join(" / "), listShot, clicked: button !== null, offered, valueOptions, addShot, typedShot, valueShot, completions };
  });

  await step("style 17: Create dbt_s2.yml in a project without one writes the rules as they are, and never overwrites", async () => {
    const saved = fs.readFileSync(FILE(), "utf8");
    const kept = `${FILE()}.kept`;
    await open(MODEL);
    try {
      fs.renameSync(FILE(), kept);
      await rules().update("rules", { "join-type": "off" }, vscode.ConfigurationTarget.Workspace);
      await waitFor(() => styleProblems(MODEL).every((d) => d.code !== "join-type"), 15000, "the hint of join-type gone");
      await clearNotifications();
      await vscode.commands.executeCommand("dbtS2.createProjectFile");
      await waitFor(() => fs.existsSync(FILE()), 15000, "the file");
      const text = fs.readFileSync(FILE(), "utf8");
      check(text.startsWith("# dbt S2: the checks and the house style of this project.\n"), "the header");
      check(text.includes("  join-type: off            # `join` is written `inner join` (was off in the workspace's settings)\n"), "the rule off in the workspace");
      check(text.includes("  alias-as: on              # an alias is introduced with `as`\n"), "alias-as");
      check(/\nstyle:\n  final_cte: final /.test(text), "the values");
      const editor = await waitFor(() => vscode.window.visibleTextEditors.find((e) => e.document.uri.fsPath === FILE()), 15000, "the file open");
      await sleep(1200);
      const createdShot = shot("style 17 Create dbt_s2.yml in a project without one");
      const said = await waitFor(async () => (await notifications()).find((t) => t.startsWith("Created dbt_s2.yml")), 15000, "the message");
      await clearNotifications();
      fs.writeFileSync(FILE(), `${text}# mine\n`);
      await vscode.commands.executeCommand("dbtS2.createProjectFile");
      const again = await waitFor(async () => (await notifications()).find((t) => t.startsWith("dbt_s2.yml is already there")), 15000, "the message that it is there");
      check(fs.readFileSync(FILE(), "utf8") === `${text}# mine\n`, "the file was written over");
      const againShot = shot("style 17 Create dbt_s2.yml again: it is already there");
      check(editor.document.uri.fsPath === FILE(), "the file is open");
      return { lines: text.split("\n").length, said, again, createdShot, againShot };
    } finally {
      await rules().update("rules", undefined, vscode.ConfigurationTarget.Workspace);
      const created = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === FILE());
      if (created) {
        await vscode.window.showTextDocument(created, { preview: false });
        await vscode.commands.executeCommand("workbench.action.revertAndCloseActiveEditor");
      }
      fs.rmSync(kept, { force: true });
      fs.writeFileSync(FILE(), saved);
      await waitFor(() => aliasHints(MODEL).length === 8 && styleProblems(MODEL).some((d) => d.code === "join-type"), 30000, "the hints as they were");
    }
  });

  await step("style 18: the light bulb turns a rule off for the project, and in the workspace's settings", async () => {
    const saved = fs.readFileSync(FILE(), "utf8");
    try {
      const ed = await open(CHECKS);
      const hint = await waitFor(() => styleProblems(CHECKS).find((d) => d.code === "coalesce"), 60000, "the hint on ifnull");
      ed.selection = new vscode.Selection(hint.range.start, hint.range.start);
      ed.revealRange(hint.range, vscode.TextEditorRevealType.InCenter);
      await focusEditor();
      const actions = await vscode.commands.executeCommand("vscode.executeCodeActionProvider", ed.document.uri, hint.range);
      const titles = actions.map((a) => a.title).filter((t) => /coalesce/.test(t));
      check(titles.includes("Turn off coalesce for this project (dbt_s2.yml)"), `actions ${JSON.stringify(titles)}`);
      check(titles.includes("Turn off coalesce in this workspace's settings"), `actions ${JSON.stringify(titles)}`);
      await vscode.commands.executeCommand("editor.action.quickFix");
      await sleep(1500);
      const menuShot = shot("style 18 the light bulb: Turn off for this project, and in the workspace's settings");
      await escape();
      // For this project: one line in the file, saved, and the hints go.
      const project = actions.find((a) => a.title === "Turn off coalesce for this project (dbt_s2.yml)");
      const started = Date.now();
      await vscode.commands.executeCommand(project.command.command, ...project.command.arguments);
      await waitFor(() => !styleProblems(CHECKS).some((d) => d.code === "coalesce"), 15000, "no hint of coalesce");
      const projectMs = Date.now() - started;
      const written = fs.readFileSync(FILE(), "utf8");
      check(written === `${saved}\nrules:\n  coalesce: off\n`, `the file reads\n${written}`);
      check(written.split("\n").length === saved.split("\n").length + 3, "one line under rules:, and rules: itself");
      await open("dbt_s2.yml");
      await sleep(800);
      const fileShot = shot("style 18 dbt_s2.yml after Turn off for this project");
      await open(CHECKS);
      fs.writeFileSync(FILE(), saved);
      await waitFor(() => styleProblems(CHECKS).some((d) => d.code === "coalesce"), 15000, "the hint again");
      // In the workspace's settings.
      const workspace = actions.find((a) => a.title === "Turn off coalesce in this workspace's settings");
      const startedAgain = Date.now();
      await vscode.commands.executeCommand(workspace.command.command, ...workspace.command.arguments);
      await waitFor(() => !styleProblems(CHECKS).some((d) => d.code === "coalesce"), 15000, "no hint of coalesce");
      const workspaceMs = Date.now() - startedAgain;
      const value = rules().inspect("rules")?.workspaceValue;
      check(JSON.stringify(value) === JSON.stringify({ coalesce: "off" }), `dbtS2.rules of the workspace: ${JSON.stringify(value)}`);
      return { titles, projectMs, workspaceMs, written, menuShot, fileShot };
    } finally {
      await rules().update("rules", undefined, vscode.ConfigurationTarget.Workspace);
      fs.writeFileSync(FILE(), saved);
      await waitFor(() => styleProblems(CHECKS).some((d) => d.code === "coalesce"), 30000, "the hint as it was");
    }
  });
}

// ---- authoring: the Documentation tab, sources, Convert to dbt Model and the project commands (scenario authoring) ----
// On a copy of style_vault, with a stand-in for dbt (scripts/e2e.sh) in E2E_STANDIN_DIR and dialogs in the DOM.

/** Runs `fn(document)` (source text) in the Documentation tab's webview; undefined when it is not open. */
async function inDocs(fn) {
  for (const target of (await cdp.targets()).filter(cdp.isDbtS2View)) {
    const answer = await cdp.evaluate(
      (t) => t.id === target.id,
      `(async () => {
        const frame = document.getElementById('active-frame');
        const doc = frame && frame.contentDocument;
        if (!doc || !doc.querySelector('.docs')) return { found: false };
        return { found: true, value: await (${fn})(doc) };
      })()`,
    );
    if (answer?.found) return answer.value;
  }
  return undefined;
}

/** What the Documentation tab shows, as text: `textContent`, since a row below the fold has no `innerText`. */
const docsState = () =>
  inDocs(`(d) => ({
    model: d.querySelector('.model-name')?.textContent.trim() ?? '',
    counter: d.querySelector('.counter')?.textContent ?? '',
    live: d.querySelector('.live')?.textContent ?? '',
    notice: d.querySelector('.empty-text')?.textContent ?? '',
    banners: [...d.querySelectorAll('.banner')].map((b) => b.textContent.trim()),
    buttons: [...d.querySelectorAll('button')].map((b) => b.textContent.trim()).filter(Boolean),
    fields: Object.fromEntries([...d.querySelectorAll('textarea')].map((t) => [t.getAttribute('aria-label'), t.value])),
    states: Object.fromEntries([...d.querySelectorAll('.rows .row')].map((r) => [r.querySelector('.name')?.textContent, r.querySelector('.pill')?.textContent])),
    filter: d.querySelector('input[type=search]')?.value ?? null,
    shown: d.querySelector('.filter-count')?.textContent ?? '',
    toggle: d.querySelector('button.chip')?.getAttribute('aria-pressed') ?? null,
    entry: d.querySelector('.file-link')?.textContent ?? '',
    bold: d.querySelectorAll('b, strong, em, i').length,
  })`);

const waitDocs = (test, what, timeoutMs = 20000) =>
  waitFor(async () => {
    const state = await docsState();
    return state && test(state) ? state : undefined;
  }, timeoutMs, what);

/** The element with the focus in the tab, by its label: what a screen reader reads, and what Tab moves along. */
const docsActive = () =>
  inDocs("(d) => { const e = d.activeElement; return e && e !== d.body ? (e.getAttribute('aria-label') || e.textContent.trim() || e.className) : ''; }");

const focusDocsTab = async () => {
  await vscode.commands.executeCommand("dbtS2.docs.focus");
  await sleep(400);
};

/** Puts the keyboard in a field of the tab. */
async function docsFocusField(label) {
  await focusDocsTab();
  const focused = await inDocs(
    `(d) => { const e = [...d.querySelectorAll('textarea, input')].find((f) => f.getAttribute('aria-label') === ${JSON.stringify(label)}); if (!e) return false; e.focus(); return d.activeElement === e; }`,
  );
  check(focused, `no field "${label}" to put the keyboard in`);
}

/** What a person does: the field, Ctrl+A, then the new text (or Backspace for none). */
async function docsReplace(label, text) {
  await docsFocusField(label);
  await cdp.press("a", "KeyA", 65, CTRL);
  if (text === "") await cdp.press("Backspace", "Backspace", 8);
  else await cdp.type(text);
  await waitFor(async () => (await docsState())?.fields[label] === text, 5000, `the field "${label}" to hold ${JSON.stringify(text)}`);
}

/** Ctrl+Enter in the field the keyboard is in: the tab saves what was typed. */
const docsSaveKey = () => cdp.press("Enter", "Enter", 13, CTRL);

/** The keyboard at the top of the tab, so that Tab reaches the first thing first: the page remembers where it was last. */
async function docsFromTop() {
  await focusDocsTab();
  await inDocs("(d) => { d.body.tabIndex = -1; d.body.focus(); d.body.removeAttribute('tabindex'); return true; }");
}

/** Clicks the first button of the tab with this text. */
const clickDocsButton = (label) =>
  inDocs(`(d) => { const b = [...d.querySelectorAll('button')].find((e) => e.textContent.trim() === ${JSON.stringify(label)}); if (!b) return false; b.click(); return true; }`);

/** Which webview is the Documentation tab. */
async function docsTargetId() {
  for (const target of (await cdp.targets()).filter(cdp.isDbtS2View)) {
    const found = await cdp.evaluate((t) => t.id === target.id, "!!(document.getElementById('active-frame')?.contentDocument?.querySelector('.docs'))");
    if (found) return target.id;
  }
  return undefined;
}

/** Runs `fn(document)` (source text) in the Sources tab's webview; undefined when it is not open. */
async function inSources(fn) {
  for (const target of (await cdp.targets()).filter(cdp.isDbtS2View)) {
    const answer = await cdp.evaluate(
      (t) => t.id === target.id,
      `(async () => {
        const frame = document.getElementById('active-frame');
        const doc = frame && frame.contentDocument;
        if (!doc || !doc.querySelector('.sources')) return { found: false };
        return { found: true, value: await (${fn})(doc) };
      })()`,
    );
    if (answer?.found) return answer.value;
  }
  return undefined;
}

/** What the Sources tab shows, as text: the groups, their rows, what will be written and the lines above the list. */
const sourcesState = () =>
  inSources(`(d) => ({
    title: d.querySelector('.model-name')?.textContent ?? '',
    counter: d.querySelector('.counter')?.textContent ?? '',
    live: d.querySelector('.live')?.textContent.trim() ?? '',
    notice: d.querySelector('.empty-text')?.textContent ?? '',
    none: d.querySelector('.none-missing')?.textContent.trim() ?? '',
    banners: [...d.querySelectorAll('.scroll .banner')].map((b) => b.textContent.trim()),
    buttons: [...d.querySelectorAll('button')].map((b) => b.textContent.trim()).filter(Boolean),
    groups: [...d.querySelectorAll('.group')].map((g) => ({
      source: g.querySelector('.source-name')?.textContent ?? g.querySelector('.inline-field')?.value ?? '',
      kind: g.querySelector('.group-source .pill')?.textContent ?? '',
      file: g.querySelector('select')?.selectedOptions[0]?.textContent ?? '',
      rows: [...g.querySelectorAll('.row')].map((r) => ({ name: r.querySelector('.name')?.textContent ?? '', read: r.querySelector('.c-read')?.textContent ?? '', ticked: r.dataset.ticked === 'true' })),
    })),
    planTitle: d.querySelector('.written-title')?.textContent ?? '',
    written: [...d.querySelectorAll('.code-row')].map((r) => (r.classList.contains('added') ? '+' : r.classList.contains('removed') ? '-' : ' ') + (r.querySelector('.text')?.textContent ?? '')),
    focused: d.activeElement?.getAttribute('placeholder') ?? d.activeElement?.getAttribute('aria-label') ?? '',
    bold: d.querySelectorAll('#root b, #root strong, #root em, #root i, #root img, #root script').length,
  })`);

const waitSources = (test, what, timeoutMs = 20000) =>
  waitFor(async () => {
    const state = await sourcesState();
    return state && test(state) ? state : undefined;
  }, timeoutMs, what);

/** Clicks the first button of the Sources tab with this text. */
const clickSourcesButton = (label) =>
  inSources(`(d) => { const b = [...d.querySelectorAll('button')].find((e) => e.textContent.trim() === ${JSON.stringify(label)} && !e.disabled); if (!b) return false; b.click(); return true; }`);

/** The Sources tab with the panel at full height, for a picture. */
const sourcesShot = async (name) => {
  await vscode.commands.executeCommand("workbench.action.toggleMaximizedPanel");
  await sleep(900);
  const taken = shot(name);
  await vscode.commands.executeCommand("workbench.action.toggleMaximizedPanel");
  await sleep(500);
  return taken;
};

/** Title, rows (label, description, the heading above it, ticked) and input of the quick pick or input box that is open. */
const quickInputShown = () =>
  cdp.workbench(`(() => {
    const widget = document.querySelector('.quick-input-widget');
    if (!widget || widget.style.display === 'none') return undefined;
    return {
      title: (widget.querySelector('.quick-input-title')?.innerText || '').trim(),
      input: widget.querySelector('.quick-input-box input')?.value ?? '',
      message: (widget.querySelector('.quick-input-message')?.innerText || '').trim(),
      rows: [...widget.querySelectorAll('.quick-input-list .monaco-list-row')].map((r) => ({
        label: (r.querySelector('.label-name')?.innerText || '').trim(),
        description: (r.querySelector('.label-description')?.innerText || '').trim(),
        heading: (r.querySelector('.quick-input-list-separator')?.innerText || '').trim(),
        ticked: r.getAttribute('aria-checked'),
      })),
    };
  })()`);

/** The box with this title; with `rows`, once it lists some (a pick draws its title first). */
const waitQuickInput = (title, what, rows = false) =>
  waitFor(async () => {
    const shown = await quickInputShown();
    return shown?.title === title && (!rows || shown.rows.length > 0) ? shown : undefined;
  }, 20000, what ?? `the box "${title}"`);

/** Every notification of the centre with its buttons. */
async function notificationItems() {
  await vscode.commands.executeCommand("notifications.showList");
  await sleep(500);
  const items = await cdp.workbench(
    "[...document.querySelectorAll('.notifications-center .notification-list-item')].map((e) => ({ text: (e.querySelector('.notification-list-item-message') || e).innerText.trim(), buttons: [...e.querySelectorAll('.monaco-button')].map((b) => b.innerText.trim()) }))",
  );
  await vscode.commands.executeCommand("notifications.hideList");
  return items ?? [];
}

const waitNotification = (test, what) =>
  waitFor(async () => (await notificationItems()).find((item) => test(item.text)), 20000, what);

/** The text of the modal question that is open: a message without detail has it in `.dialog-message-detail`. */
async function questionShown() {
  const dialog = await dialogShown();
  return dialog && { text: oneSpace(dialog.detail || dialog.title), buttons: dialog.buttons };
}

const previewOpen = async () => /refactor preview/i.test((await bodyText()) ?? "");

/** The Refactor Preview, in its groups, as text; once it names `title`. */
async function previewGroupedBy(title) {
  await waitFor(previewOpen, 30000, "the Refactor Preview");
  await vscode.commands.executeCommand("refactorPreview.groupByType");
  const shown = await waitFor(async () => {
    const text = await bodyText();
    return text?.includes(title) ? text : undefined;
  }, 15000, `the preview to name "${title}"`);
  await sleep(500);
  return shown;
}

/** An untitled SQL editor with a text, shown in front. */
async function scratchSql(content) {
  const doc = await vscode.workspace.openTextDocument({ language: "sql", content });
  await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
  await waitFor(() => api.projects.routeFor(doc)?.scratch, 15000, "the editor to be scratch SQL of the project");
  return doc;
}

/** Closes an untitled editor without saving it. */
async function dropScratch(doc) {
  await vscode.window.showTextDocument(doc, { preview: false });
  await vscode.commands.executeCommand("workbench.action.revertAndCloseActiveEditor");
}

/** The labels of the editor's context menu at a point of the text area, not on a lens. */
async function editorMenuLabels() {
  await focusEditor();
  const point = await cdp.workbench(`(() => {
    const lines = document.querySelector('.editor-group-container.active .monaco-editor .view-lines');
    const line = lines && lines.querySelector('.view-line');
    if (!line) return undefined;
    const area = lines.getBoundingClientRect();
    const first = line.getBoundingClientRect();
    return { x: area.x + area.width * 0.75, y: first.y + first.height / 2 };
  })()`);
  check(point, "no text area in the editor in front");
  return cdp.contextMenu(point.x, point.y);
}

async function authoringChecks() {
  const MODEL = "models/marts/customer_orders.sql";
  const YML = "models/marts/customer_orders.yml";
  const SOURCES = "models/sources.yml";
  const STG_PAYMENTS = "models/staging/stg_payments.sql";
  const RAW_READS = "models/marts/raw_reads.sql";
  const LEDGER = "models/marts/ledger_reads.sql";
  const HAND = "models/marts/hand_orders.sql";
  const WIDE = "models/marts/wide_orders.sql";
  const COLUMNS = ["customer_id", "customer_name", "order_count", "first_order_date", "segment", "loaded_at"];
  const here = (name) => path.join(root(), name);
  const read = (name) => fs.readFileSync(here(name), "utf8");
  const models = () => server()?.status?.models;
  const ready = (count) => waitFor(() => (phase() === "ready" && models() === count ? true : undefined), 90000, `${count} models read`);
  const docOf = (name) => vscode.workspace.textDocuments.find((d) => d.uri.fsPath === here(name));
  const originalSources = read(SOURCES);
  const originalProject = read("dbt_project.yml");
  const folderUri = () => server().folder.uri;
  const dbtConfig = () => vscode.workspace.getConfiguration("dbtS2", folderUri());
  /** The properties file as the Documentation tab writes it for customer_orders. */
  const ymlOf = (modelDescription, described = {}) =>
    `version: 2\n\nmodels:\n  - name: customer_orders\n    description: ${modelDescription}\n    columns:\n${COLUMNS.map((name) => `      - name: ${name}\n        description: ${described[name] ?? '""'}\n`).join("")}`;
  /** `Wrote 2 descriptions to models/marts/customer_orders.yml.` in the shape of the golden's sentences. */
  const wrote = (count) => {
    const [one, many] = changesGolden("describe", 1).split("\n");
    return (count === 1 ? one : many)
      .replace(/\d+ descriptions?/, `${count} ${count === 1 ? "description" : "descriptions"}`)
      .replace(/ to .*\.$/, ` to ${YML}.`);
  };
  /** The sentences of Convert to dbt Model that refuse, from the golden. */
  const refusals = changesGolden("convert to model", 2).split("\n");
  /** What the properties file holds once step 5 has written it. */
  let afterFive;
  const noticeText = {
    notAModel: "This file is not a model. Open a model, or the properties file of one, to see its documentation.",
    notAnEntry: "The cursor is not in the entry of a model. Put it in one to see its documentation.",
    scratch: "This SQL is not a model of the project, so there is nothing to document yet.",
  };
  const docsShot = async (name) => {
    await vscode.commands.executeCommand("workbench.action.toggleMaximizedPanel");
    await sleep(900);
    const taken = shot(name);
    await vscode.commands.executeCommand("workbench.action.toggleMaximizedPanel");
    await sleep(500);
    return taken;
  };
  const showDocsOf = async (file, expect) => {
    await open(file);
    await vscode.commands.executeCommand("dbtS2.showDocs");
    return waitDocs(expect, `the Documentation tab to follow ${file}`);
  };

  await step("authoring 1: Copy Model Name puts customer_orders on the clipboard, and nothing on a macro", async () => {
    await open(MODEL);
    await vscode.env.clipboard.writeText("e2e: nothing copied yet");
    await clearNotifications();
    await vscode.commands.executeCommand("dbtS2.copyModelName", fileUri(MODEL));
    const copied = await vscode.env.clipboard.readText();
    check(copied === "customer_orders", `the clipboard holds "${copied}"`);
    await waitFor(async () => (/Copied customer_orders/.test((await cdp.workbench("document.querySelector('.statusbar').innerText")) ?? "") ? true : undefined), 3000, "the status bar to say Copied customer_orders");
    const bar = shot("authoring 1 copied the model name");
    // A macro is no model, snapshot or seed: the clipboard is left alone, and a sentence says why.
    await open("macros/upper_status.sql");
    await vscode.commands.executeCommand("dbtS2.copyModelName", fileUri("macros/upper_status.sql"));
    check((await vscode.env.clipboard.readText()) === "customer_orders", "the clipboard changed on a macro");
    const said = await waitNotification((text) => text === "dbt S2: Copy Model Name works on a model, snapshot or seed of the project.", "the sentence for a macro");
    await clearNotifications();
    return { copied, said: said.text, shot: bar };
  });

  await step("authoring 2: the Documentation tab on customer_orders: 0 of 6 columns described, a new file, and the Tab order", async () => {
    const state = await showDocsOf(MODEL, (s) => s.model === "customer_orders" && s.counter !== "");
    check(state.counter === "0 of 6 columns described", `the counter reads "${state.counter}"`);
    check(state.banners.includes("Will be written to models/marts/customer_orders.yml, a new file"), `banners ${JSON.stringify(state.banners)}`);
    check(JSON.stringify(Object.keys(state.fields)) === JSON.stringify(["Model description", ...COLUMNS.map((name) => `Description of ${name}`)]), `fields ${JSON.stringify(Object.keys(state.fields))}`);
    check(Object.values(state.states).every((each) => each === "not in YAML"), `states ${JSON.stringify(state.states)}`);
    // Tab from the top: the link to the model, its description, then each column's description. A model of six columns has
    // no filter and no toggle (they come with more than twelve; the next steps look at them).
    await docsFromTop();
    const order = [];
    for (let at = 0; at < 8; at++) {
      await cdp.press("Tab", "Tab", 9);
      await sleep(100);
      order.push(await docsActive());
    }
    const expected = ["customer_orders", "Model description", ...COLUMNS.map((name) => `Description of ${name}`)];
    check(JSON.stringify(order) === JSON.stringify(expected), `Tab moved through ${JSON.stringify(order)}, expected ${JSON.stringify(expected)}`);
    return { counter: state.counter, banners: state.banners, order, shot: await docsShot("authoring 2 the Documentation tab on customer_orders") };
  });

  await step("authoring 3: a model description and one column description, Ctrl+Enter writes the properties file, saved", async () => {
    check(!fs.existsSync(here(YML)), `${YML} exists before anything was written`);
    await docsReplace("Model description", "One row per customer with orders");
    await docsReplace("Description of customer_name", "Name of the customer");
    const typed = await docsState();
    check(typed.buttons.includes("Save 2 descriptions") && typed.buttons.includes("Discard"), `buttons ${JSON.stringify(typed.buttons)}`);
    check(typed.counter === "1 of 6 columns described", `the counter reads "${typed.counter}" with a description typed`);
    check(!fs.existsSync(here(YML)), "the file was written before the save");
    await docsSaveKey();
    const state = await waitDocs((s) => s.live === wrote(2) && s.entry === YML, `the tab to say "${wrote(2)}" and to show the file`);
    check(fs.existsSync(here(YML)), `${YML} is not on disk`);
    check(read(YML) === ymlOf("One row per customer with orders", { customer_name: "Name of the customer" }), `the file reads\n${read(YML)}`);
    const doc = docOf(YML);
    check(!doc || !doc.isDirty, "the file is open with unsaved changes: the tab did not save it");
    check(state.counter === "1 of 6 columns described" && state.entry === YML, `counter "${state.counter}", file "${state.entry}"`);
    check(!state.banners.some((text) => text.startsWith("Will be written")), `banners ${JSON.stringify(state.banners)}`);
    check(state.states.customer_name === "described" && state.states.customer_id === "listed", `states ${JSON.stringify(state.states)}`);
    check(!state.buttons.includes("Discard"), "a draft is left after the save");
    return { live: state.live, file: read(YML).split("\n").length, shot: await docsShot("authoring 3 two descriptions written") };
  });

  await step("authoring 4: one description changed and one cleared: the other lines of the file are byte for byte the same", async () => {
    const before = read(YML);
    await docsReplace("Model description", "One row per customer, with at least one order");
    await docsReplace("Description of customer_name", "");
    await docsSaveKey();
    await waitDocs((s) => s.live === wrote(2), `the tab to say "${wrote(2)}"`);
    const after = read(YML);
    check(after === ymlOf("One row per customer, with at least one order"), `the file reads\n${after}`);
    const was = before.split("\n");
    const is = after.split("\n");
    const differing = was.flatMap((line, at) => (line === is[at] ? [] : [`${at + 1}: ${line} -> ${is[at]}`]));
    check(was.length === is.length && differing.length === 2, `lines that differ: ${JSON.stringify(differing)}`);
    const state = await docsState();
    check(state.counter === "0 of 6 columns described" && state.states.customer_name === "listed", `counter "${state.counter}", states ${JSON.stringify(state.states)}`);
    return { differing };
  });

  await step("authoring 5: two lines become a |- block, and <b>bold</b> and **stars** stays the text it is", async () => {
    const before = read(YML);
    const html = "<b>bold</b> and **stars**";
    await docsReplace("Description of order_count", "Orders placed\nin the last year");
    await docsReplace("Description of segment", html);
    await docsSaveKey();
    await waitDocs((s) => s.live === wrote(2), `the tab to say "${wrote(2)}"`);
    const after = read(YML);
    afterFive = after;
    const block = "      - name: order_count\n        description: |-\n          Orders placed\n          in the last year\n";
    check(after.includes(block), `no |- block in\n${after}`);
    const line = after.split("\n").find((each) => each.startsWith("        description:") && each.includes("stars"));
    const value = line?.slice("        description: ".length).replace(/^"(.*)"$/, "$1");
    check(value === html, `the YAML holds ${JSON.stringify(line)}`);
    check(after === ymlOf("One row per customer, with at least one order", { order_count: "|-\n          Orders placed\n          in the last year", segment: line.slice("        description: ".length) }), `the file reads\n${after}`);
    // Every line of the file as it was stands in it still, but the two descriptions that were written.
    const left = before.split("\n").filter((each) => !/^        description: ""$/.test(each));
    check(left.every((each) => after.split("\n").includes(each)), "a line that was not touched is gone");
    // The tab shows the text as typed: plain text in a field, never markup.
    const state = await waitDocs((s) => s.fields["Description of segment"] === html, "the field to hold the text");
    check(state.fields["Description of order_count"] === "Orders placed\nin the last year", `order_count shows ${JSON.stringify(state.fields["Description of order_count"])}`);
    check(state.bold === 0, `${state.bold} bold or emphasised elements in the tab`);
    return { block: true, line, shot: await docsShot("authoring 5 a block and text that looks like markup") };
  });

  await step("authoring 6: in the properties file the tab follows the cursor; elsewhere it says why there is no model", async () => {
    const ed = await open(YML);
    await focusEditor();
    await vscode.commands.executeCommand("dbtS2.showDocs");
    const lines = ed.document.getText().split("\n");
    const inside = lines.findIndex((line) => line.includes("name: order_count"));
    ed.selection = new vscode.Selection(inside, 8, inside, 8);
    const entry = await waitDocs((s) => s.model === "customer_orders" && s.counter === "2 of 6 columns described", "the tab to show the entry the cursor is in");
    ed.selection = new vscode.Selection(0, 0, 0, 0);
    const outside = await waitDocs((s) => s.notice !== "", "the tab to say that the cursor is in no entry");
    check(outside.notice === noticeText.notAnEntry, `outside an entry: "${outside.notice}"`);
    await open("macros/upper_status.sql");
    const macro = await waitDocs((s) => s.notice !== "" && s.notice !== noticeText.notAnEntry, "the tab to follow the macro");
    check(macro.notice === noticeText.notAModel, `on a macro: "${macro.notice}"`);
    check(macro.buttons.includes("Go to File…"), `buttons ${JSON.stringify(macro.buttons)}`);
    // dbt_project.yml is YAML and no properties file: the tab says it is no model, not where to put the cursor.
    const back = await open(YML);
    back.selection = new vscode.Selection(0, 0, 0, 0);
    await waitDocs((s) => s.notice === noticeText.notAnEntry, "the tab to follow the properties file again");
    await open("dbt_project.yml");
    const project = await waitDocs((s) => s.notice === noticeText.notAModel, "the tab to follow dbt_project.yml");
    return { entry: entry.counter, outside: outside.notice, macro: macro.notice, project: project.notice, shot: await docsShot("authoring 6 dbt_project.yml in the Documentation tab") };
  });

  await step("authoring 7: Discard drops a draft, and a draft typed on one model is there when you come back to it", async () => {
    await showDocsOf(MODEL, (s) => s.model === "customer_orders");
    await docsReplace("Description of loaded_at", "When the row was loaded");
    const typed = await docsState();
    check(typed.buttons.includes("Discard") && typed.buttons.includes("Save 1 description"), `buttons ${JSON.stringify(typed.buttons)}`);
    check(await clickDocsButton("Discard"), "no Discard button");
    const dropped = await waitDocs((s) => s.fields["Description of loaded_at"] === "", "the draft to go");
    check(!dropped.buttons.includes("Discard") && !dropped.buttons.some((text) => text.startsWith("Save ")), `buttons ${JSON.stringify(dropped.buttons)}`);
    check(read(YML) === afterFive, "Discard wrote something");
    // A draft stays with its model: the other model has its own, and this one is there on the way back.
    await docsReplace("Description of loaded_at", "When the row was loaded");
    await showDocsOf("models/staging/stg_orders.sql", (s) => s.model === "stg_orders");
    const other = await docsState();
    check(other.fields["Description of status"] === "" && !other.buttons.includes("Discard"), `stg_orders shows ${JSON.stringify(other.buttons)}`);
    const back = await showDocsOf(MODEL, (s) => s.model === "customer_orders" && s.fields["Description of loaded_at"] === "When the row was loaded");
    check(back.buttons.includes("Discard") && back.buttons.includes("Save 1 description"), `buttons ${JSON.stringify(back.buttons)}`);
    check(await clickDocsButton("Discard"), "no Discard button");
    await waitDocs((s) => s.fields["Description of loaded_at"] === "", "the draft to go");
    return { before: typed.buttons, after: back.buttons };
  });

  await step("authoring 8: a properties file that is open with changes of your own gets the description, and is not saved for you", async () => {
    const ed = await open(YML);
    const onDisk = read(YML);
    await vscode.commands.executeCommand("dbtS2.showDocs");
    const inside = ed.document.getText().split("\n").findIndex((line) => line.includes("name: order_count"));
    ed.selection = new vscode.Selection(inside, 8, inside, 8);
    await waitDocs((s) => s.model === "customer_orders", "the tab to show the entry the cursor is in");
    await ed.edit((edit) => edit.insert(new vscode.Position(ed.document.lineCount, 0), "# mine\n"));
    check(ed.document.isDirty, "the file is not dirty after the edit of your own");
    try {
      await docsReplace("Description of loaded_at", "When the row was loaded");
      await docsSaveKey();
      const state = await waitDocs((s) => s.live.startsWith(wrote(1)), `the tab to say "${wrote(1)}"`);
      const text = ed.document.getText();
      check(text.includes("When the row was loaded") && text.includes("# mine\n"), `the editor holds\n${text}`);
      check(ed.document.isDirty, "the file was saved over your own changes");
      check(read(YML) === onDisk, "the file on disk changed: your own, unsaved changes were saved for you");
      check(state.live.includes("customer_orders.yml had changes of your own, so it is not saved"), `the tab does not say the file is left unsaved: ${state.live}`);
      return { live: state.live, shot: await docsShot("authoring 8 the tab after a save into a file with changes of your own") };
    } finally {
      await vscode.window.showTextDocument(ed.document, { viewColumn: vscode.ViewColumn.One, preview: false });
      await focusEditor();
      await vscode.commands.executeCommand("workbench.action.files.revert");
      await waitFor(() => (ed.document.getText() === onDisk ? true : undefined), 10000, "the file to be as it is on disk");
      await waitDocs((s) => s.fields["Description of loaded_at"] === "", "the tab to follow the file back");
    }
  });

  await step("authoring 9: a model of more than twelve columns has a filter and a toggle, in the Tab order", async () => {
    const lines = Array.from({ length: 14 }, (_, n) => `    ${n + 1} as c${String(n + 1).padStart(2, "0")}`);
    fs.writeFileSync(here(WIDE), `select\n${lines.join(",\n")}\n`);
    await ready(7);
    try {
      const state = await showDocsOf(WIDE, (s) => s.model === "wide_orders" && s.counter !== "");
      check(state.counter === "0 of 14 columns described", `the counter reads "${state.counter}"`);
      await docsFromTop();
      const order = [];
      for (let at = 0; at < 5; at++) {
        await cdp.press("Tab", "Tab", 9);
        await sleep(100);
        order.push(await docsActive());
      }
      const expected = ["wide_orders", "Model description", "Filter columns", "Not described only", "Description of c01"];
      check(JSON.stringify(order) === JSON.stringify(expected), `Tab moved through ${JSON.stringify(order)}`);
      await docsFocusField("Filter columns");
      await cdp.type("c1");
      const filtered = await waitDocs((s) => s.shown === "5 of 14 columns shown", "the filter to count 5 of 14");
      check(await inDocs("(d) => { d.querySelector('button.chip').click(); return true; }"), "no toggle");
      const toggled = await waitDocs((s) => s.toggle === "true", "the toggle to be pressed");
      return { order, filter: filtered.shown, toggle: toggled.toggle, shot: await docsShot("authoring 9 filter and toggle on a wide model") };
    } finally {
      await vscode.commands.executeCommand("workbench.action.closeActiveEditor");
      fs.rmSync(here(WIDE), { force: true });
      await ready(6);
    }
  });

  await step("authoring 10: the Documentation tab's content security policy holds", async () => {
    const id = await docsTargetId();
    check(id, "no Documentation webview");
    const msgs = (await cdp.messages((t) => t.id === id)) ?? [];
    const csp = msgs.filter((m) => /Content Security Policy|Refused to/i.test(m));
    const errors = msgs.filter((m) => /^(error|exception)/.test(m));
    fs.writeFileSync(path.join(OUT, "docs-console.txt"), msgs.join("\n"));
    check(csp.length === 0, `CSP violations: ${csp.slice(0, 3).join(" / ")}`);
    // The policy is there, and it is a closed one: a script that the page did not carry does not run.
    const policy = await inDocs("(d) => d.querySelector('meta[http-equiv=\"Content-Security-Policy\"]')?.content ?? ''");
    check(/default-src 'none'/.test(policy) && /script-src 'nonce-/.test(policy), `policy "${policy}"`);
    check(!/unsafe-inline|unsafe-eval|\*/.test(policy.replace(/https:\/\/\*\.vscode-cdn\.net/g, "")), `policy "${policy}" allows more than the page needs`);
    const ran = await inDocs(`(d) => {
      const window = d.defaultView;
      const script = d.createElement('script');
      script.textContent = 'window.__injected = true';
      d.head.appendChild(script);
      let evaluated = false;
      try { evaluated = window.eval('1 + 1') === 2; } catch {}
      return { inline: window.__injected === true, evaluated };
    }`);
    check(ran && ran.inline === false && ran.evaluated === false, `the page ran what it did not carry: ${JSON.stringify(ran)}`);
    // The reading of the console is no blind one: it sees the policy refuse the script that was just tried.
    const refused = ((await cdp.messages((t) => t.id === id)) ?? []).filter((m) => /Content Security Policy|Refused to/i.test(m));
    check(refused.length > 0, "the console of the tab shows no refusal for the script the probe injected: the check above reads nothing");
    return { consoleMessages: msgs.length, errors: errors.slice(0, 5), policy, refusedByProbe: refused.length };
  });

  await step("authoring 11: the editor's context menu offers the documentation for a .sql and a .yml of the project, and for no scratch SQL", async () => {
    await open(MODEL);
    const sql = await editorMenuLabels();
    for (const label of ["Show Documentation", "Copy Model Name", "Convert to dbt Model"]) check(sql.includes(label), `${MODEL}: no "${label}" in ${JSON.stringify(sql)}`);
    await open(YML);
    const yml = await editorMenuLabels();
    check(yml.includes("Show Documentation"), `${YML}: no "Show Documentation" in ${JSON.stringify(yml)}`);
    for (const label of ["Copy Model Name", "Convert to dbt Model", "Refactor File"]) check(!yml.includes(label), `${YML} offers "${label}"`);
    const doc = await scratchSql("select order_id from raw_shop.orders where amount > 0;");
    try {
      const scratch = await editorMenuLabels();
      check(scratch.includes("Convert to dbt Model"), `scratch SQL: no "Convert to dbt Model" in ${JSON.stringify(scratch)}`);
      for (const label of ["Show Documentation", "Copy Model Name", "Refactor File"]) check(!scratch.includes(label), `scratch SQL offers "${label}"`);
      // The tab follows: scratch SQL has no model to document, and offers the way to make one.
      await vscode.commands.executeCommand("dbtS2.showDocs");
      const notice = await waitDocs((s) => s.notice === noticeText.scratch, "the tab to say that scratch SQL is no model");
      check(notice.buttons.includes("Convert to dbt Model"), `buttons ${JSON.stringify(notice.buttons)}`);
      return { sql, yml, scratch, shot: await docsShot("authoring 11 scratch SQL in the Documentation tab") };
    } finally {
      await dropScratch(doc);
      await vscode.commands.executeCommand("workbench.action.closeAllEditors");
      fs.rmSync(here(YML), { force: true });
    }
  });

  await step("authoring 12: a source() that nothing declares: the project cannot be read, Add Missing Sources lists it, and declaring it reads the project again", async () => {
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    const uri = fileUri(STG_PAYMENTS);
    fs.writeFileSync(here(STG_PAYMENTS), "select payment_id, order_id, amount\nfrom {{ source('shop', 'payments') }}\n");
    await open(STG_PAYMENTS);
    await waitFor(() => (phase() === "stale" ? true : undefined), 60000, "the project to be out of date");
    const status = await waitFor(async () => {
      const text = await statusBarText();
      return /out of date/.test(text) ? text : undefined;
    }, 10000, "the status bar to say out of date");
    const problem = await waitFor(
      () => vscode.languages.getDiagnostics(uri).find((d) => d.message.startsWith("Source 'shop.payments' not found in project.")),
      20000,
      "the problem on the source call",
    );
    await vscode.commands.executeCommand("dbtS2.addMissingSources");
    const title = changesGolden("declare sources", 0).replace("raw.invoices", "shop.payments");
    const tab = await waitSources((s) => s.planTitle === title, "the Sources tab with the plan of shop.payments", 30000);
    check(tab.title === "Missing sources" && tab.counter === "1 of 1 table ticked", `the tab reads "${tab.title}", "${tab.counter}"`);
    check(tab.groups.length === 1, `groups ${JSON.stringify(tab.groups)}`);
    const [group] = tab.groups;
    check(group.source === "shop" && group.kind === "source() not declared" && group.file === "models/sources.yml", `group ${JSON.stringify(group)}`);
    check(JSON.stringify(group.rows) === JSON.stringify([{ name: "payments", read: "stg_payments.sql:2", ticked: true }]), `rows ${JSON.stringify(group.rows)}`);
    check(tab.written.includes("+      - name: payments"), `what will be written ${JSON.stringify(tab.written)}`);
    check(tab.written.filter((line) => line.startsWith("+")).length === 1, "one line is added");
    check(tab.buttons.includes("Declare 1 table"), `buttons ${JSON.stringify(tab.buttons)}`);
    check(tab.bold === 0, "the tab draws a project's words as markup");
    const tabShot = await sourcesShot("authoring 12 the missing sources");
    check(!read(SOURCES).includes("payments"), "sources.yml was written before Declare");
    check(!(await previewOpen()), "VS Code's Refactor Preview is open: the tab is the preview");
    check(await clickSourcesButton("Declare 1 table"), "no Declare 1 table button");
    const said = await waitSources((s) => s.live === "Declared shop.payments in models/sources.yml.", "the sentence after the declaration");
    await ready(7);
    check(read(SOURCES) === `${originalSources}      - name: payments\n`, `sources.yml reads\n${read(SOURCES)}`);
    check(!docOf(SOURCES)?.isDirty, "sources.yml is left with unsaved changes");
    return { status, problem: problem.message, title: tab.planTitle, said: said.live, tabShot };
  });

  await step("authoring 13: a table written by hand: the warning, Wrap in source(), Add Missing Sources, and Use source() in 1 model", async () => {
    const uri = fileUri(RAW_READS);
    const written = "select r.refund_id, o.order_id, o.amount\nfrom raw_shop.refunds r\njoin raw_shop.orders o on o.order_id = r.order_id\n";
    fs.writeFileSync(here(RAW_READS), written);
    await ready(8);
    const ed = await open(RAW_READS);
    const warning = await waitFor(() => vscode.languages.getDiagnostics(uri).find((d) => codeOf(d) === "not-a-source"), 30000, "the not-a-source warning");
    check(warning.severity === vscode.DiagnosticSeverity.Warning, `severity ${warning.severity}`);
    check(
      warning.message === "`raw_shop.orders` is a source table of this project. Read it through `{{ source('shop', 'orders') }}`, or dbt does not know this model reads it.",
      `the warning reads "${warning.message}"`,
    );
    check(ed.document.getText(warning.range) === "raw_shop.orders", `the warning is on "${ed.document.getText(warning.range)}"`);
    // A request made while the file is read again can be answered with nothing: asked until it is answered.
    const ask = async () => {
      const found = await vscode.commands.executeCommand("vscode.executeCodeActionProvider", uri, warning.range).then((list) => list, () => []);
      return found.length > 0 ? found : undefined;
    };
    const actions = (await waitFor(ask, 15000, "the code actions on the warning").catch(() => [])) ?? [];
    const wrap = actions.find((a) => a.title === "Wrap in source()");
    check(wrap, `actions ${JSON.stringify(actions.map((a) => a.title))}`);
    const wrapped = [...wrap.edit.entries()].flatMap(([, edits]) => edits.map((edit) => edit.newText));
    check(JSON.stringify(wrapped) === JSON.stringify(["{{ source('shop', 'orders') }}"]), `the fix writes ${JSON.stringify(wrapped)}`);
    // What the model compiles to now, to be compared with what it compiles to once it calls source().
    await vscode.commands.executeCommand("dbtS2.openCompiledSql");
    const compiled = await waitFor(
      () => vscode.workspace.textDocuments.find((d) => d.uri.scheme === "dbt-s2-compiled" && d.getText().includes("refund_id")),
      15000,
      "the compiled SQL",
    );
    const query = (text) => text.replaceAll("`", "").replace(/\s+/g, " ").trim();
    const queryBefore = query(compiled.getText());
    check(queryBefore === "select r.refund_id, o.order_id, o.amount from raw_shop.refunds r join raw_shop.orders o on o.order_id = r.order_id", `compiled before: ${queryBefore}`);
    await vscode.window.showTextDocument(ed.document, vscode.ViewColumn.One);

    await vscode.commands.executeCommand("dbtS2.addMissingSources");
    const title = changesGolden("declare sources", 0).replace("raw.invoices", "shop.refunds");
    const tab = await waitSources((s) => s.planTitle === title, "the Sources tab with the plan of shop.refunds", 30000);
    check(tab.groups.length === 1, `groups ${JSON.stringify(tab.groups)}`);
    const [refunds] = tab.groups;
    // The source's name is suggested, in a field: shop is the one source of raw_shop.
    check(refunds.source === "shop" && refunds.kind === "written by hand" && refunds.file === "models/sources.yml", `group ${JSON.stringify(refunds)}`);
    check(JSON.stringify(refunds.rows) === JSON.stringify([{ name: "refunds", read: "raw_reads.sql:2", ticked: true }]), `rows ${JSON.stringify(refunds.rows)}`);
    const nameShot = await sourcesShot("authoring 13 a table written by hand in the Sources tab");
    await clearNotifications();
    check(await clickSourcesButton("Declare 1 table"), "no Declare 1 table button");
    await waitFor(() => read(SOURCES) === `${originalSources}      - name: payments\n      - name: refunds\n`, 20000, "sources.yml to hold refunds");
    check(!docOf(SOURCES)?.isDirty, "sources.yml is left with unsaved changes");
    const declared = await waitSources((s) => s.live.startsWith("Declared shop.refunds in models/sources.yml."), "the sentence after the declaration");
    check(declared.buttons.includes("Use source() in 1 model"), `buttons ${JSON.stringify(declared.buttons)}`);

    check(await clickSourcesButton("Use source() in 1 model"), "no Use source() in 1 model button");
    const group = await previewGroupedBy("Write ref() and source() in 1 model");
    check(group.includes("Write 2 tables of models/marts/raw_reads.sql as source()"), "the preview does not name the two tables");
    const previewShot = shot("authoring 13 the preview of source() in raw_reads");
    await clearNotifications();
    await vscode.commands.executeCommand("refactorPreview.apply");
    const expected = "select r.refund_id, o.order_id, o.amount\nfrom {{ source('shop', 'refunds') }} r\njoin {{ source('shop', 'orders') }} o on o.order_id = r.order_id\n";
    await waitFor(() => ed.document.getText() === expected, 20000, "the editor to hold source() calls");
    const wroteMessage = await waitNotification((text) => text === "Wrote 2 places as ref() or source() in 1 model.", "the message of the conversion");
    // The same query: the compiled SQL differs in the quoting of the names and in nothing else.
    await waitFor(() => query(compiled.getText()) !== "" && compiled.getText().includes("`raw_shop`"), 20000, "the compiled SQL to follow the conversion");
    check(query(compiled.getText()) === queryBefore, `compiled after: ${query(compiled.getText())}`);
    await ed.document.save();
    await ready(8);
    await vscode.commands.executeCommand("workbench.action.closeEditorsInOtherGroups");
    // Nothing is missing now.
    await vscode.commands.executeCommand("dbtS2.addMissingSources");
    const none = await waitSources((s) => s.none === "Every table the project reads is declared.", "the sentence that no source is missing");
    check(!none.buttons.some((b) => b.startsWith("Declare")), `buttons ${JSON.stringify(none.buttons)}`);
    return { warning: warning.message, said: wroteMessage.text, none: none.none, compiled: queryBefore, nameShot, previewShot };
  });

  await step("authoring 14: the light bulb on a table that nothing declares offers Add as a source, and a hostile argument is never used", async () => {
    const uri = fileUri(LEDGER);
    fs.writeFileSync(here(LEDGER), "select entry_id, amount\nfrom other_db.ledger\n");
    await ready(9);
    const ed = await open(LEDGER);
    const hint = await waitFor(() => vscode.languages.getDiagnostics(uri).find((d) => codeOf(d) === "unknown-table"), 30000, "the unknown-table hint");
    check(hint.severity === vscode.DiagnosticSeverity.Hint, `severity ${hint.severity}`);
    check(ed.document.getText(hint.range) === "other_db.ledger", `the hint is on "${ed.document.getText(hint.range)}"`);
    const actions = await vscode.commands.executeCommand("vscode.executeCodeActionProvider", uri, hint.range);
    const title = changesGolden("declare sources", 7).replace("raw_vault.invoices", "other_db.ledger");
    const add = actions.find((a) => a.title === title);
    check(add, `actions ${JSON.stringify(actions.map((a) => a.title))}`);
    check(add.command?.command === "dbtS2.addSource" && JSON.stringify(add.command.arguments) === JSON.stringify(["other_db.ledger"]), `the action runs ${JSON.stringify(add.command)}`);
    // The light bulb's own argument opens the Sources tab with that table ticked; nothing is written.
    const before = read(SOURCES);
    await vscode.commands.executeCommand(add.command.command, ...add.command.arguments);
    const named = await waitSources((s) => s.groups.some((g) => g.rows.some((r) => r.name === "ledger" && r.ticked)), "the Sources tab with other_db.ledger ticked", 30000);
    const ledger = named.groups.find((g) => g.rows.some((r) => r.name === "ledger"));
    check(ledger.source === "other_db" && ledger.kind === "written by hand", `group ${JSON.stringify(ledger)}`);
    check(named.counter === "1 of 1 table ticked", `counter "${named.counter}"`);
    // An argument that is no database.table of plain names is not used: the tab ticks nothing and waits for a table to be typed.
    const hostile = ["a.b; drop", "x".repeat(5000), "a.b\nc.d"];
    for (const argument of hostile) {
      await vscode.commands.executeCommand("dbtS2.addSource", argument);
      const shown = await waitSources((s) => s.counter === "0 of 1 table ticked", `the tab with nothing ticked, for ${JSON.stringify(argument.slice(0, 20))}`);
      check(shown.groups.every((g) => g.rows.every((r) => !r.ticked)), `rows ${JSON.stringify(shown.groups)}`);
      check(shown.focused === "database.table", `the focus is on "${shown.focused}", not on the field to type a table`);
      check(!shown.groups.some((g) => g.rows.some((r) => r.name.includes("drop") || r.name.includes("xxx"))), "the argument became a row");
    }
    check(read(SOURCES) === before, "sources.yml changed");
    check(!(await previewOpen()), "a preview is open after the hostile arguments");
    return { title, named: ledger, hostile: hostile.map((a) => a.length) };
  });

  await step("authoring 15: Convert to dbt Model on a model, on scratch SQL, and where it refuses", async () => {
    // A model that reads a source table by its name: the preview, then the call.
    fs.writeFileSync(here(HAND), "select order_id\nfrom raw_shop.orders\nwhere amount > 0\n");
    await ready(10);
    const ed = await open(HAND);
    await clearNotifications();
    void vscode.commands.executeCommand("dbtS2.convertToModel", fileUri(HAND));
    await previewGroupedBy("Write 1 table of models/marts/hand_orders.sql as source()");
    await vscode.commands.executeCommand("refactorPreview.apply");
    await waitFor(() => ed.document.getText() === "select order_id\nfrom {{ source('shop', 'orders') }}\nwhere amount > 0\n", 20000, "the editor to hold the source() call");
    const wroteOne = await waitNotification((text) => text === "Wrote 1 table as source().", "the message of the conversion");
    await ed.document.save();
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    fs.rmSync(here(HAND));
    await ready(9);

    // Scratch SQL: the model's text is written where the dialog says, with the call and without the closing `;`.
    const created = "models/marts/paid_orders.sql";
    const doc = await scratchSql("select order_id from raw_shop.orders where amount > 0;");
    await clearNotifications();
    void vscode.commands.executeCommand("dbtS2.convertToModel");
    const dialog = await waitQuickInput("dbt S2: save the model as", "the dialog for the model's file");
    check(dialog.input === here("models/new_model.sql"), `the dialog starts at "${dialog.input}"`);
    const dialogShot = shot("authoring 15 the dialog for the model's file");
    await cdp.press("a", "KeyA", 65, CTRL);
    await cdp.type(here(created));
    // Enter before the box holds the whole path saves under another name, or nothing: on a busy machine the keys arrive late.
    await waitFor(async () => ((await quickInputShown())?.input === here(created) ? true : undefined), 10000, "the dialog to hold the typed path");
    await cdp.press("Enter", "Enter", 13);
    await waitFor(() => fs.existsSync(here(created)), 15000, `${created} to exist`);
    const text = read(created);
    check(text.includes("{{ source('shop', 'orders') }}") && !text.includes(";"), `${created} reads ${JSON.stringify(text)}`);
    await waitFor(() => vscode.window.activeTextEditor?.document.uri.fsPath === here(created), 10000, `${created} to be open`);
    const made = await waitNotification((text) => text.startsWith("Created paid_orders.sql."), "the message that the model was created");
    await dropScratch(doc);
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    fs.rmSync(here(created));
    await ready(9);

    // What is not a model: refused, with the sentence of the golden.
    const refused = [];
    for (const [sql, sentence] of [
      ["select order_id from raw_shop.orders; select 2 from raw_shop.orders", refusals[1]],
      ["insert into raw_shop.orders select * from raw_shop.customers", refusals[2]],
    ]) {
      const bad = await scratchSql(sql);
      await clearNotifications();
      await vscode.commands.executeCommand("dbtS2.convertToModel");
      const item = await waitNotification((message) => message === sentence, `"${sentence}"`);
      check(!(await quickInputShown()), "a dialog for a file was asked although the SQL was refused");
      refused.push(item.text);
      await dropScratch(bad);
    }

    // A table the project does not have: said at the end of the sentence, with the way to declare it.
    await open(LEDGER);
    await clearNotifications();
    void vscode.commands.executeCommand("dbtS2.convertToModel", fileUri(LEDGER));
    const unknown = await waitNotification((message) => message.endsWith("1 table is not in the project: other_db.ledger."), "the sentence about the table that is not in the project");
    check(unknown.buttons.includes("Add as Sources…"), `buttons ${JSON.stringify(unknown.buttons)}`);
    const sentenceShot = shot("authoring 15 a table the project does not have");
    check(await clickNotificationButton("Add as Sources…"), "no Add as Sources… button");
    const waiting = await waitSources((s) => s.banners.includes("Convert to dbt Model goes on once these tables are declared."), "the Sources tab waiting for the declaration", 30000);
    check(waiting.groups.some((g) => g.rows.some((r) => r.name === "ledger" && r.ticked)), `rows ${JSON.stringify(waiting.groups)}`);
    check(waiting.buttons.includes("Cancel"), `buttons ${JSON.stringify(waiting.buttons)}`);
    const waitingShot = await sourcesShot("authoring 15 the Sources tab waits for Convert to dbt Model");
    const before = read(SOURCES);
    check(await clickSourcesButton("Cancel"), "no Cancel button");
    await waitSources((s) => !s.banners.some((b) => b.startsWith("Convert to dbt Model")) && !s.buttons.includes("Cancel"), "the tab to wait no more");
    check(read(SOURCES) === before, "sources.yml changed after Cancel");
    return { wroteOne: wroteOne.text, made: made.text, refused, unknown: unknown.text, dialogShot, sentenceShot, waitingShot };
  });

  await step("authoring 16: the models and sources of the steps before are put back", async () => {
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    for (const file of [STG_PAYMENTS, RAW_READS, LEDGER]) fs.rmSync(here(file), { force: true });
    await ready(6);
    check(read(SOURCES) === `${originalSources}      - name: payments\n      - name: refunds\n`, "sources.yml is not what the two declarations made of it");
    return { models: models() };
  });

  // ---- the project commands, with a stand-in for dbt ----

  const standin = process.env.E2E_STANDIN_DIR;
  const calls = () => {
    try {
      return fs.readFileSync(path.join(standin, "calls.log"), "utf8").split("\n").filter(Boolean);
    } catch {
      return [];
    }
  };
  const forgetCalls = () => fs.rmSync(path.join(standin, "calls.log"), { force: true });
  const docsServers = () => vscode.tasks.taskExecutions.filter((e) => e.task.definition.command === "openDocs");
  const stopDocsServers = async () => {
    for (const execution of docsServers()) execution.terminate();
    await waitFor(() => (docsServers().length === 0 ? true : undefined), 15000, "the docs server to end");
    await sleep(500);
  };
  const browserPages = async () => (await cdp.targets()).filter((t) => t.type === "page" && /^http:\/\/127\.0\.0\.1:\d+\//.test(t.url)).map((t) => t.url);
  const askClean = async () => {
    const done = vscode.commands.executeCommand("dbtS2.cleanProject");
    const question = await waitFor(questionShown, 20000, "the question before dbt clean");
    return { done, question };
  };
  /** A setting that the server reads: the server restarts, and the project is read again. */
  async function serverSetting(key, value) {
    let restarted = false;
    const sub = api.projects.onDidChange((s) => {
      if (s && !s.status) restarted = true;
    });
    try {
      await dbtConfig().update(key, value, vscode.ConfigurationTarget.Workspace);
      await waitFor(() => restarted, 15000, "the server to restart");
      await waitFor(() => (phase() === "ready" ? true : undefined), 90000, "ready after the restart");
    } finally {
      sub.dispose();
    }
  }
  const BUILD_ARG = "--e2e-build-arg";

  await step("authoring 17: Clean Project asks what it will delete; no runs nothing; yes runs dbt clean with no build argument", async () => {
    check(standin, "E2E_STANDIN_DIR is not set: the stand-in dbt is not there (scripts/e2e.sh authoring)");
    check(dbtConfig().get("dbt.path") === path.join(standin, "dbt"), `dbtS2.dbt.path is "${dbtConfig().get("dbt.path")}"`);
    forgetCalls();
    await open(MODEL);
    await setBuildArgs([BUILD_ARG]);
    try {
      check(JSON.stringify(dbtConfig().get("dbt.buildArgs")) === JSON.stringify([BUILD_ARG]), "dbtS2.dbt.buildArgs is not set");
      const generic = runningGolden("project commands", 4).replace(" shop?", " style_vault?");
      const named = runningGolden("project commands", 2).replace(" shop?", " style_vault?");
      const first = await askClean();
      check(first.question.text === generic, `the question reads "${first.question.text}"`);
      check(JSON.stringify(first.question.buttons) === JSON.stringify(["Cancel", "Clean Project"]), `buttons ${JSON.stringify(first.question.buttons)}`);
      const genericShot = shot("authoring 17 the question when no folder is named");
      check(await clickDialogButton("Cancel"), "no Cancel button");
      await first.done;
      await sleep(1500);
      check(calls().length === 0, `dbt ran after a no: ${JSON.stringify(calls())}`);
      // The project names the folders it cleans: the question names them.
      fs.appendFileSync(here("dbt_project.yml"), 'clean-targets: ["target", "dbt_packages"]\n');
      const second = await waitFor(async () => {
        const attempt = await askClean();
        if (attempt.question.text === named) return attempt;
        await clickDialogButton("Cancel");
        await attempt.done;
        await sleep(1000);
        return undefined;
      }, 40000, `the question "${named}"`);
      const namedShot = shot("authoring 17 the question when the folders are named");
      check(calls().length === 0, `dbt ran before the yes: ${JSON.stringify(calls())}`);
      check(await clickDialogButton("Clean Project"), "no Clean Project button");
      await second.done;
      check(JSON.stringify(calls()) === JSON.stringify(["clean"]), `dbt was started as ${JSON.stringify(calls())}`);
      return { generic: first.question.text, named: second.question.text, calls: calls(), genericShot, namedShot };
    } finally {
      fs.writeFileSync(here("dbt_project.yml"), originalProject);
      await setBuildArgs(undefined);
      await sleep(500);
    }
  });

  await step("authoring 18: with dbtS2.profilesDir set, dbt clean and dbt docs generate carry --profiles-dir and no build argument", async () => {
    forgetCalls();
    await setBuildArgs([BUILD_ARG]);
    await serverSetting("profilesDir", "${workspaceFolder}");
    try {
      check(JSON.stringify(dbtConfig().get("dbt.buildArgs")) === JSON.stringify([BUILD_ARG]), "dbtS2.dbt.buildArgs is not set");
      await open(MODEL);
      const first = await askClean();
      check(await clickDialogButton("Clean Project"), "no Clean Project button");
      await first.done;
      await clearNotifications();
      // Not awaited: the command ends when the message after the run is answered.
      void vscode.commands.executeCommand("dbtS2.generateDocs");
      const said = await waitNotification((text) => text === "The docs of style_vault are generated.", "the message that the docs are generated");
      check(said.buttons.includes("Open dbt Docs"), `buttons ${JSON.stringify(said.buttons)}`);
      check(JSON.stringify(calls()) === JSON.stringify(["clean --profiles-dir .", "docs generate --profiles-dir ."]), `dbt was started as ${JSON.stringify(calls())}`);
      check(fs.existsSync(here("target/info_schema/v1")), "the stand-in made no target/info_schema/v1");
      await clearNotifications();
      return { calls: calls(), said: said.text };
    } finally {
      await serverSetting("profilesDir", undefined);
      await setBuildArgs(undefined);
      await clearNotifications();
    }
  });

  await step("authoring 19: a dbt that fails is said in one sentence, releases the project, and no docs server follows a docs generate that failed", async () => {
    const failing = (name) => path.join(standin, `fail-${name}`);
    forgetCalls();
    await open(MODEL);
    fs.writeFileSync(failing("clean"), "");
    try {
      await clearNotifications();
      const failed = await askClean();
      check(await clickDialogButton("Clean Project"), "no Clean Project button");
      await failed.done;
      const sentence = runningGolden("project commands", 5);
      const said = await waitNotification((text) => text === sentence, `"${sentence}"`);
      check(JSON.stringify(calls()) === JSON.stringify(["clean"]), `dbt was started as ${JSON.stringify(calls())}`);
      // The project is free again: the next one runs.
      fs.rmSync(failing("clean"));
      const again = await askClean();
      check(await clickDialogButton("Clean Project"), "no Clean Project button the second time");
      await again.done;
      check(JSON.stringify(calls()) === JSON.stringify(["clean", "clean"]), `dbt was started as ${JSON.stringify(calls())}`);
      // A docs generate that fails: Open dbt Docs goes no further.
      fs.rmSync(here("target"), { recursive: true, force: true });
      fs.writeFileSync(failing("docs-generate"), "");
      forgetCalls();
      await clearNotifications();
      void vscode.commands.executeCommand("dbtS2.openDocs");
      await waitNotification((text) => text.startsWith("dbt has not written the docs of style_vault"), "the offer to generate the docs");
      check(await clickNotificationButton("Generate dbt Docs"), "no Generate dbt Docs button");
      const generate = await waitNotification((text) => text === "Generate dbt Docs failed: dbt ended with exit code 1. Its output is in the terminal.", "the sentence that docs generate failed");
      await sleep(1500);
      check(JSON.stringify(calls()) === JSON.stringify(["docs generate"]), `dbt was started as ${JSON.stringify(calls())}`);
      check(docsServers().length === 0, "a docs server was started after the failed docs generate");
      return { clean: said.text, generate: generate.text, shot: shot("authoring 19 a docs generate that failed") };
    } finally {
      fs.rmSync(failing("clean"), { force: true });
      fs.rmSync(failing("docs-generate"), { force: true });
      await clearNotifications();
    }
  });

  await step("authoring 20: Open dbt Docs offers to generate the docs first, then serves them once, in an editor tab", async () => {
    fs.rmSync(here("target"), { recursive: true, force: true });
    forgetCalls();
    await setBuildArgs([BUILD_ARG]);
    await open(MODEL);
    await clearNotifications();
    void vscode.commands.executeCommand("dbtS2.openDocs");
    const offer = await waitNotification((text) => text === "dbt has not written the docs of style_vault into its target folder yet. Generate them first?", "the offer to generate the docs");
    check(offer.buttons.includes("Generate dbt Docs"), `buttons ${JSON.stringify(offer.buttons)}`);
    check(calls().length === 0, `dbt ran before the yes: ${JSON.stringify(calls())}`);
    check(await clickNotificationButton("Generate dbt Docs"), "no Generate dbt Docs button");
    const serve = "docs serve --host 127.0.0.1 --port 8580 --no-open";
    await waitFor(() => (calls().includes(serve) ? true : undefined), 60000, "dbt docs serve to be started");
    check(JSON.stringify(calls()) === JSON.stringify(["docs generate", serve]), `dbt was started as ${JSON.stringify(calls())}`);
    check(fs.existsSync(here("target/info_schema/v1")), "no target/info_schema/v1");
    const pages = await waitFor(async () => {
      const found = await browserPages();
      return found.includes("http://127.0.0.1:8580/") ? found : undefined;
    }, 30000, "a browser tab on http://127.0.0.1:8580/");
    const tab = vscode.window.tabGroups.all.flatMap((g) => g.tabs).find((t) => t.label.includes("dbt docs stand-in") || t.label.includes("127.0.0.1:8580"));
    await sleep(800);
    return { calls: calls(), pages, tab: tab?.label, servers: docsServers().length, shot: shot("authoring 20 the docs in an editor tab") };
  });

  await step("authoring 21: a second Open dbt Docs starts no second server, and shows the one that runs, whatever dbtS2.docs.port says now", async () => {
    const before = calls().length;
    check(docsServers().length === 1, `${docsServers().length} docs servers run`);
    void vscode.commands.executeCommand("dbtS2.openDocs");
    await sleep(2500);
    check(calls().length === before && docsServers().length === 1, `a second server was started: ${JSON.stringify(calls())}`);
    // The setting changed while the server runs: the tab shows the server that runs, on its own port.
    await dbtConfig().update("docs.port", 8581, vscode.ConfigurationTarget.Workspace);
    try {
      void vscode.commands.executeCommand("dbtS2.openDocs");
      await sleep(3000);
      const now = await browserPages();
      check(!now.includes("http://127.0.0.1:8581/"), `a tab shows http://127.0.0.1:8581/, where nothing runs: ${JSON.stringify(now)}`);
      check(calls().length === before && docsServers().length === 1, `a second server was started: ${JSON.stringify(calls())}`);
      return { tabs: now, shot: shot("authoring 21 the tab after the port changed") };
    } finally {
      await dbtConfig().update("docs.port", undefined, vscode.ConfigurationTarget.Workspace);
    }
  });

  await step("authoring 22: with dbtS2.docs.port set, dbt docs serve gets it, and the tab is on it", async () => {
    await stopDocsServers();
    forgetCalls();
    await dbtConfig().update("docs.port", 8581, vscode.ConfigurationTarget.Workspace);
    try {
      void vscode.commands.executeCommand("dbtS2.openDocs");
      const serve = "docs serve --host 127.0.0.1 --port 8581 --no-open";
      await waitFor(() => (calls().includes(serve) ? true : undefined), 30000, "dbt docs serve to be started on port 8581");
      check(JSON.stringify(calls()) === JSON.stringify([serve]), `dbt was started as ${JSON.stringify(calls())}`);
      await waitFor(async () => ((await browserPages()).includes("http://127.0.0.1:8581/") ? true : undefined), 30000, "a browser tab on http://127.0.0.1:8581/");
      return { calls: calls() };
    } finally {
      await dbtConfig().update("docs.port", undefined, vscode.ConfigurationTarget.Workspace);
      await stopDocsServers();
    }
  });

  await step("authoring 23: a docs server that ends at once is said, with the terminal as the place to look", async () => {
    forgetCalls();
    await setBuildArgs(undefined);
    fs.writeFileSync(path.join(standin, "serve-exits"), "");
    try {
      await clearNotifications();
      void vscode.commands.executeCommand("dbtS2.openDocs");
      const sentence = "dbt docs serve ended before it answered at http://127.0.0.1:8580/. Its output is in the terminal.";
      const said = await waitNotification((text) => text === sentence, `"${sentence}"`);
      check(calls().length === 1 && calls()[0] === "docs serve --host 127.0.0.1 --port 8580 --no-open", `dbt was started as ${JSON.stringify(calls())}`);
      check(docsServers().length === 0, "a docs server is still on");
      return { said: said.text, shot: shot("authoring 23 the docs server that ended") };
    } finally {
      fs.rmSync(path.join(standin, "serve-exits"), { force: true });
      await stopDocsServers();
    }
  });

  await step("authoring 24: something else answers at the address: Open dbt Docs says so, starts nothing, and opens it on request", async () => {
    forgetCalls();
    await open(MODEL);
    check(fs.existsSync(here("target/info_schema/v1")), "the docs are not generated: the question would be another one");
    const other = http.createServer((request, response) => response.end("not dbt"));
    await new Promise((resolve, reject) => other.once("error", reject).listen(8580, "127.0.0.1", resolve));
    try {
      await clearNotifications();
      const tabs = (await browserPages()).length;
      void vscode.commands.executeCommand("dbtS2.openDocs");
      const sentence = "Something already answers at http://127.0.0.1:8580/, and dbt S2 did not start it in this window. Open it, or set another port in dbtS2.docs.port.";
      const warning = await waitNotification((text) => text === sentence, `"${sentence}"`);
      check(warning.buttons.includes("Open It"), `buttons ${JSON.stringify(warning.buttons)}`);
      check(calls().length === 0 && docsServers().length === 0, `a docs server was started: ${JSON.stringify(calls())}`);
      check(await clickNotificationButton("Open It"), "no Open It button");
      await waitFor(async () => ((await browserPages()).length > tabs ? true : undefined), 20000, "a browser tab on the server that answers");
      return { warning: warning.text, shot: shot("authoring 24 something else answers at the address") };
    } finally {
      other.closeAllConnections?.();
      await new Promise((resolve) => other.close(resolve));
    }
  });

  await step("authoring 25: the Command Palette offers the new commands, and Bookmark Query only when the Results panel has a result", async () => {
    const paletteLabels = async (query) => {
      await vscode.commands.executeCommand("workbench.action.showCommands");
      await waitFor(async () => ((await quickPickShown())?.rows.length ? true : undefined), 10000, "the command palette");
      await cdp.type(query);
      await sleep(1200);
      const labels = ((await quickPickShown())?.rows ?? []).map((r) => r.label);
      await escape();
      return labels;
    };
    await open(MODEL);
    const offered = {};
    for (const name of ["Show Documentation", "Add Missing Sources", "Add Source…", "Convert to dbt Model", "Clean Project", "Generate dbt Docs", "Open dbt Docs", "Copy Model Name", "Show Bookmarks"]) {
      const labels = await paletteLabels(`dbt S2: ${name}`);
      check(labels.includes(`dbt S2: ${name}`), `the palette lists ${JSON.stringify(labels)} for "${name}"`);
      offered[name] = true;
    }
    const bookmarks = await paletteLabels("dbt S2: Bookmark");
    check(bookmarks.includes("dbt S2: Show Bookmarks"), `the palette lists ${JSON.stringify(bookmarks)}`);
    check(!bookmarks.includes("dbt S2: Bookmark Query"), `Bookmark Query is offered with no result: ${JSON.stringify(bookmarks)}`);
    return { offered: Object.keys(offered).length, bookmarks, shot: shot("authoring 25 the palette on Bookmark") };
  });

  await step("authoring 26: the project is as it began, but for the two sources", async () => {
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    const skip = new Set(["target", "logs", ".vscode", "dbt_packages"]);
    const files = (base, dir = base) =>
      fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
        if (skip.has(entry.name)) return [];
        const full = path.join(dir, entry.name);
        return entry.isDirectory() ? files(base, full) : [path.relative(base, full)];
      });
    const now = files(root()).sort();
    const began = files(STYLE_VAULT).sort();
    check(JSON.stringify(now) === JSON.stringify(began), `files now ${JSON.stringify(now)}, at the start ${JSON.stringify(began)}`);
    const differ = began.filter((file) => fs.readFileSync(here(file), "utf8") !== fs.readFileSync(path.join(STYLE_VAULT, file), "utf8"));
    check(JSON.stringify(differ) === JSON.stringify([SOURCES]), `files that differ: ${JSON.stringify(differ)}`);
    check(docsServers().length === 0, "a docs server is left running");
    return { files: now.length, differ };
  });
}

async function run() {
  fs.mkdirSync(OUT, { recursive: true });
  facts.vscode = vscode.version;

  if (SCENARIO === "download") {
    await downloadChecks();
    return finish();
  }

  await step("activation and the status bar reaching ready", async () => {
    const ext = vscode.extensions.getExtension("jimvekemans.dbt-s2");
    check(ext, "the extension is not installed");
    api = ext.isActive ? ext.exports : await ext.activate();
    check(api?.projects, "the extension exports no API");
    if (SCENARIO === "editor") {
      // With two projects, each starts when one of its files opens.
      const first = path.join(vscode.workspace.workspaceFolders[0].uri.fsPath, "one/models/staging/stg_customer_names.sql");
      await vscode.window.showTextDocument(await vscode.workspace.openTextDocument(first));
    }
    await waitFor(() => server(), 20000, "a project");
    const wanted = SCENARIO === "packages" ? ["packagesMissing", "ready"] : ["ready"];
    await waitFor(() => wanted.includes(phase()), 180000, `phase ${wanted.join(" or ")}`);
    facts.timeToReadyMs = Date.now() - T0;
    facts.models = server().status.models;
    facts.tracedShare = server().status.tracedShare;
    facts.placeholders = server().status.placeholders.length;
    await waitFor(async () => /dbt S2/.test(await statusBarText()), 5000, "the status bar item");
    await sleep(1000);
    facts.statusBar = await statusBarText();
    facts.startupNotifications = await notifications();
    return { status: facts.statusBar, timeToReadyMs: facts.timeToReadyMs, shot: shot("ready") };
  });
  if (!api) return finish();

  if (SCENARIO === "packages") {
    await packagesChecks();
  } else if (SCENARIO === "editor") {
    await editorChecks();
  } else {
    for (const file of (process.env.E2E_SCENES ?? "").split(":").filter(Boolean)) {
      await runScene(JSON.parse(fs.readFileSync(file, "utf8")));
    }
    if (SCENARIO === "mini") await syntheticChecks();
    if (SCENARIO === "live") await liveChecks();
    if (SCENARIO === "lint") await lintChecks();
    if (SCENARIO === "language") await languageChecks();
    if (SCENARIO === "typing") await typingChecks();
    if (SCENARIO === "completion") await completionChecks();
    if (SCENARIO === "reading") {
      await readingChecks();
      await readingHoverChecks();
      await readingBeforeSqlFolds();
    }
    if (SCENARIO === "format") await formatChecks();
    if (SCENARIO === "rename") await renameChecks();
    if (SCENARIO === "style") await styleChecks();
    if (SCENARIO === "authoring") await authoringChecks();
    if (SCENARIO === "running") await runningChecks();
    if (SCENARIO === "corpus") await corpusChecks();
  }
  return finish();
}

function finish() {
  facts.totalMs = Date.now() - T0;
  flush();
  const failed = results.filter((r) => !r.ok);
  say(`[e2e] ${results.length - failed.length}/${results.length} steps passed`);
  if (failed.length > 0) throw new Error(`${failed.length} step(s) failed: ${failed.map((f) => f.step).join("; ")}`);
}

module.exports = { run };
