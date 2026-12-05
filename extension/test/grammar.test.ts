import assert from "node:assert/strict";
import * as fs from "node:fs";
import { createRequire } from "node:module";
import * as os from "node:os";
import * as path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type * as Oniguruma from "vscode-oniguruma";
import type * as Textmate from "vscode-textmate";

// Runs as out/test/grammar.test.mjs. Loaded at run time: oniguruma reads its wasm file itself.
const load = createRequire(import.meta.url);
const textmate = load("vscode-textmate") as typeof Textmate;
const oniguruma = load("vscode-oniguruma") as typeof Oniguruma;

const EXTENSION = fileURLToPath(new URL("../../", import.meta.url));
const GRAMMAR = path.join(EXTENSION, "syntaxes/jinja-sql.tmLanguage.json");
const LINT_VAULT = path.join(EXTENSION, "../server/fixtures/lint_vault");
const SCOPE = "source.sql.jinja.dbt-s2";

/** VS Code's own SQL file: VSCODE_SQL_GRAMMAR, the cached e2e VS Code or an installed one; `stand-in` forces the stand-in. */
function vscodeSqlGrammar(): string | undefined {
  if (process.env.VSCODE_SQL_GRAMMAR === "stand-in") return undefined;
  const inApp = "resources/app/extensions/sql/syntaxes/sql.tmLanguage.json";
  const candidates = [process.env.VSCODE_SQL_GRAMMAR ?? ""];
  const cache = path.join(os.homedir(), ".cache/dbt-s2/e2e/vscode");
  if (fs.existsSync(cache)) for (const dir of fs.readdirSync(cache).sort().reverse()) candidates.push(path.join(cache, dir, inApp));
  candidates.push(path.join("/usr/share/code", inApp), path.join("/opt/visual-studio-code", inApp), path.join("/usr/lib/code", inApp.replace("resources/app/", "")));
  return candidates.find((file) => file !== "" && fs.existsSync(file));
}

/** A small stand-in with what matters here: keywords, and strings matched in one piece. */
const STAND_IN_SQL = {
  scopeName: "source.sql",
  patterns: [
    { begin: "--", end: "\\n", name: "comment.line.double-dash.sql" },
    { begin: "/\\*", end: "\\*/", name: "comment.block" },
    { match: "(?i)\\b(select|from|where|group\\s+by|order\\s+by|partition\\s+by|join|left\\s+join|on|and|or|with|over|case|when|then|end)\\b", name: "keyword.other.DML.sql" },
    { match: "(?i)\\bas\\b", name: "keyword.other.alias.sql" },
    { match: "(?i)\\b(count|sum|max|min|row_number)\\b\\s*\\(", captures: { 1: { name: "support.function.aggregate.sql" } } },
    { match: "'[^']*'", name: "string.quoted.single.sql" },
    { match: "\\b\\d+\\b", name: "constant.numeric.sql" },
  ],
};

const sqlFile = vscodeSqlGrammar();

async function loadGrammar(): Promise<Textmate.IGrammar> {
  const wasm = fs.readFileSync(path.join(EXTENSION, "node_modules/vscode-oniguruma/release/onig.wasm"));
  await oniguruma.loadWASM(wasm.buffer.slice(wasm.byteOffset, wasm.byteOffset + wasm.byteLength));
  const registry = new textmate.Registry({
    onigLib: Promise.resolve({
      createOnigScanner: (sources: string[]) => new oniguruma.OnigScanner(sources),
      createOnigString: (text: string) => new oniguruma.OnigString(text),
    }),
    loadGrammar: async (scopeName: string) => {
      if (scopeName === SCOPE) return textmate.parseRawGrammar(fs.readFileSync(GRAMMAR, "utf8"), GRAMMAR);
      if (scopeName === "source.sql") {
        if (sqlFile) return textmate.parseRawGrammar(fs.readFileSync(sqlFile, "utf8"), sqlFile);
        return textmate.parseRawGrammar(JSON.stringify(STAND_IN_SQL), "stand-in.json");
      }
      return null;
    },
  });
  const grammar = await registry.loadGrammar(SCOPE);
  assert.ok(grammar, "the grammar did not load");
  return grammar;
}

interface Token {
  text: string;
  start: number;
  scopes: string[];
}

class Tokenized {
  constructor(readonly lines: Token[][]) {}

  static of(grammar: Textmate.IGrammar, text: string): Tokenized {
    let state = textmate.INITIAL;
    const lines: Token[][] = [];
    for (const line of text.split("\n")) {
      const result = grammar.tokenizeLine(line, state);
      lines.push(result.tokens.map((t) => ({ text: line.slice(t.startIndex, t.endIndex), start: t.startIndex, scopes: t.scopes })));
      state = result.ruleStack;
    }
    return new Tokenized(lines);
  }

  /** The scopes at the first character of the `nth` `word` on a 1-based line. */
  at(line: number, word: string, nth = 1): string[] {
    const tokens = this.lines[line - 1];
    assert.ok(tokens, `no line ${line}`);
    const text = tokens.map((t) => t.text).join("");
    let index = -1;
    for (let i = 0; i < nth; i++) {
      index = text.indexOf(word, index + 1);
      assert.ok(index >= 0, `"${word}" (#${nth}) is not on line ${line}: ${text}`);
    }
    const token = tokens.find((t) => t.start <= index && index < t.start + t.text.length);
    assert.ok(token, `no token at "${word}" on line ${line}`);
    return token.scopes;
  }

  has(line: number, word: string, scope: string, nth = 1): void {
    const scopes = this.at(line, word, nth);
    assert.ok(
      scopes.some((s) => s === scope || s.startsWith(`${scope}.`)),
      `line ${line} "${word}": wanted ${scope}, got ${scopes.join(" ")}`,
    );
  }

  lacks(line: number, word: string, scope: string, nth = 1): void {
    const scopes = this.at(line, word, nth);
    assert.ok(!scopes.some((s) => s === scope || s.startsWith(`${scope}.`)), `line ${line} "${word}": did not want ${scope}, got ${scopes.join(" ")}`);
  }
}

const JINJA = "meta.embedded.block.jinja";

const SAMPLE = [
  /*  1 */ `{{ config(materialized='incremental', unique_key=["a", 'b'], tags=none) }}`,
  /*  2 */ `{#- a comment with }} and {% inside -#}`,
  /*  3 */ `{% set limit = 10 * 2.5 %}`,
  /*  4 */ `{%- if is_incremental() and not var('full', false) -%}`,
  /*  5 */ `select '{{ var("start_date") }}' as start_date, \`{{ this.name }}\` as quoted, "{{ x }}" as dq`,
  /*  6 */ `from {{ source('raw', 'orders') | trim }}`,
  /*  7 */ `where amount > 3 -- note {{ comment_macro() }}`,
  /*  8 */ `{%- endif %}`,
  /*  9 */ `{% raw %}{{ not_jinja }} select 1{% endraw %}`,
  /* 10 */ `{% for col in ['a', 'b'] %}{{- col -}}{% if not loop.last %},{% endif %}{% endfor %}`,
  /* 11 */ `/* block {{ x }} */`,
  /* 12 */ `{{ {'a': {'b': 1}} | tojson }} select 2`,
  /* 13 */ `{% if x is none or y %}{% elif true %}{% else %}{% endif %}`,
  /* 14 */ `where s = 'it''s'`,
  /* 15 */ `{% materialization incremental, adapter='singlestore' %}{% endmaterialization %}`,
  /* 16 */ `{% from 'helpers.sql' import chunk_where with context %}{% do run_query(q) %}`,
  /* 17 */ `{% call statement('main', fetch_result=True) %}select 3{% endcall %}`,
].join("\n");

test("the grammar finds VS Code's own SQL, or says it used the stand-in", () => {
  // Not a failure: the stand-in covers the same cases, with fewer SQL words.
  console.log(sqlFile ? `source.sql from ${sqlFile}` : "source.sql: the stand-in");
});

test("jinja tags, keywords, names, strings, numbers and comments get their scopes", async () => {
  const t = Tokenized.of(await loadGrammar(), SAMPLE);
  // Expressions: tags, a called name, strings, constants, numbers.
  t.has(1, "{{", "punctuation.definition.tag.begin.jinja");
  t.has(1, "{{", JINJA);
  t.has(1, "config", "entity.name.function.jinja");
  t.has(1, "materialized", "variable.other.jinja");
  t.has(1, "'incremental'", "string.quoted.single.jinja");
  t.has(1, '"a"', "string.quoted.double.jinja");
  t.has(1, "=", "keyword.operator.jinja");
  t.has(1, "none", "constant.language.jinja");
  t.has(1, "}}", "punctuation.definition.tag.end.jinja");
  // A comment holding }} and {% stays one comment.
  t.has(2, "{#-", "comment.block.jinja");
  t.has(2, "}}", "comment.block.jinja");
  t.has(2, "inside", "comment.block.jinja");
  t.lacks(2, "{%", JINJA);
  // Statements.
  t.has(3, "set", "keyword.control.jinja");
  t.has(3, "limit", "variable.other.jinja");
  t.has(3, "10", "constant.numeric.jinja");
  t.has(3, "2.5", "constant.numeric.jinja");
  t.has(3, "*", "keyword.operator.jinja");
  t.has(3, "%}", "punctuation.definition.tag.end.jinja");
  t.has(4, "{%-", "punctuation.definition.tag.begin.jinja");
  t.has(4, "if", "keyword.control.jinja");
  t.has(4, "is_incremental", "entity.name.function.jinja");
  t.has(4, "and", "keyword.operator");
  t.has(4, "not", "keyword.operator");
  t.has(4, "var", "entity.name.function.jinja");
  t.has(4, "false", "constant.language.jinja");
  t.has(4, "-%}", "punctuation.definition.tag.end.jinja");
  t.lacks(4, "-%}", "keyword.operator.jinja");
  t.has(8, "endif", "keyword.control.jinja");
  t.has(13, "is", "keyword.operator");
  t.has(13, "none", "constant.language.jinja");
  t.has(13, "or", "keyword.operator");
  t.has(13, "elif", "keyword.control.jinja");
  t.has(13, "true", "constant.language.jinja");
  t.has(13, "else", "keyword.control.jinja");
  t.has(15, "materialization", "keyword.control.jinja");
  t.has(15, "endmaterialization", "keyword.control.jinja");
  t.has(15, "'singlestore'", "string.quoted.single.jinja");
  t.has(16, "from", "keyword.control.jinja");
  t.has(16, "import", "keyword.control.jinja");
  t.has(16, "with", "keyword.control.jinja");
  t.has(16, "do", "keyword.control.jinja");
  t.has(16, "run_query", "entity.name.function.jinja");
  t.has(17, "call", "keyword.control.jinja");
  t.has(17, "statement", "entity.name.function.jinja");
  t.has(17, "True", "constant.language.jinja");
  t.has(17, "endcall", "keyword.control.jinja");
  t.lacks(17, "select", JINJA);
  // Jinja inside a SQL string, a backtick name, a double-quoted name.
  t.has(5, "'{{", "string.quoted.single.sql");
  t.has(5, "{{", "punctuation.definition.tag.begin.jinja");
  t.has(5, "var", "entity.name.function.jinja");
  t.has(5, '"start_date"', "string.quoted.double.jinja");
  t.has(5, "}}'", "punctuation.definition.tag.end.jinja");
  t.has(5, "this", "variable.other.jinja");
  t.has(5, "name", "variable.other.property.jinja");
  t.has(5, "x", "variable.other.jinja");
  t.has(5, "as", "keyword.other.alias.sql");
  t.lacks(5, "as", JINJA);
  // A filter after |.
  t.has(6, "source", "entity.name.function.jinja");
  t.has(6, "|", "keyword.operator.jinja");
  t.has(6, "trim", "support.function.filter.jinja");
  // Jinja inside a SQL comment and a SQL block comment is still Jinja.
  t.has(7, "comment_macro", "entity.name.function.jinja");
  t.has(11, "x", "variable.other.jinja");
  t.has(11, "block", "comment.block");
  // A raw body is not Jinja.
  t.has(9, "raw", "keyword.control.jinja");
  t.lacks(9, "not_jinja", JINJA);
  t.lacks(9, "not_jinja", "variable.other.jinja");
  t.has(9, "endraw", "keyword.control.jinja");
  // Whitespace control on both sides; loops; a nested dictionary does not end the tag.
  t.has(10, "{{-", "punctuation.definition.tag.begin.jinja");
  t.has(10, "-}}", "punctuation.definition.tag.end.jinja");
  t.has(10, "in", "keyword.control.jinja");
  t.has(10, "loop", "variable.other.jinja");
  t.has(10, "last", "variable.other.property.jinja");
  t.has(10, "endfor", "keyword.control.jinja");
  t.lacks(10, ",{%", JINJA);
  t.has(12, "tojson", "support.function.filter.jinja");
  t.lacks(12, "select", JINJA);
  t.has(12, "select", "keyword");
  // SQL around the tags keeps its own words.
  t.has(5, "select", "keyword");
  t.has(6, "from", "keyword");
  t.lacks(6, "from", JINJA);
  t.has(7, "where", "keyword");
  t.has(14, "'it'", "string.quoted.single.sql");
  t.lacks(14, "s", JINJA);
});

test("a macro file: the macro, its arguments and its SQL body", async () => {
  const text = fs.readFileSync(path.join(LINT_VAULT, "macros/import_chunked.sql"), "utf8");
  const t = Tokenized.of(await loadGrammar(), text);
  t.has(1, "{#-", "comment.block.jinja");
  t.has(1, "chunk macros", "comment.block.jinja");
  t.has(2, "macro", "keyword.control.jinja");
  t.has(2, "import_chunked", "entity.name.function.jinja");
  t.has(2, "model_name", "variable.other.jinja");
  t.has(2, "-%}", "punctuation.definition.tag.end.jinja");
  t.has(3, "model_name", "variable.other.jinja");
  t.has(3, "as", "keyword.other.alias.sql");
  t.lacks(3, "as", JINJA);
  t.has(4, "select", "keyword");
  t.has(4, "ref", "entity.name.function.jinja");
  t.has(5, "chunk_where", "entity.name.function.jinja");
  t.has(7, "endmacro", "keyword.control.jinja");
  t.has(7, "{%-", "punctuation.definition.tag.begin.jinja");
});

/** Every character inside `{{ … }}` on a line is Jinja, and every other one is not. */
function assertTagsExact(t: Tokenized, text: string): void {
  text.split("\n").forEach((line, i) => {
    const inside = new Array<boolean>(line.length).fill(false);
    for (const m of line.matchAll(/\{\{.*?\}\}/g)) for (let c = m.index; c < m.index + m[0].length; c++) inside[c] = true;
    for (const token of t.lines[i]) {
      const jinja = token.scopes.includes(JINJA);
      for (let c = token.start; c < token.start + token.text.length; c++) {
        assert.equal(jinja, inside[c], `line ${i + 1} column ${c + 1} "${token.text}": ${token.scopes.join(" ")}`);
      }
    }
  });
}

test("lint_vault's customer_orders: SQL stays SQL, Jinja stays Jinja", async () => {
  const text = fs.readFileSync(path.join(LINT_VAULT, "models/marts/customer_orders.sql"), "utf8");
  const t = Tokenized.of(await loadGrammar(), text);
  assertTagsExact(t, text);
  t.has(1, "with", "keyword");
  t.has(1, "as", "keyword.other.alias.sql");
  t.has(2, "select", "keyword");
  t.has(2, "from", "keyword");
  t.has(2, "ref", "entity.name.function.jinja");
  t.has(2, "'hub_customer'", "string.quoted.single.jinja");
  t.has(3, "chunk_where", "entity.name.function.jinja");
  t.has(11, "where", "keyword");
  t.has(11, "'2020-01-01'", "string.quoted.single.sql");
  t.has(12, "chunk_and", "entity.name.function.jinja");
  t.has(28, "row_number", "support.function");
  t.has(29, "partition", "keyword");
  t.has(43, "count", "support.function");
  t.has(47, "group", "keyword");
  t.lacks(47, "customer_name", "variable.other.jinja");
});
