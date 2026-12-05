import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { packageDir, POWER_USER_ID, powerUserNote, shouldSwitchToJinjaSql, sqlFolders, type LanguageCase } from "../src/jinjaSql";

// Runs as out/test/language.test.mjs.
const read = (file: string) => JSON.parse(fs.readFileSync(fileURLToPath(new URL(`../../${file}`, import.meta.url)), "utf8"));

test("sql folders come from dbt_project.yml, else dbt's defaults", () => {
  assert.deepEqual(sqlFolders(undefined), ["models", "macros", "tests", "analyses", "snapshots"]);
  assert.deepEqual(sqlFolders('name: x\nmodel-paths: ["models", \'more\']\nmacro-paths: [macros] # ours\n'), ["models", "more", "macros", "tests", "analyses", "snapshots"]);
  assert.deepEqual(sqlFolders("test-paths:\n  - tests\n  - \"data_tests\"\n\nsnapshot-paths: snaps\n"), ["models", "macros", "tests", "data_tests", "analyses", "snaps"]);
  assert.deepEqual(sqlFolders("source-paths: [src_models]\n"), ["src_models", "macros", "tests", "analyses", "snapshots"]);
  // A key that is only nested, or only mentioned, is not the top-level one.
  assert.deepEqual(sqlFolders("models:\n  model-paths: [nope]\n"), ["models", "macros", "tests", "analyses", "snapshots"]);
});

const base: LanguageCase = {
  file: "/w/shop/models/marts/orders.sql",
  projectDir: "/w/shop",
  folders: sqlFolders(undefined),
  languageId: "sql",
  auto: true,
  byHand: false,
};

test("a .sql file of the project's folders switches from sql to Jinja SQL", () => {
  assert.equal(shouldSwitchToJinjaSql(base), true);
  for (const file of ["/w/shop/macros/m.sql", "/w/shop/tests/t.sql", "/w/shop/analyses/a.sql", "/w/shop/snapshots/s.sql"]) {
    assert.equal(shouldSwitchToJinjaSql({ ...base, file }), true, file);
  }
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/models/marts/ORDERS.SQL" }), true);
});

test("everything else is left as it is", () => {
  // Outside the project's folders, or a folder that only starts with the same name.
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/scripts/setup.sql" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/target/compiled/orders.sql" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/models_old/orders.sql" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/orders.sql" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/other/models/orders.sql" }), false);
  // The setting off, another language, a file switched by hand, not a .sql file.
  assert.equal(shouldSwitchToJinjaSql({ ...base, auto: false }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, languageId: "jinja-sql" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, languageId: "plaintext" }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, byHand: true }), false);
  assert.equal(shouldSwitchToJinjaSql({ ...base, file: "/w/shop/models/schema.yml" }), false);
  // Folders named in dbt_project.yml replace the defaults.
  const folders = sqlFolders("model-paths: [transform]\n");
  assert.equal(shouldSwitchToJinjaSql({ ...base, folders, file: "/w/shop/transform/a.sql" }), true);
  assert.equal(shouldSwitchToJinjaSql({ ...base, folders }), false);
});

test("an installed package's files use the package's own folders", () => {
  assert.equal(packageDir("/w/shop/dbt_packages/dbt_utils/macros/sql/star.sql", "/w/shop"), "/w/shop/dbt_packages/dbt_utils");
  assert.equal(packageDir("/w/shop/models/dbt_packages/x.sql", "/w/shop"), undefined);
  assert.equal(packageDir("/w/shop/dbt_packages/readme.sql", "/w/shop"), undefined);
  const projectDir = packageDir("/w/shop/dbt_packages/dbt_utils/macros/sql/star.sql", "/w/shop")!;
  assert.equal(shouldSwitchToJinjaSql({ ...base, projectDir, file: "/w/shop/dbt_packages/dbt_utils/macros/sql/star.sql" }), true);
});

test("the dbt Power User note: its text, and only when that extension is enabled", () => {
  const note = "dbt Power User is also active here: lists and formatting may double. Disable it for this workspace.";
  assert.equal(powerUserNote(["vscode.sql", POWER_USER_ID, "dbt-s2.dbt-s2"]), note);
  assert.equal(powerUserNote(["Innoverio.vscode-dbt-power-user"]), note);
  assert.equal(powerUserNote(["vscode.sql", "dbt-s2.dbt-s2", "samuelcolvin.jinjahtml"]), undefined);
  assert.equal(powerUserNote([]), undefined);
});

test("snippets: valid, unique prefixes, the ones the brief names, plain descriptions", () => {
  const snippets = read("snippets/jinja-sql.json") as Record<string, { prefix: string; body: string | string[]; description: string }>;
  const prefixes = Object.values(snippets).map((s) => s.prefix);
  assert.equal(new Set(prefixes).size, prefixes.length, `repeated prefixes: ${prefixes.join(", ")}`);
  for (const wanted of ["ref", "source", "config", "var", "if", "ifelse", "for", "set", "setblock", "macro", "call", "incremental", "comment"]) {
    assert.ok(prefixes.includes(wanted), `no snippet ${wanted}`);
  }
  const body = (prefix: string) => [snippets[Object.keys(snippets).find((k) => snippets[k].prefix === prefix)!].body].flat().join("\n");
  assert.match(body("ref"), /^\{\{ ref\('\$1'\) \}\}/);
  assert.match(body("source"), /^\{\{ source\('\$1', '\$2'\) \}\}/);
  assert.match(body("config"), /^\{\{ config\(\$1\) \}\}/);
  assert.match(body("incremental"), /^\{% if is_incremental\(\) %\}\n[\s\S]*\{% endif %\}$/);
  assert.match(body("comment"), /^\{# \$1 #\}/);
  for (const [name, s] of Object.entries(snippets)) {
    assert.ok(typeof s.description === "string" && s.description.length > 0 && s.description.length < 70, `${name}: ${s.description}`);
    assert.doesNotMatch(s.description, /textmate|grammar|scope|lsp/i);
    // Every Jinja tag a body opens, it closes.
    const text = [s.body].flat().join("\n");
    assert.equal((text.match(/\{\{|\{%|\{#/g) ?? []).length, (text.match(/\}\}|%\}|#\}/g) ?? []).length, name);
  }
});

test("language configuration: pairs, one word for a key name, indentation after blocks", () => {
  const config = read("language/jinja-sql.language-configuration.json");
  const pairs = (config.autoClosingPairs as { open: string; close: string }[]).map((p) => `${p.open}${p.close}`);
  for (const pair of ["()", "[]", "''", '""', "``", "{{ }}", "{% %}", "{# #}"]) assert.ok(pairs.includes(pair), `no pair ${pair}`);
  assert.deepEqual(config.comments, { lineComment: "--", blockComment: ["/*", "*/"] });

  const word = new RegExp(config.wordPattern, "g");
  assert.deepEqual("on links.hub_customer_hkey = {{ ref('x') }}".match(word), ["on", "links", "hub_customer_hkey", "ref", "x"]);

  const increase = new RegExp(config.indentationRules.increaseIndentPattern);
  const decrease = new RegExp(config.indentationRules.decreaseIndentPattern);
  for (const line of ["with orders as (", "{% if is_incremental() %}", "{%- for c in cols -%}", "{% macro m(a) %}", "{% call statement('x') %}", "{% set sql %}", "  {% else %}"]) {
    assert.match(line, increase, line);
  }
  for (const line of ["select 1", "{% set x = 1 %}", "{% if a %}b{% endif %}", "{{ ref('x') }}", "count(*) as n"]) assert.doesNotMatch(line, increase, line);
  for (const line of [")", "  {% endif %}", "{%- endfor %}", "{% else %}", "{% elif b %}", "{% endmacro %}"]) assert.match(line, decrease, line);
  assert.doesNotMatch("{% if a %}", decrease);

  const start = new RegExp(config.folding.markers.start);
  const end = new RegExp(config.folding.markers.end);
  assert.match("{% macro import_chunked(a) -%}", start);
  assert.match("  {% if x %}", start);
  assert.doesNotMatch("{% if a %}b{% endif %}", start);
  assert.match("{%- endmacro %}", end);
  assert.match("  {% endif %}", end);
});
