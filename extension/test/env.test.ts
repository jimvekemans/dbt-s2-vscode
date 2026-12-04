import assert from "node:assert/strict";
import { test } from "node:test";
import { assembleEnv, envFileCandidates, parseDotEnv } from "../src/env";

test("parses plain, quoted, exported and commented lines", () => {
  const env = parseDotEnv(
    [
      "# a comment",
      "",
      "PLAIN=value",
      "export EXPORTED=yes",
      "SPACED = padded  ",
      "TRAILING=abc # comment",
      "HASH_INSIDE=a#b",
      "SINGLE='keep ${PLAIN} and \\n'",
      'DOUBLE="line\\nnext \\"quoted\\""',
      "EMPTY=",
      "not a line",
      "1BAD=no",
    ].join("\n"),
  );
  assert.deepEqual(env, {
    PLAIN: "value",
    EXPORTED: "yes",
    SPACED: "padded",
    TRAILING: "abc",
    HASH_INSIDE: "a#b",
    SINGLE: "keep ${PLAIN} and \\n",
    DOUBLE: 'line\nnext "quoted"',
    EMPTY: "",
  });
});

test("expands references from earlier lines, then the base, with defaults", () => {
  const env = parseDotEnv('HOST=db\nURL="s2://${USER}@${HOST}:${PORT:-3306}"\nRAW=${HOST}/x\nESCAPED="\\${HOST}"', { USER: "ana" });
  assert.equal(env.URL, "s2://ana@db:3306");
  assert.equal(env.RAW, "db/x");
  assert.equal(env.ESCAPED, "${HOST}");
});

test("a quoted value may span lines; CRLF is accepted", () => {
  const env = parseDotEnv('KEY="first\r\nsecond"\r\nNEXT=1');
  assert.equal(env.KEY, "first\nsecond");
  assert.equal(env.NEXT, "1");
});

test("layers: shell, then files in order, then settings, then the adapter switch", () => {
  const env = assembleEnv({
    process: { A: "shell", B: "shell", C: "shell", DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "false", UNDEF: undefined } as NodeJS.ProcessEnv,
    files: [{ B: "dotenv", C: "dotenv" }, { C: "devcontainer" }],
    settings: { D: "setting", C: "setting" },
  });
  assert.deepEqual(env, { A: "shell", B: "dotenv", C: "setting", D: "setting", DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "true" });
});

test("env files: workspace, then project, then the extra file, no duplicates", () => {
  assert.deepEqual(envFileCandidates("/ws", "/ws/dbt", "config/local.env"), [
    "/ws/.env",
    "/ws/.devcontainer/.env",
    "/ws/dbt/.env",
    "/ws/dbt/.devcontainer/.env",
    "/ws/config/local.env",
  ]);
  assert.deepEqual(envFileCandidates("/ws", "/ws", "/abs/.env"), ["/ws/.env", "/ws/.devcontainer/.env", "/abs/.env"]);
  assert.deepEqual(envFileCandidates("/ws", "/ws", " "), ["/ws/.env", "/ws/.devcontainer/.env"]);
});
