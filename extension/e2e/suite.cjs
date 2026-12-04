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
  console.log(`[e2e] ${name}`);
  try {
    const detail = await fn();
    results.push({ step: name, ok: true, ms: Date.now() - started, detail });
  } catch (error) {
    results.push({ step: name, ok: false, ms: Date.now() - started, detail: error.message, shot: shot(`FAIL ${name}`) });
    console.log(`[e2e]   FAILED: ${error.message}`);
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
  }
  return finish();
}

function finish() {
  facts.totalMs = Date.now() - T0;
  flush();
  const failed = results.filter((r) => !r.ok);
  console.log(`[e2e] ${results.length - failed.length}/${results.length} steps passed`);
  if (failed.length > 0) throw new Error(`${failed.length} step(s) failed: ${failed.map((f) => f.step).join("; ")}`);
}

module.exports = { run };
