import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AnalysedTexts, compiledViewsToRefresh, outcomeLine } from "../src/analysed";
import { editorOptions, initializationOptions } from "../src/initOptions";
import { filterMatches, PROJECT_YAML_TO_SERVER, routeOf, scratchLine, statementLogsFolder, syncFilters, type DocumentPlace, type ProjectPlace } from "../src/scratch";

// Runs as out/test/typing.test.mjs.
const extensionDir = fileURLToPath(new URL("../../", import.meta.url));

/** Projects in workspace folders; each project's folder is the deepest one holding it. */
function layout(folders: string[], projectDirs: string[]): ProjectPlace[] {
  return projectDirs.map((projectDir) => {
    const holding = folders.filter((f) => projectDir === f || projectDir.startsWith(`${f}/`));
    const folderDir = holding.sort((a, b) => b.length - a.length)[0];
    return { projectDir, folderDir, folderIndex: folders.indexOf(folderDir) };
  });
}

const file = (p: string, languageId = "sql"): DocumentPlace => ({ scheme: "file", file: p, languageId });
const untitled = (languageId: string): DocumentPlace => ({ scheme: "untitled", file: "", languageId });

test("an_untitled_sql_buffer_goes_to_the_first_project", () => {
  const folders = ["/w", "/v"];
  const projects = layout(folders, ["/v/c", "/w/b", "/w/a"]);
  for (const languageId of ["sql", "jinja-sql"]) {
    assert.deepEqual(routeOf(untitled(languageId), projects), { projectDir: "/w/a", scratch: true });
  }
  assert.equal(routeOf(untitled("plaintext"), projects), undefined);
  assert.equal(routeOf(untitled("sql"), []), undefined);
  assert.deepEqual(syncFilters("/w/a", projects, folders).filter((f) => f.scheme === "untitled"), [
    { scheme: "untitled", language: "sql" },
    { scheme: "untitled", language: "jinja-sql" },
  ]);
  assert.equal(syncFilters("/w/b", projects, folders).filter((f) => f.scheme === "untitled").length, 0);
});

test("a_loose_sql_file_goes_to_the_only_project_of_its_folder", () => {
  const one = layout(["/w"], ["/w/shop"]);
  assert.deepEqual(routeOf(file("/w/scratch/try.sql"), one), { projectDir: "/w/shop", scratch: true });
  assert.deepEqual(routeOf(file("/w/try.sql", "jinja-sql"), one), { projectDir: "/w/shop", scratch: true });
  // Not .sql: no one's.
  assert.equal(routeOf(file("/w/notes.md", "markdown"), one), undefined);
  // No project, no server.
  assert.equal(routeOf(file("/w/try.sql"), []), undefined);
});

test("a_loose_file_among_three_projects_goes_to_the_nearest", () => {
  const folders = ["/repo"];
  const projects = layout(folders, ["/repo/shop", "/repo/stock", "/repo/team/finance"]);
  const goes = (path: string) => routeOf(file(path), projects);
  // Beside the projects, or in a folder of its own: the project it shares the most path with.
  assert.deepEqual(goes("/repo/team/checks.sql"), { projectDir: "/repo/team/finance", scratch: true });
  assert.deepEqual(goes("/repo/team/notes/checks.sql"), { projectDir: "/repo/team/finance", scratch: true });
  assert.deepEqual(goes("/repo/team/finance_old/checks.sql"), { projectDir: "/repo/team/finance", scratch: true });
  // Directly in the project's parent folder: the first of the equals.
  assert.deepEqual(goes("/repo/stock_old/checks.sql"), { projectDir: "/repo/shop", scratch: true });
  // Only a name that starts like a project's is no nearer.
  assert.deepEqual(goes("/repo/shop2/checks.sql"), { projectDir: "/repo/shop", scratch: true });
  assert.deepEqual(goes("/repo/stock2/deep/er/checks.sql"), { projectDir: "/repo/shop", scratch: true });
});

test("a_tie_goes_to_the_first_project_in_window_order", () => {
  // Two folders, one project each, the second folder first in the window.
  const folders = ["/v", "/w"];
  const projects = layout(folders, ["/w/b", "/w/a", "/v/c"]);
  assert.deepEqual(routeOf(file("/elsewhere/checks.sql"), projects), { projectDir: "/v/c", scratch: true });
  // In /w, /w/a and /w/b are equally near; a comes before b.
  assert.deepEqual(routeOf(file("/w/notes/checks.sql"), projects), { projectDir: "/w/a", scratch: true });
  // The window's order, not the path's: /w first.
  const reversed = layout(["/w", "/v"], ["/v/c", "/w/b"]);
  assert.deepEqual(routeOf(file("/elsewhere/checks.sql"), reversed), { projectDir: "/w/b", scratch: true });
});

test("a_file_outside_every_folder_goes_to_the_nearest_project", () => {
  const folders = ["/home/me/repo"];
  const projects = layout(folders, ["/home/me/repo/shop", "/home/me/repo/stock"]);
  assert.deepEqual(routeOf(file("/home/me/Downloads/checks.sql"), projects), { projectDir: "/home/me/repo/shop", scratch: true });
  assert.deepEqual(routeOf(file("/tmp/checks.sql", "jinja-sql"), projects), { projectDir: "/home/me/repo/shop", scratch: true });
  // Two projects far apart: the nearer one.
  const apart = layout(["/a/one", "/b/two"], ["/a/one/p", "/b/two/q"]);
  assert.deepEqual(routeOf(file("/b/other/checks.sql"), apart), { projectDir: "/b/two/q", scratch: true });
  // Not SQL: still no one's.
  assert.equal(routeOf(file("/tmp/notes.md", "markdown"), projects), undefined);
  assert.equal(routeOf(file("/tmp/ci.yml", "yaml"), projects), undefined);
});

test("a_file_of_a_project_is_not_scratch", () => {
  const projects = layout(["/w"], ["/w/shop"]);
  assert.deepEqual(routeOf(file("/w/shop/models/orders.sql", "jinja-sql"), projects), { projectDir: "/w/shop", scratch: false });
  // Also a .sql file of the project's folder that is no model: the server decides what it is.
  assert.deepEqual(routeOf(file("/w/shop/scripts/setup.sql"), projects), { projectDir: "/w/shop", scratch: false });
  // A folder that only starts with the project's name.
  assert.deepEqual(routeOf(file("/w/shop_old/a.sql"), projects), { projectDir: "/w/shop", scratch: true });
});

test("the_statement_log_is_no_scratch_sql", () => {
  const folders = ["/home/me/repo"];
  const projects = layout(folders, ["/home/me/repo/shop"]);
  const rules = { statementLogsIn: ["/home/me/.cache/dbt-s2/projects"] };
  // It is a .sql file outside every folder, and the nearest project must not take it: opening it would restart the server.
  const log = "/home/me/.cache/dbt-s2/projects/shop-3f9a1c/live/statements.sql";
  assert.equal(routeOf(file(log), projects, rules), undefined);
  const xdg = { statementLogsIn: ["/tmp/xdg/dbt-s2/projects"] };
  assert.equal(routeOf(file(log.replace("/home/me/.cache", "/tmp/xdg")), projects, xdg), undefined);
  assert.deepEqual(routeOf(file("/home/me/.cache/dbt-s2/projects/shop-3f9a1c/live/other.sql"), projects, rules), { projectDir: "/home/me/repo/shop", scratch: true });
  assert.deepEqual(routeOf(file("/home/me/.cache/dbt-s2/projects/shop-3f9a1c/statements.sql"), projects, rules), { projectDir: "/home/me/repo/shop", scratch: true });
  assert.deepEqual(routeOf(file("/home/me/queries/statements.sql"), projects, rules), { projectDir: "/home/me/repo/shop", scratch: true });
});

test("a_file_inside_a_project_shaped_like_the_statement_log_is_the_projects", () => {
  const projects = [{ projectDir: "/a/shop", folderDir: "/a", folderIndex: 0 }];
  assert.deepEqual(routeOf(file("/a/shop/dbt-s2/projects/x/live/statements.sql"), projects), { projectDir: "/a/shop", scratch: false });
  // Even where the cache is inside the project: the project's own file comes first.
  const rules = { statementLogsIn: ["/a/shop/dbt-s2/projects"] };
  assert.deepEqual(routeOf(file("/a/shop/dbt-s2/projects/x/live/statements.sql"), projects, rules), { projectDir: "/a/shop", scratch: false });
});

test("a_file_shaped_like_the_statement_log_outside_the_cache_is_scratch", () => {
  const projects = [{ projectDir: "/a/shop", folderDir: "/a", folderIndex: 0 }];
  assert.equal(routeOf(file("/home/me/dbt-s2/projects/mine/live/statements.sql"), projects)?.scratch, true);
  const rules = { statementLogsIn: ["/home/me/.cache/dbt-s2/projects"] };
  assert.equal(routeOf(file("/home/me/dbt-s2/projects/mine/live/statements.sql"), projects, rules)?.scratch, true);
});

test("the_statement_logs_are_where_the_server_keeps_its_cache", () => {
  assert.equal(statementLogsFolder({ XDG_CACHE_HOME: "/tmp/xdg", HOME: "/home/me" }, "/tmp"), "/tmp/xdg/dbt-s2/projects");
  assert.equal(statementLogsFolder({ HOME: "/home/me" }, "/tmp"), "/home/me/.cache/dbt-s2/projects");
  assert.equal(statementLogsFolder({}, "/var/tmp"), "/var/tmp/dbt-s2/projects");
});

test("a_model_is_never_scratch", () => {
  const folders = ["/repo"];
  const projects = layout(folders, ["/repo/shop", "/repo/stock"]);
  for (const model of ["/repo/shop/models/orders.sql", "/repo/shop/analyses/a.sql", "/repo/stock/macros/m.sql", "/repo/shop/models/deep/er/x.sql"]) {
    const route = routeOf(file(model, "jinja-sql"), projects);
    assert.equal(route?.scratch, false, model);
    assert.equal(route?.projectDir, model.startsWith("/repo/shop") ? "/repo/shop" : "/repo/stock", model);
  }
  // The deepest project holds a project inside another.
  const nested = layout(folders, ["/repo/shop"].concat([]));
  assert.equal(routeOf(file("/repo/shop/models/x.sql"), nested)?.scratch, false);
});

test("no_document_goes_to_two_servers", () => {
  const folderChoices = [["/w"], ["/w", "/v"], ["/v", "/w"], ["/w", "/w/n"], ["/w/n", "/w"], ["/w", "/w/n", "/v"]];
  const projectChoices = ["/w", "/w/a", "/w/ab", "/w/n", "/w/n/p", "/v", "/v/c"];
  const dirs = ["/", "/w", "/w/a", "/w/a/models", "/w/ab", "/w/b", "/w/n", "/w/n/p", "/w/n/p/models", "/w/n/q", "/w/zz/yy", "/v", "/v/c", "/v/d", "/v/d/e", "/x", "/x/y/z"];
  const docs: DocumentPlace[] = [
    ...dirs.flatMap((d) => [
      file(path.join(d, "m.sql")),
      file(path.join(d, "m.sql"), "jinja-sql"),
      file(path.join(d, "M.SQL")),
      file(path.join(d, "m.yml"), "yaml"),
      file(path.join(d, "m.yaml"), "yaml"),
    ]),
    ...["sql", "jinja-sql", "plaintext", "python"].map(untitled),
    { scheme: "git", file: "/w/a/m.sql", languageId: "sql" },
  ];
  const looseDirs = docs.map((doc) => path.dirname(doc.file));
  // The disk the selectors are built from: every folder of the documents, and the folders above them.
  const onDisk = new Set(dirs.flatMap((d) => d.split("/").map((_, i, parts) => parts.slice(0, i + 1).join("/") || "/")));
  const listDirs = (dir: string) => [...onDisk].filter((child) => child !== dir && path.dirname(child) === dir).sort();
  const insideAFolder = (doc: DocumentPlace, folders: string[]) => doc.scheme === "untitled" || folders.some((f) => doc.file === f || doc.file.startsWith(`${f}/`));
  let layouts = 0;
  let served = 0;
  let servedUnopened = 0;
  for (const folders of folderChoices) {
    for (let mask = 1; mask < 1 << projectChoices.length; mask++) {
      const dirsChosen = projectChoices.filter((_, i) => mask & (1 << i));
      // Every project in a workspace folder (as discovery finds them), none inside another.
      if (!dirsChosen.every((p) => folders.some((f) => p === f || p.startsWith(`${f}/`)))) continue;
      if (dirsChosen.some((a) => dirsChosen.some((b) => a !== b && b.startsWith(`${a}/`)))) continue;
      const projects = layout(folders, dirsChosen);
      layouts++;
      for (const [doc, yaml] of docs.flatMap((d) => [[d, false], [d, true]] as const)) {
        const route = routeOf(doc, projects, { yaml });
        const where = `${JSON.stringify(doc)} with folders ${folders} and projects ${dirsChosen}, YAML ${yaml}`;
        const matchingWith = (opened: string[], read: (dir: string) => readonly string[]) =>
          projects.filter((p) => syncFilters(p.projectDir, projects, folders, yaml, opened, read).some((f) => filterMatches(f, doc))).map((p) => p.projectDir);
        // Every document is open, so every directory is one a loose file was opened in.
        const matching = matchingWith(looseDirs, () => []);
        assert.ok(matching.length <= 1, `${where} goes to ${matching}`);
        assert.deepEqual(matching, route ? [route.projectDir] : [], where);
        if (route) served++;
        // Nothing opened yet: a loose file inside a workspace folder already has its server, and no other; outside, none.
        const unopened = matchingWith([], listDirs);
        assert.deepEqual(unopened, insideAFolder(doc, folders) && route ? [route.projectDir] : [], `unopened: ${where}`);
        if (unopened.length > 0) servedUnopened++;
      }
    }
  }
  assert.ok(layouts > 50 && served > 1000 && servedUnopened > 1000, `${layouts} layouts, ${served} documents served, ${servedUnopened} before any was opened`);
});

test("project_yaml_goes_to_its_server", () => {
  assert.equal(PROJECT_YAML_TO_SERVER, true);
  const projects = layout(["/w"], ["/w/shop"]);
  const yml = file("/w/shop/models/_marts.yml", "yaml");
  assert.deepEqual(routeOf(yml, projects), { projectDir: "/w/shop", scratch: false });
  assert.deepEqual(routeOf(file("/w/shop/dbt_project.yaml", "yaml"), projects), { projectDir: "/w/shop", scratch: false });
  // YAML outside the project is never scratch.
  assert.equal(routeOf(file("/w/ci.yml", "yaml"), projects), undefined);
  assert.ok(syncFilters("/w/shop", projects, ["/w"]).some((f) => f.scheme === "file" && f.files === "yaml" && f.under === "/w/shop"));
  // Switched off, as the flag can be: the YAML stays with the editor.
  assert.equal(routeOf(yml, projects, { yaml: false }), undefined);
  assert.ok(!syncFilters("/w/shop", projects, ["/w"], false).some((f) => f.scheme === "file" && f.files === "yaml"));
});

test("a_scratch_file_names_its_project_in_the_tooltip", () => {
  assert.equal(scratchLine("lint_vault"), "Scratch SQL: names come from the project lint_vault.");
});

test("as_you_type_off_is_sent_to_the_server", () => {
  const rules = { user: {}, workspace: {} };
  const editor = editorOptions({}, "/w", "/home/me");
  const start = (asYouType?: boolean) => initializationOptions("/w/shop", rules, { asYouType }, editor, "/w", "/home/me");
  assert.deepEqual(start(false).diagnostics, { asYouType: false });
  assert.deepEqual(start(true).diagnostics, { asYouType: true });
  assert.deepEqual(start(undefined).diagnostics, { asYouType: true });
  assert.ok(!("diagnosticsAsYouType" in start(false)));
  // The other settings as before.
  assert.deepEqual(initializationOptions("/w/shop", rules, { profilesDir: " ~/.dbt ", target: " ", vars: "{a: 1}" }, editor, "/w", "/home/me"), {
    projectDir: "/w/shop",
    rules,
    diagnostics: { asYouType: true },
    editor,
    profilesDir: "/home/me/.dbt",
    vars: "{a: 1}",
  });
});

test("the_names_of_the_variables_the_extension_set_are_sent_to_the_server", () => {
  const rules = { user: {}, workspace: {} };
  const editor = editorOptions({}, "/w", "/home/me");
  const start = (environmentNames?: string[]) => initializationOptions("/w/shop", rules, { environmentNames }, editor, "/w", "/home/me");
  assert.deepEqual(start(["A_TOKEN", "B_HOST"]).environmentNames, ["A_TOKEN", "B_HOST"]);
  // None set is a list of none; only a client that does not know leaves the option out.
  assert.deepEqual(start([]).environmentNames, []);
  assert.ok(!("environmentNames" in start(undefined)));
});

test("the_tooltip_says_when_sql_checks_wait_for_jinja", () => {
  const texts = new AnalysedTexts();
  const uri = "file:///w/shop/models/orders.sql";
  assert.equal(texts.line(uri), undefined);
  assert.equal(texts.note({ uri, version: 3, outcome: "jinjaIncomplete", scratch: false }), true);
  assert.equal(texts.line(uri), "SQL checks wait until the Jinja of this file is complete.");
  assert.equal(texts.note({ uri, version: 4, outcome: "jinjaIncomplete", scratch: false }), false);
  assert.equal(texts.note({ uri, version: 5, outcome: "tookTooLong", scratch: false }), true);
  assert.equal(texts.line(uri), "SQL checks of this file are paused: working out its Jinja took too long.");
  // Nothing for the other two.
  assert.equal(outcomeLine("current"), undefined);
  assert.equal(outcomeLine("waitingForProject"), undefined);
  // Other files have their own line.
  assert.equal(texts.line("untitled:Untitled-1"), undefined);
});

test("the_line_goes_when_the_file_is_current_again_or_closed", () => {
  const texts = new AnalysedTexts();
  const uri = "file:///w/shop/models/orders.sql";
  texts.note({ uri, version: 3, outcome: "jinjaIncomplete", scratch: false });
  // An answer about older text does not count.
  assert.equal(texts.note({ uri, version: 2, outcome: "current", scratch: false }), false);
  assert.ok(texts.line(uri));
  assert.equal(texts.note({ uri, version: 4, outcome: "current", scratch: false }), true);
  assert.equal(texts.line(uri), undefined);
  texts.note({ uri, version: 5, outcome: "tookTooLong", scratch: false });
  // Waiting for the project says nothing new about the Jinja: the line stays.
  assert.equal(texts.note({ uri, version: 6, outcome: "waitingForProject", scratch: false }), false);
  assert.equal(texts.line(uri), "SQL checks of this file are paused: working out its Jinja took too long.");
  assert.equal(texts.outcome(uri), "waitingForProject");
  texts.note({ uri, version: 7, outcome: "jinjaIncomplete", scratch: false });
  assert.equal(texts.closed(uri), true);
  assert.equal(texts.line(uri), undefined);
  assert.equal(texts.closed(uri), false);
  // Opened again: version numbers start over.
  assert.equal(texts.note({ uri, version: 1, outcome: "jinjaIncomplete", scratch: false }), true);
});

test("a_file_of_the_project_is_scratch_sql_once_the_server_says_so", () => {
  const texts = new AnalysedTexts();
  const uri = "file:///w/shop/scripts/setup.sql";
  assert.equal(texts.isScratch(uri), false, "nothing heard yet");
  texts.note({ uri, version: 1, outcome: "current", scratch: true });
  assert.equal(texts.isScratch(uri), true);
  // An answer about older text does not count.
  texts.note({ uri, version: 0, outcome: "current", scratch: false });
  assert.equal(texts.isScratch(uri), true);
  // Read again once the project names it a model.
  texts.note({ uri, version: 1, outcome: "current", scratch: false });
  assert.equal(texts.isScratch(uri), false);
  texts.note({ uri, version: 2, outcome: "current", scratch: true });
  texts.closed(uri);
  assert.equal(texts.isScratch(uri), false);
});

test("the_compiled_view_refreshes_when_its_model_was_analysed", () => {
  const model = "file:///w/shop/models/orders.sql";
  const views = [
    { view: "dbt-s2-compiled:/w/shop/models/orders.compiled.sql", model },
    { view: "dbt-s2-compiled:/w/shop/models/orders.full-refresh.compiled.sql", model },
    { view: "dbt-s2-compiled:/w/shop/models/other.compiled.sql", model: "file:///w/shop/models/other.sql" },
  ];
  assert.deepEqual(compiledViewsToRefresh({ uri: model, version: 9, outcome: "current", scratch: false }, views), [views[0].view, views[1].view]);
  for (const outcome of ["jinjaIncomplete", "tookTooLong", "waitingForProject"] as const) {
    assert.deepEqual(compiledViewsToRefresh({ uri: model, version: 9, outcome, scratch: false }, views), []);
  }
  assert.deepEqual(compiledViewsToRefresh({ uri: "untitled:Untitled-1", version: 1, outcome: "current", scratch: false }, views), []);
});

test("every_setting_in_package_json_is_read_somewhere", () => {
  const manifest = JSON.parse(fs.readFileSync(path.join(extensionDir, "package.json"), "utf8"));
  const keys = Object.keys(manifest.contributes.configuration.properties);
  const sources = fs
    .readdirSync(path.join(extensionDir, "src"), { recursive: true, encoding: "utf8" })
    .filter((f) => f.endsWith(".ts") && !f.startsWith("generated"))
    .map((f) => fs.readFileSync(path.join(extensionDir, "src", f), "utf8"))
    .join("\n");
  // Read as `get("<key without dbtS2.>")` on the dbtS2 section, or by its full name.
  const unread = keys.filter((key) => !sources.includes(`"${key}"`) && !sources.includes(`"${key.replace(/^dbtS2\./, "")}"`));
  assert.ok(keys.includes("dbtS2.diagnostics.asYouType"));
  assert.deepEqual(unread, []);
});
