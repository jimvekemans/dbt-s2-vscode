import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AnalysedTexts, compiledViewsToRefresh, outcomeLine } from "../src/analysed";
import { editorOptions, initializationOptions } from "../src/initOptions";
import { filterMatches, PROJECT_YAML_TO_SERVER, routeOf, scratchLine, syncFilters, type DocumentPlace, type ProjectPlace } from "../src/scratch";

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
    assert.deepEqual(routeOf(untitled(languageId), projects, folders), { projectDir: "/w/a", scratch: true });
  }
  assert.equal(routeOf(untitled("plaintext"), projects, folders), undefined);
  assert.equal(routeOf(untitled("sql"), [], folders), undefined);
  assert.deepEqual(syncFilters("/w/a", projects, folders).filter((f) => f.scheme === "untitled"), [
    { scheme: "untitled", language: "sql" },
    { scheme: "untitled", language: "jinja-sql" },
  ]);
  assert.equal(syncFilters("/w/b", projects, folders).filter((f) => f.scheme === "untitled").length, 0);
});

test("a_loose_sql_file_goes_to_the_only_project_of_its_folder", () => {
  const one = layout(["/w"], ["/w/shop"]);
  assert.deepEqual(routeOf(file("/w/scratch/try.sql"), one, ["/w"]), { projectDir: "/w/shop", scratch: true });
  assert.deepEqual(routeOf(file("/w/try.sql", "jinja-sql"), one, ["/w"]), { projectDir: "/w/shop", scratch: true });
  // Not .sql, or outside every workspace folder.
  assert.equal(routeOf(file("/w/notes.md", "markdown"), one, ["/w"]), undefined);
  assert.equal(routeOf(file("/elsewhere/try.sql"), one, ["/w"]), undefined);
  // Two projects in the folder: loose files are not served.
  const two = layout(["/w"], ["/w/shop", "/w/stock"]);
  assert.equal(routeOf(file("/w/scratch/try.sql"), two, ["/w"]), undefined);
  assert.deepEqual(syncFilters("/w/shop", two, ["/w"]), [{ scheme: "file", under: "/w/shop", files: "sql" }, { scheme: "file", under: "/w/shop", files: "yaml" }, { scheme: "untitled", language: "sql" }, { scheme: "untitled", language: "jinja-sql" }]);
});

test("a_file_of_a_project_is_not_scratch", () => {
  const projects = layout(["/w"], ["/w/shop"]);
  assert.deepEqual(routeOf(file("/w/shop/models/orders.sql", "jinja-sql"), projects, ["/w"]), { projectDir: "/w/shop", scratch: false });
  // Also a .sql file of the project's folder that is no model: the server decides what it is.
  assert.deepEqual(routeOf(file("/w/shop/scripts/setup.sql"), projects, ["/w"]), { projectDir: "/w/shop", scratch: false });
  // A folder that only starts with the project's name.
  assert.deepEqual(routeOf(file("/w/shop_old/a.sql"), projects, ["/w"]), { projectDir: "/w/shop", scratch: true });
});

test("no_document_goes_to_two_servers", () => {
  const folderChoices = [["/w"], ["/w", "/v"], ["/v", "/w"], ["/w", "/w/n"], ["/w/n", "/w"], ["/w", "/w/n", "/v"]];
  const projectChoices = ["/w", "/w/a", "/w/ab", "/w/n", "/w/n/p", "/v", "/v/c"];
  const dirs = ["/", "/w", "/w/a", "/w/a/models", "/w/ab", "/w/b", "/w/n", "/w/n/p", "/w/n/p/models", "/w/n/q", "/v", "/v/c", "/v/d", "/x"];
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
  let layouts = 0;
  let served = 0;
  for (const folders of folderChoices) {
    for (let mask = 1; mask < 1 << projectChoices.length; mask++) {
      const dirsChosen = projectChoices.filter((_, i) => mask & (1 << i));
      // Every project in a workspace folder (as discovery finds them), none inside another.
      if (!dirsChosen.every((p) => folders.some((f) => p === f || p.startsWith(`${f}/`)))) continue;
      if (dirsChosen.some((a) => dirsChosen.some((b) => a !== b && b.startsWith(`${a}/`)))) continue;
      const projects = layout(folders, dirsChosen);
      layouts++;
      for (const [doc, yaml] of docs.flatMap((d) => [[d, false], [d, true]] as const)) {
        const matching = projects.filter((p) => syncFilters(p.projectDir, projects, folders, yaml).some((f) => filterMatches(f, doc))).map((p) => p.projectDir);
        const route = routeOf(doc, projects, folders, yaml);
        const where = `${JSON.stringify(doc)} with folders ${folders} and projects ${dirsChosen}, YAML ${yaml}`;
        assert.ok(matching.length <= 1, `${where} goes to ${matching}`);
        assert.deepEqual(matching, route ? [route.projectDir] : [], where);
        if (route) served++;
      }
    }
  }
  assert.ok(layouts > 50 && served > 1000, `${layouts} layouts, ${served} documents served`);
});

test("project_yaml_goes_to_its_server", () => {
  assert.equal(PROJECT_YAML_TO_SERVER, true);
  const projects = layout(["/w"], ["/w/shop"]);
  const yml = file("/w/shop/models/_marts.yml", "yaml");
  assert.deepEqual(routeOf(yml, projects, ["/w"]), { projectDir: "/w/shop", scratch: false });
  assert.deepEqual(routeOf(file("/w/shop/dbt_project.yaml", "yaml"), projects, ["/w"]), { projectDir: "/w/shop", scratch: false });
  // YAML outside the project is never scratch.
  assert.equal(routeOf(file("/w/ci.yml", "yaml"), projects, ["/w"]), undefined);
  assert.ok(syncFilters("/w/shop", projects, ["/w"]).some((f) => f.scheme === "file" && f.files === "yaml" && f.under === "/w/shop"));
  // Switched off, as the flag can be: the YAML stays with the editor.
  assert.equal(routeOf(yml, projects, ["/w"], false), undefined);
  assert.ok(!syncFilters("/w/shop", projects, ["/w"], false).some((f) => f.scheme === "file" && f.files === "yaml"));
});

test("a_scratch_file_names_its_project_in_the_tooltip", () => {
  assert.equal(scratchLine("lint_vault"), "Scratch SQL: names come from the project lint_vault.");
});

test("as_you_type_off_is_sent_to_the_server", () => {
  const lint = { disabledRules: [] };
  const editor = editorOptions({}, "/w", "/home/me");
  const start = (asYouType?: boolean) => initializationOptions("/w/shop", lint, { asYouType }, editor, "/w", "/home/me");
  assert.deepEqual(start(false).diagnostics, { asYouType: false });
  assert.deepEqual(start(true).diagnostics, { asYouType: true });
  assert.deepEqual(start(undefined).diagnostics, { asYouType: true });
  assert.ok(!("diagnosticsAsYouType" in start(false)));
  // The other settings as before.
  assert.deepEqual(initializationOptions("/w/shop", lint, { profilesDir: " ~/.dbt ", target: " ", vars: "{a: 1}" }, editor, "/w", "/home/me"), {
    projectDir: "/w/shop",
    lint,
    diagnostics: { asYouType: true },
    editor,
    profilesDir: "/home/me/.dbt",
    vars: "{a: 1}",
  });
});

test("the_names_of_the_variables_the_extension_set_are_sent_to_the_server", () => {
  const lint = { disabledRules: [] };
  const editor = editorOptions({}, "/w", "/home/me");
  const start = (environmentNames?: string[]) => initializationOptions("/w/shop", lint, { environmentNames }, editor, "/w", "/home/me");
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
