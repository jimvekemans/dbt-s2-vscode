// End-to-end checks, run inside the extension host of a real VS Code by e2e/launch.mjs.
// Every step records a verdict in results.json and takes a full-screen screenshot.

const vscode = require("vscode");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync, execSync } = require("node:child_process");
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

async function clearNotifications() {
  await vscode.commands.executeCommand("notifications.clearAll");
  await sleep(200);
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

async function columnTraceText() {
  return (
    (await cdp.workbench(`(() => {
      const pane = [...document.querySelectorAll('.pane')].find(p => (p.querySelector('.pane-header')?.innerText || '').toUpperCase().includes('COLUMN TRACE'));
      return pane ? (pane.querySelector('.monaco-list-rows')?.innerText || pane.querySelector('.pane-body')?.innerText || '') : '';
    })()`)) ?? ""
  );
}

// ---- editor helpers ------------------------------------------------------------------

async function open(file) {
  const doc = await vscode.workspace.openTextDocument(path.join(root(), file));
  return vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, preview: false });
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
          }, 10000, "Column Trace to fill");
          if (s.expand) {
            await vscode.commands.executeCommand("dbtS2.columnTrace.focus");
            for (let i = 0; i < s.expand; i++) await cdp.press("ArrowRight", "ArrowRight", 39), await sleep(150), await cdp.press("ArrowDown", "ArrowDown", 40);
            await sleep(800);
          }
          await sleep(500);
          const shotName = shot(label);
          const full = await columnTraceText();
          fs.writeFileSync(path.join(OUT, `${slug(label)}.txt`), full);
          for (const want of s.expectContains ?? []) check(full.includes(want), `Column Trace lacks "${want}"`);
          for (const unwanted of s.expectAbsent ?? []) check(!full.includes(unwanted), `Column Trace still shows "${unwanted}"`);
          return { rows: full.split("\n").length, shot: shotName, first: text.split("\n").slice(0, 3) };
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
    await sleep(500);
    await readyIn("one", 9);
    const hover = await hoverAt(renamed, 1, "total_amount");
    check(hover.text.startsWith("**total_amount**"), `hover in the renamed file: ${hover.text.slice(0, 120)}`);
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    await vscode.workspace.fs.rename(vscode.Uri.file(renamed), vscode.Uri.file(totals));
    await readyIn("one", 9);
    return { hover: hover.text.split("\n")[0] };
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
    const diags = await waitFor(() => {
      const d = vscode.languages.getDiagnostics(vscode.Uri.file(envy));
      return d.length > 0 ? d : undefined;
    }, 30000, "a diagnostic on the model");
    await sleep(800);
    const status = projectOf("one").status;
    const shotName = shot("missing env var");
    await vscode.commands.executeCommand("workbench.action.closeAllEditors");
    fs.rmSync(envy);
    await readyIn("one", 9);
    check(diags.some((d) => d.message.includes("E2E_NOT_SET")), `diagnostic: ${diags[0].message}`);
    return { diagnostic: diags[0].message.slice(0, 200), statusMessage: status.message, shot: shotName };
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
const asRun = (text) => text.replaceAll("dbt_s2_dev", LIVE_USER).replaceAll("127.0.0.1:3306", `${LIVE_HOST}:${LIVE_PORT}`);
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
    const tabs = await cdp.workbench("[...document.querySelectorAll('.part.panel .composite-bar .action-item .action-label')].map(e => (e.getAttribute('aria-label') || e.innerText || '').trim())");
    check(tabs.some((t) => t.startsWith("Lineage")) && tabs.some((t) => t.startsWith("Results")), `panel tabs: ${JSON.stringify(tabs)}`);
    await settled();
    return { lenses, header, panelWidth, tabs, shot: shot("4 order_payments rows") };
  });

  await step("5 the trace icon of a column header opens Column Trace on that column", async () => {
    const clicked = await inResults("(d) => { const h = [...d.querySelectorAll('.head-cell')].find(h => h.querySelector('.head-name')?.innerText === 'paid_amount'); const b = h && h.querySelector('.trace-button'); if (!b) return b === null ? 'no icon' : 'no header'; b.click(); return b.getAttribute('title'); }");
    check(clicked === "Trace paid_amount in Column Trace", `the paid_amount header: ${clicked}`);
    const description = await waitFor(
      () => cdp.workbench("(() => { const p = [...document.querySelectorAll('.pane')].find(p => (p.querySelector('.pane-header')?.innerText || '').toUpperCase().includes('COLUMN TRACE')); return p?.querySelector('.pane-header .description')?.innerText || ''; })()").then((d) => (d.includes("paid_amount") ? d : undefined)),
      10000,
      "Column Trace on paid_amount",
    );
    await sleep(800);
    return { description, trace: (await columnTraceText()).slice(0, 300), shot: shot("5 column trace from header") };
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

  await step("10 customer_orders: the table-missing message and command equal the golden", async () => {
    await open("models/marts/customer_orders.sql");
    await previewModelKey();
    const [message, command] = golden("upstream-missing").split("\n");
    const shown = await waitFor(
      () => inResults("(d) => d.querySelector('.problem') ? { message: d.querySelector('.problem p')?.innerText ?? '', command: d.querySelector('.command code')?.innerText ?? '' } : undefined"),
      30000,
      "the table-missing message",
    );
    check(shown.message === message, `message: ${shown.message}`);
    check(shown.command === command, `command: ${shown.command}`);
    const header = await resultsHeader();
    await headerWhole(header);
    await sleep(700);
    return { ...shown, header, shot: shot("10 table missing") };
  });

  await step("11 Open SQL says what would have been sent", async () => {
    check(await clickInResults("Open SQL"), "no Open SQL button");
    const doc = await waitFor(() => vscode.window.visibleTextEditors.map((e) => e.document).find((d) => d.uri.scheme === "dbt-s2-sent"), 10000, "the SQL document");
    const first = doc.getText().split("\n")[0];
    check(first.startsWith("-- This is what would have been sent to the warehouse for customer_orders"), `first line: ${first}`);
    return { firstLine: first, shot: shot("11 open sql") };
  });

  await step("12 Show Statement Log lists what was sent", async () => {
    await vscode.commands.executeCommand("dbtS2.showStatementLog");
    const doc = await waitFor(() => vscode.window.visibleTextEditors.map((e) => e.document).find((d) => d.uri.fsPath.endsWith("statements.sql")), 10000, "the statement log");
    const text = doc.getText();
    check(/information_schema/i.test(text), "the log has no column read from information_schema");
    check(/sleep\(30\)/.test(text), "the log has no preview of slow_orders");
    check(/stg_payments/.test(text), "the log has no preview of order_payments (it reads stg_payments)");
    return { lines: text.split("\n").length, shot: shot("12 statement log") };
  });

  await step("13 Go Offline: 100.0% certain · offline, and the age in the tooltip", async () => {
    await vscode.commands.executeCommand("dbtS2.goOffline");
    const text = await waitFor(async () => {
      const t = await statusBarText();
      return /100\.0% certain · offline/.test(t) ? t : undefined;
    }, 20000, "the status bar to read 100.0% certain · offline");
    const box = await cdp.workbench("(() => { const e = [...document.querySelectorAll('.statusbar-item')].find(e => (e.getAttribute('aria-label') || e.innerText || '').includes('dbt S2')); if (!e) return undefined; const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()");
    check(box, "no status bar item");
    const tooltip = await cdp.hoverText(box.x, box.y, "Source columns as of", 6000);
    const shotName0 = shot("13 offline with kept columns");
    check(tooltip, "the tooltip has no line about the columns' age");
    await cdp.hover(5, 5);
    return { status: text, tooltip, shot: shotName0 };
  });

  await step("14 closing VS Code (checked after exit: no dbt-s2 server left)", async () => ({ servers: api.projects.all().length }));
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

// ---- entry ---------------------------------------------------------------------------

async function run() {
  fs.mkdirSync(OUT, { recursive: true });
  facts.vscode = vscode.version;

  await step("activation and the status bar reaching ready", async () => {
    const ext = vscode.extensions.getExtension("dbt-s2.dbt-s2");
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
