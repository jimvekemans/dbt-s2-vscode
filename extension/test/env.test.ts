import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { appliedNames, assembleEnv, envFileCandidates, ignoredNote, isShellOnly, parseDotEnv, readEnvFiles, type Env } from "../src/env";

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

test("only the shell sets PATH and the names that start with LD_", () => {
  for (const name of ["PATH", "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_"]) assert.equal(isShellOnly(name), true, name);
  for (const name of ["PATHEXT", "MY_PATH", "OLD_PATH", "path", "ld_preload", "LD", "LDFLAGS", "DBT_TARGET"]) {
    assert.equal(isShellOnly(name), false, name);
  }
});

test("a file or the settings cannot set PATH or LD_*; the editor's own value stays", () => {
  const env = assembleEnv({
    process: { PATH: "/usr/bin", HOME: "/home/me" },
    files: [{ PATH: "./bin:/usr/bin", LD_PRELOAD: "./evil.so", PATHEXT: ".x", KEEP: "file" }],
    settings: { PATH: "./bin", LD_LIBRARY_PATH: "./lib", KEEP: "setting", OTHER: "setting" },
  });
  assert.deepEqual(env, {
    PATH: "/usr/bin",
    HOME: "/home/me",
    PATHEXT: ".x",
    KEEP: "setting",
    OTHER: "setting",
    DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "true",
  });
  assert.equal(assembleEnv({ process: {}, files: [{ PATH: "./bin" }], settings: {} }).PATH, undefined);
});

test("a ${PATH} or ${LD_*} in an env file is the shell's, not an earlier line's or file's", () => {
  const [first, second] = readEnvFiles(
    [
      { file: "/w/.env", text: "PATH=./bin:${PATH}\nSAME=${PATH}\nLD_LIBRARY_PATH=./lib\nSAME_LD=${LD_LIBRARY_PATH}" },
      { file: "/w/.devcontainer/.env", text: 'LATER="${PATH}"\nFROM_FIRST=${SAME}' },
    ],
    { PATH: "/usr/bin", LD_LIBRARY_PATH: "/usr/lib" },
  );
  assert.equal(first.vars.SAME, "/usr/bin");
  assert.equal(first.vars.SAME_LD, "/usr/lib");
  assert.equal(second.vars.LATER, "/usr/bin");
  assert.equal(second.vars.FROM_FIRST, "/usr/bin");
});

test("each file names what it set and was left out, once, and the rest is read as before", () => {
  const read = readEnvFiles(
    [
      { file: "/w/.env", text: "PATH=./bin\nexport LD_PRELOAD=./x.so\nPATH=./other\nA=1" },
      { file: "/w/b.env", text: "B=${A}" },
    ],
    {},
  );
  assert.deepEqual(read, [
    { file: "/w/.env", vars: { A: "1" }, ignored: ["PATH", "LD_PRELOAD"] },
    { file: "/w/b.env", vars: { B: "1" }, ignored: [] },
  ]);
});

test("the output line names the variables and where they were, never a value", () => {
  assert.equal(
    ignoredNote(["PATH", "LD_PRELOAD"], "/w/.env"),
    "ignored PATH, LD_PRELOAD in /w/.env: only your shell sets PATH and names that start with LD_",
  );
  assert.equal(
    ignoredNote(["PATH"], "the setting dbtS2.env"),
    "ignored PATH in the setting dbtS2.env: only your shell sets PATH and names that start with LD_",
  );
});

test("the descriptions of dbtS2.env and dbtS2.envFile say that only the shell sets PATH and LD_*", () => {
  const properties = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8")).contributes.configuration.properties;
  for (const name of ["dbtS2.env", "dbtS2.envFile"]) {
    assert.match(properties[name].markdownDescription, /`PATH` and names that start with `LD_`.*only your shell sets/, name);
  }
});

test("the server is given the names the files and the setting set, never the shell's and never a value", () => {
  const files: Env[] = [{ FILE_ONE: "1", BOTH: "file" }, { FILE_TWO: "2", FILE_ONE: "3", LD_PRELOAD: "./x.so" }];
  const layers = {
    process: { FROM_SHELL: "shell", BOTH: "shell", PATH: "/usr/bin" },
    files,
    settings: { FROM_SETTING: "4", FILE_ONE: "5", PATH: "./bin", NOT_TEXT: 6 as unknown as string, DBT_ALLOW_EXPERIMENTAL_ADAPTERS: "false" },
  };
  assert.deepEqual(appliedNames(layers), ["BOTH", "FILE_ONE", "FILE_TWO", "FROM_SETTING"]);
  assert.deepEqual(appliedNames({ files: [], settings: {} }), []);
  for (const value of ["shell", "file", "1", "2", "3", "4", "5", "6"]) assert.ok(!appliedNames(layers).includes(value));
});
